import argparse
import hashlib
import json
import socketserver
import struct
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parent
PIECE = 16384
FILES = ("one.flac", "two.flac")


def encode(value):
    if isinstance(value, int):
        return f"i{value}e".encode()
    if isinstance(value, bytes):
        return str(len(value)).encode() + b":" + value
    if isinstance(value, list):
        return b"l" + b"".join(map(encode, value)) + b"e"
    return b"d" + b"".join(encode(k) + encode(value[k]) for k in sorted(value)) + b"e"


def metadata():
    files = [(ROOT / name).read_bytes() for name in FILES]
    payload = b"".join(files)
    info = {
        b"files": [{b"length": len(data), b"path": [name.encode()]} for name, data in zip(FILES, files)],
        b"name": b"Generated tones",
        b"piece length": PIECE,
        b"pieces": b"".join(hashlib.sha1(payload[i:i + PIECE]).digest() for i in range(0, len(payload), PIECE)),
        b"private": 1,
    }
    torrent = encode({b"info": info})
    infohash = hashlib.sha1(encode(info)).hexdigest()
    entry = {
        "source_id": "tones", "title": "Generated tones", "artist": "Mediadeka fixture",
        "info_hash": infohash, "magnet": f"magnet:?xt=urn:btih:{infohash}",
        "metainfo_sha256": hashlib.sha256(torrent).hexdigest(), "metainfo_file": "tones.torrent",
        "rights": {"holder": "Mediadeka fixture author", "reference": "owner:generated-sine-fixtures",
                   "download": True, "redistribution": True, "whole_torrent": True},
        "files": [{"index": i, "title": f"Fixture {FILES[i][:-5]}", "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                   "version": "unknown"} for i, data in enumerate(files)],
    }
    return payload, torrent, entry


def exact(conn, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            raise EOFError
        buf.extend(chunk)
    return bytes(buf)


def serve(conn, payload, infohash, delay):
    conn.settimeout(4)
    header = exact(conn, 68)
    if header[:20] != b"\x13BitTorrent protocol" or header[28:48].hex() != infohash:
        return
    conn.sendall(header[:48] + b"-MD0001-localseed001")
    if exact(conn, 5) != b"\0\0\0\1\2":
        return
    conn.sendall(b"\0\0\0\1\1")
    while True:
        length, = struct.unpack(">I", exact(conn, 4))
        if length == 0:
            continue
        if length != 13:
            return
        msg, piece, offset, size = struct.unpack(">BIII", exact(conn, length))
        start = piece * PIECE + offset
        if msg != 6 or size == 0 or offset + size > PIECE or start + size > len(payload):
            return
        time.sleep(delay)
        conn.sendall(struct.pack(">IBII", 9 + size, 7, piece, offset) + payload[start:start + size])


def main():
    parser = argparse.ArgumentParser(description="Serve two generated FLAC files over loopback only")
    parser.add_argument("directory", type=Path)
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--delay", type=float, default=0)
    args = parser.parse_args()
    payload, torrent, entry = metadata()
    if args.delay < 0:
        parser.error("--delay must be nonnegative")
    class Seed(socketserver.ThreadingTCPServer):
        daemon_threads = True
        allow_reuse_address = True
    class Peer(socketserver.BaseRequestHandler):
        def handle(self):
            try:
                serve(self.request, payload, entry["info_hash"], args.delay)
            except (EOFError, OSError):
                pass
    with Seed(("127.0.0.1", args.port), Peer) as seed:
        args.directory.mkdir(parents=True, exist_ok=True)
        entry["peer"] = f"127.0.0.1:{seed.server_address[1]}"
        data = json.dumps({"schema": 1, "catalog_id": "local-tones", "entries": [entry]},
                          sort_keys=True, indent=2).encode() + b"\n"
        (args.directory / "tones.torrent").write_bytes(torrent)
        (args.directory / "catalog.json").write_bytes(data)
        print(f"Catalog: {args.directory / 'catalog.json'}\nSHA-256: {hashlib.sha256(data).hexdigest()}", flush=True)
        seed.serve_forever()


if __name__ == "__main__":
    main()
