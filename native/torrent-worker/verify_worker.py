import argparse
import concurrent.futures
import errno
import hashlib
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import threading
import time

FIXTURES = Path(__file__).resolve().parents[2] / "app2/tests/torrent_acquisition_chain"
TRACKS = [FIXTURES / "one.flac", FIXTURES / "two.flac"]
PAYLOAD = b"".join(path.read_bytes() for path in TRACKS)
TORRENT = FIXTURES / "tones.torrent"
INFOHASH = bytes.fromhex("d72db533f818e9c6a6e689f69430d453344342d0")
PIECE_SIZE = 16384


def exact(conn, length):
    data = b""
    while len(data) < length:
        read = conn.recv(length - len(data))
        if not read:
            raise EOFError
        data += read
    return data


def send(conn, code, body=b""):
    conn.sendall(struct.pack("!IB", len(body) + 1, code) + body)


def seed(listener, on_request, cancel_case):
    requests, received_payload = [], 0
    completed = set()
    requested_upload = False
    expected = set(range((len(PAYLOAD) + PIECE_SIZE - 1) // PIECE_SIZE))
    def request_upload(conn):
        piece = min(completed)
        send(conn, 6, struct.pack("!III", piece, 0,
            min(PIECE_SIZE, len(PAYLOAD) - piece * PIECE_SIZE)))

    with listener.accept()[0] as conn:
        conn.settimeout(8)
        header = exact(conn, 68)
        assert header[:20] == b"\x13BitTorrent protocol" and header[28:48] == INFOHASH
        conn.sendall(header[:20] + bytes(8) + INFOHASH + b"-MD0001-localseed001")
        send(conn, 5, bytes([0xF0]))
        send(conn, 1)
        send(conn, 2)
        while True:
            try:
                length = struct.unpack("!I", exact(conn, 4))[0]
                if length == 0:
                    continue
                assert length < 65536
                code, *body = exact(conn, length)
                body = bytes(body)
                if code == 7:
                    received_payload += len(body) - 8
                if code != 6:
                    continue
                piece, start, size = struct.unpack("!III", body)
                pos = piece * PIECE_SIZE + start
                assert 0 < size <= PIECE_SIZE and start + size <= PIECE_SIZE
                assert pos + size <= len(PAYLOAD)
                requests.append(piece)
                on_request.set()
                if not cancel_case:
                    assert start == 0 and size == min(PIECE_SIZE, len(PAYLOAD) - piece * PIECE_SIZE)
                    if completed | {piece} == expected and not requested_upload:
                        request_upload(conn)
                        requested_upload = True
                    send(conn, 7, body[:8] + PAYLOAD[pos : pos + size])
                    completed.add(piece)
            except (EOFError, ConnectionResetError):
                return requests, received_payload, requested_upload


def listener(addr, port=0):
    bind = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    bind.bind((addr, port))
    bind.listen()
    bind.settimeout(8)
    return bind


def assert_no_accepted_connections(listeners):
    for decoy in listeners:
        decoy.setblocking(False)
        try:
            escaped, _ = decoy.accept()
        except OSError as err:
            assert err.errno in (errno.EAGAIN, errno.EWOULDBLOCK), err
        else:
            escaped.close()
            raise AssertionError(f"Unapproved peer contacted: {decoy.getsockname()}")


def socket_inventory(pid):
    process = Path(f"/proc/{pid}")
    sockets = set()
    for fd in (process / "fd").iterdir():
        try:
            link = os.readlink(fd)
        except FileNotFoundError:
            continue
        if link.startswith("socket:["):
            sockets.add(link.removeprefix("socket:[").removesuffix("]"))
    counts = {}
    for family in ("tcp", "tcp6", "udp", "udp6"):
        lines = (process / "net" / family).read_text().splitlines()[1:]
        counts[family] = [row for line in lines if (row := line.split())[9] in sockets]
    return counts


def request(port, stage, *, ip=b"\x7f\0\0\1", digest=None, index=1,
            meta=None, extra=b""):
    data = TORRENT.read_bytes() if meta is None else meta
    audio = TRACKS[1].read_bytes()
    target_hash = hashlib.sha256(audio).digest() if digest is None else digest
    scratch = str(Path(stage).resolve(strict=True)).encode("utf-8")
    fields = struct.pack("!8s20s32s32s4sHIIQH", b"MDLT0001", INFOHASH,
        hashlib.sha256(data).digest(), target_hash, ip, port,
        len(data), index, len(audio), len(scratch))
    return fields + scratch + data + extra


def verify(binary, mode, startup_timeout=5):
    with tempfile.TemporaryDirectory() as output, listener("127.0.0.1") as target:
        port = target.getsockname()[1]
        with listener("127.0.0.1") as alternate_port, listener("127.0.0.2", port) as alternate_ip:
            for denied_input in (
                b"",
                request(port, output, ip=b"\0\0\0\0"),
                request(port, output, ip=socket.inet_aton("192.0.2.10")),
                request(port, output, ip=socket.inet_aton("10.99.0.1")),
                request(port, output, extra=b"surplus"),
                request(0, output),
                request(port, output, index=2),
                request(port, output, meta=b"d7:comment7:fixture" + TORRENT.read_bytes()[1:]),
            ):
                denied = subprocess.run([str(binary)], input=denied_input,
                    capture_output=True, timeout=5)
                assert denied.returncode == 2 and b"D" not in denied.stdout, denied
                assert not list(Path(output).iterdir())
                assert_no_accepted_connections([target, alternate_port, alternate_ip])
            target.setblocking(True)
            target.settimeout(max(8, startup_timeout))
            start = threading.Event()
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                observed = pool.submit(seed, target, start, mode == "cancel")
                with subprocess.Popen([str(binary)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE) as process:
                    invalid_hash = bytes(32) if mode == "wrong-sha256" else None
                    process.stdin.write(request(port, output, digest=invalid_hash))
                    process.stdin.close()
                    process.stdin = None
                    try:
                        if not start.wait(startup_timeout):
                            early = process.communicate(timeout=3)
                            raise AssertionError(f"Native worker did not contact approved fixture: {early}")
                        if mode == "cancel":
                            sockets = socket_inventory(process.pid)
                            assert not sockets["udp"] and not sockets["udp6"] and not sockets["tcp6"]
                            assert len(sockets["tcp"]) == 1
                            remote = sockets["tcp"][0][2]
                            assert remote == f"0100007F:{port:04X}"
                            assert sockets["tcp"][0][3] == "01"
                            process.terminate()
                        stdout, stderr = process.communicate(timeout=12)
                        expected_status = {"normal": 0, "cancel": 23, "wrong-sha256": 2}[mode]
                        assert process.returncode == expected_status, (process.returncode, stdout, stderr)
                    finally:
                        if process.poll() is None:
                            process.kill()
                    requests, payload_upload, requested_upload = observed.result(timeout=9)
                assert_no_accepted_connections([alternate_port, alternate_ip])
            assert requests and payload_upload == 0
            outputs = sorted(Path(output).iterdir())
            payload = Path(output) / "payload.part"
            if mode != "normal":
                assert b"D\n" not in stdout and not payload.exists(), (stdout, outputs)
                print(f"{mode}: no completion, no published payload; known scratch: {[p.name for p in outputs]}")
            else:
                assert requested_upload
                assert payload.read_bytes() == TRACKS[1].read_bytes()
                assert [line for line in stdout.splitlines()] == [b"P 41991", b"D"], stdout
                assert payload.stat().st_nlink == 1
                print(f"selected FLAC: 41991 matching bytes, no upload, no decoy, "
                      f"known scratch: {[p.name for p in outputs]}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=lambda path: Path(path).resolve(strict=True))
    parser.add_argument("--startup-timeout", type=int, default=5)
    args = parser.parse_args()
    if not 1 <= args.startup_timeout <= 60:
        parser.error("--startup-timeout must be from 1 to 60 seconds")
    modes = ("normal", "wrong-sha256") if os.name == "nt" else ("normal", "cancel", "wrong-sha256")
    for mode in modes:
        verify(args.binary, mode, args.startup_timeout)


if __name__ == "__main__":
    main()
