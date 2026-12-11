import argparse
import concurrent.futures
import errno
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


def verify(binary, cancel_case):
    with tempfile.TemporaryDirectory() as output, listener("127.0.0.1") as target:
        port = target.getsockname()[1]
        with listener("127.0.0.1") as wrong_port, listener("127.0.0.2", port) as wrong_ip:
            args = [str(binary), "fixture-consent", str(TORRENT), output, str(port),
                    str(wrong_port.getsockname()[1])]
            denied = subprocess.run([args[0], "no-consent", *args[2:]], capture_output=True, timeout=5)
            assert denied.returncode == 2 and b"consent" in denied.stderr
            assert_no_accepted_connections([target, wrong_port, wrong_ip])
            target.setblocking(True)
            target.settimeout(8)
            request = threading.Event()
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                observed = pool.submit(seed, target, request, cancel_case)
                with subprocess.Popen(args, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
                    try:
                        if not request.wait(5):
                            early = process.communicate(timeout=3)
                            raise AssertionError(f"The permitted peer received no request: {early}")
                        if cancel_case:
                            sockets = socket_inventory(process.pid)
                            assert not sockets["udp"] and not sockets["udp6"] and not sockets["tcp6"]
                            assert len(sockets["tcp"]) == 1
                            remote = sockets["tcp"][0][2]
                            assert remote == f"0100007F:{port:04X}"
                            assert sockets["tcp"][0][3] == "01"
                            process.terminate()
                        stdout, stderr = process.communicate(timeout=10)
                        expected_status = 23 if cancel_case else 0
                        assert process.returncode == expected_status, (process.returncode, stdout, stderr)
                    finally:
                        if process.poll() is None:
                            process.kill()
                    requests, payload_upload, requested_upload = observed.result(timeout=9)
                assert_no_accepted_connections([wrong_port, wrong_ip])
            assert requests
            assert payload_upload == 0
            outputs = sorted(Path(output).rglob("*.flac"))
            requested = TRACKS[1].read_bytes()
            if cancel_case:
                assert not any(path.read_bytes() == requested for path in outputs)
                print("cancelled: peer closed, only approved established TCP in /proc, no UDP or listening TCP")
            else:
                assert [path.name for path in outputs] == ["two.flac"], outputs
                assert outputs[0].read_bytes() == requested
                assert requested_upload and "uploaded 0 blocked requests 1" in stdout, stdout
                print(f"selected FLAC: {len(requested)} bytes match; upload request blocked, "
                      "zero payload sent, both decoys untouched")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=lambda path: Path(path).resolve(strict=True))
    args = parser.parse_args()
    verify(args.binary, False)
    verify(args.binary, True)


if __name__ == "__main__":
    main()
