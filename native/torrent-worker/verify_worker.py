import argparse
import concurrent.futures
from dataclasses import dataclass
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
MIB = 1024 * 1024
RATE_OFFSET = 8 + 20 + 32 + 32 + 4 + 2


@dataclass(frozen=True)
class Fixture:
    payload: bytes
    selected: bytes
    metainfo: bytes
    infohash: bytes
    index: int


ALBUM = Fixture(PAYLOAD, TRACKS[1].read_bytes(), TORRENT.read_bytes(), INFOHASH, 1)


def rate_fixture():
    original = ALBUM.selected
    assert original[:8] == b"fLaC\0\0\0\x22"
    padding = 15 * MIB
    audio = original[:42] + b"\x01" + padding.to_bytes(3, "big") + bytes(padding) + original[42:]
    pieces = b"".join(
        hashlib.sha1(audio[i:i + PIECE_SIZE]).digest()
        for i in range(0, len(audio), PIECE_SIZE)
    )
    info = (
        f"d6:lengthi{len(audio)}e4:name10:tones.flac12:piece lengthi{PIECE_SIZE}e6:pieces{len(pieces)}:"
    ).encode() + pieces + b"7:privatei1ee"
    return Fixture(audio, audio, b"d4:info" + info + b"e", hashlib.sha1(info).digest(), 0)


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


def seed(listener, on_request, cancel_case, fixture):
    requests, received_payload = [], 0
    completed = set()
    requested_upload = False
    expected = set(range((len(fixture.payload) + PIECE_SIZE - 1) // PIECE_SIZE))
    def request_upload(conn):
        piece = min(completed)
        send(conn, 6, struct.pack("!III", piece, 0,
            min(PIECE_SIZE, len(fixture.payload) - piece * PIECE_SIZE)))

    with listener.accept()[0] as conn:
        conn.settimeout(8)
        header = exact(conn, 68)
        assert header[:20] == b"\x13BitTorrent protocol" and header[28:48] == fixture.infohash
        conn.sendall(header[:20] + bytes(8) + fixture.infohash + b"-MD0001-localseed001")
        bitfield = bytearray((len(expected) + 7) // 8)
        for piece in expected:
            bitfield[piece // 8] |= 0x80 >> (piece % 8)
        send(conn, 5, bitfield)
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
                assert pos + size <= len(fixture.payload)
                requests.append(piece)
                on_request.set()
                if not cancel_case:
                    assert start == 0 and size == min(PIECE_SIZE, len(fixture.payload) - piece * PIECE_SIZE)
                    if completed | {piece} == expected and not requested_upload:
                        request_upload(conn)
                        requested_upload = True
                    send(conn, 7, body[:8] + fixture.payload[pos : pos + size])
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


def request(port, stage, *, fixture=ALBUM, rate=0, ip=b"\x7f\0\0\1", digest=None,
            index=None, meta=None, extra=b"", wire_path=None):
    data = fixture.metainfo if meta is None else meta
    target_hash = hashlib.sha256(fixture.selected).digest() if digest is None else digest
    index = fixture.index if index is None else index
    scratch = (str(Path(stage).resolve(strict=True)) if wire_path is None else wire_path).encode("utf-8")
    fields = struct.pack("!8s20s32s32s4sHBIIQH", b"MDLT0003", fixture.infohash,
        hashlib.sha256(data).digest(), target_hash, ip, port, rate,
        len(data), index, len(fixture.selected), len(scratch))
    return fields + scratch + data + extra


def completed_progress(stdout, expected):
    lines = stdout.splitlines()
    if len(lines) < 2 or lines[-1] != b"D" or any(
        not line.startswith(b"P ") or not line[2:].isdigit() for line in lines[:-1]
    ):
        return False
    counts = [int(line[2:]) for line in lines[:-1]]
    return 0 < counts[0] and counts[-1] == expected and all(
        before < after for before, after in zip(counts, counts[1:])
    )


def verify_denials(binary, legacy_binary):
    with tempfile.TemporaryDirectory() as output, listener("127.0.0.1") as target:
        port = target.getsockname()[1]
        with listener("127.0.0.1") as alternate_port, listener("127.0.0.2", port) as alternate_ip:
            current = request(port, output)
            cases = [
                (binary, "empty request", b""),
                (binary, "V5 protocol MDLT0001",
                    b"MDLT0001" + current[8:RATE_OFFSET] + current[RATE_OFFSET + 1:]),
                (binary, "V6 protocol MDLT0002",
                    b"MDLT0002" + current[8:RATE_OFFSET] + socket.inet_aton("10.99.0.2") + current[RATE_OFFSET:]),
                (binary, "missing rate", current[:RATE_OFFSET]),
                (binary, "rate 2", request(port, output, rate=2)),
                (binary, "rate 255", request(port, output, rate=255)),
                (binary, "unspecified peer", request(port, output, ip=b"\0\0\0\0")),
                (binary, "external peer", request(port, output, ip=socket.inet_aton("192.0.2.10"))),
                (binary, "private non-loopback peer", request(port, output, ip=socket.inet_aton("10.99.0.1"))),
                (binary, "surplus bytes", request(port, output, extra=b"surplus")),
                (binary, "zero port", request(0, output)),
                (binary, "bad file index", request(port, output, index=2)),
                (binary, "open metainfo envelope",
                    request(port, output, meta=b"d7:comment7:fixture" + ALBUM.metainfo[1:])),
            ]
            if legacy_binary is not None:
                cases.append((legacy_binary, "old helper with MDLT0003", current))
            for worker, label, denied_input in cases:
                denied = subprocess.run([str(worker)], input=denied_input,
                    capture_output=True, timeout=5)
                assert denied.returncode == 2 and not denied.stdout, (label, denied)
                assert not list(Path(output).iterdir()), label
                assert_no_accepted_connections([target, alternate_port, alternate_ip])
                print(f"rejected before traffic: {label}")


def verify(binary, mode, startup_timeout, *, fixture=ALBUM, rate=0):
    with tempfile.TemporaryDirectory() as output, listener("127.0.0.1") as target:
        port = target.getsockname()[1]
        with listener("127.0.0.1") as alternate_port, listener("127.0.0.2", port) as alternate_ip:
            target.setblocking(True)
            target.settimeout(max(8, startup_timeout))
            start = threading.Event()
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                observed = pool.submit(seed, target, start, mode == "cancel", fixture)
                with subprocess.Popen([str(binary)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE) as process:
                    invalid_hash = bytes(32) if mode == "wrong-sha256" else None
                    process.stdin.write(request(port, output, digest=invalid_hash, fixture=fixture, rate=rate))
                    process.stdin.close()
                    process.stdin = None
                    try:
                        if not start.wait(startup_timeout):
                            early = process.communicate(timeout=3)
                            raise AssertionError(f"Native worker did not contact approved fixture: {early}")
                        started_at = time.monotonic()
                        if mode == "cancel":
                            sockets = socket_inventory(process.pid)
                            assert not sockets["udp"] and not sockets["udp6"] and not sockets["tcp6"]
                            assert len(sockets["tcp"]) == 1
                            remote = sockets["tcp"][0][2]
                            assert remote == f"0100007F:{port:04X}"
                            assert sockets["tcp"][0][3] == "01"
                            process.terminate()
                        stdout, stderr = process.communicate(timeout=60 if fixture is not ALBUM else 12)
                        elapsed = time.monotonic() - started_at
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
                assert payload.read_bytes() == fixture.selected
                assert completed_progress(stdout, len(fixture.selected)), stdout
                assert payload.stat().st_nlink == 1
                print(f"selected FLAC: {len(fixture.selected)} matching bytes, no upload, no decoy")
            return elapsed


def verify_rates(binary, startup_timeout):
    fixture = rate_fixture()
    timings = {}
    for code, cap in ((1, 1), (4, 4), (0, 8)):
        elapsed = verify(binary, "normal", startup_timeout, fixture=fixture, rate=code)
        observed = len(fixture.selected) / elapsed / MIB
        assert 0.55 * cap <= observed <= 1.15 * cap, (code, observed)
        timings[cap] = elapsed
        print(f"rate {code} (cap {cap} MiB/s): {len(fixture.selected)} bytes in {elapsed:.3f}s "
              f"({observed:.3f} MiB/s)")
    assert timings[1] > 2 * timings[4] and timings[4] > 1.35 * timings[8], timings


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=lambda path: Path(path).resolve(strict=True))
    parser.add_argument("--startup-timeout", type=int, default=5)
    parser.add_argument("--rates", action="store_true")
    parser.add_argument("--legacy-binary", type=lambda path: Path(path).resolve(strict=True))
    args = parser.parse_args()
    if not 1 <= args.startup_timeout <= 60:
        parser.error("--startup-timeout must be from 1 to 60 seconds")
    modes = ("normal", "wrong-sha256") if os.name == "nt" else ("normal", "cancel", "wrong-sha256")
    verify_denials(args.binary, args.legacy_binary)
    for mode in modes:
        verify(args.binary, mode, args.startup_timeout)
    if args.rates:
        verify_rates(args.binary, args.startup_timeout)


if __name__ == "__main__":
    main()
