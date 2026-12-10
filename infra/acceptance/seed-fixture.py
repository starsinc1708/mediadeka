from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from socket import create_connection
from struct import pack, unpack
from threading import Lock, Thread
from urllib.parse import unquote_to_bytes

SEED = Path("/seed")
INFO_HASH = (SEED / "fixture.infohash").read_bytes()
DATA = b"".join((SEED / "media" / name).read_bytes() for name in ("acceptance.mkv", "fixture.txt"))
PEER_PORT = 6881
PIECE_SIZE = 16384
PIECE_COUNT = (len(DATA) + PIECE_SIZE - 1) // PIECE_SIZE
HANDSHAKE = b"\x13BitTorrent protocol"
PEER_ID = b"-MD0001-fixture-peer"
ACTIVE = Lock()


class Tracker(BaseHTTPRequestHandler):
    def do_GET(self):
        path, _, query = self.path.partition("?")
        if path == "/health":
            self.send_response(204)
            self.end_headers()
            return
        fields = dict(item.split("=", 1) for item in query.split("&") if "=" in item)
        if path != "/announce" or unquote_to_bytes(fields.get("info_hash", "").replace("+", " ")) != INFO_HASH:
            self.send_error(404)
            return
        Thread(target=seed, daemon=True).start()
        data = b"d8:intervali5e5:peers0:e"
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def seed():
    if not ACTIVE.acquire(blocking=False):
        return
    try:
        with create_connection(("torrserver", PEER_PORT), timeout=12) as peer, peer.makefile("rb") as reader:
            peer.settimeout(180)
            upload(peer, reader)
    except OSError:
        pass
    finally:
        ACTIVE.release()


def send_frame(peer, message):
    peer.sendall(pack(">I", len(message)) + message)


def upload(peer, reader):
    peer.sendall(HANDSHAKE + bytes(8) + INFO_HASH + PEER_ID)
    hello = reader.read(68)
    if len(hello) != 68 or not hello.startswith(HANDSHAKE) or hello[28:48] != INFO_HASH:
        return

    complete, remaining = divmod(PIECE_COUNT, 8)
    bitfield = b"\xff" * complete
    if remaining:
        bitfield += bytes([0xFF << (8 - remaining) & 0xFF])
    send_frame(peer, b"\x05" + bitfield)
    send_frame(peer, b"\x01")

    while header := reader.read(4):
        if len(header) != 4:
            return
        size, = unpack(">I", header)
        if size > PIECE_SIZE:
            return
        message = reader.read(size)
        if len(message) != size:
            return
        if size == 13 and message[0] == 6:
            index, offset, length = unpack(">III", message[1:])
            start = index * PIECE_SIZE + offset
            end = start + length
            if index >= PIECE_COUNT or length == 0 or offset + length > PIECE_SIZE or end > len(DATA):
                return
            send_frame(peer, b"\x07" + pack(">II", index, offset) + DATA[start:end])


with ThreadingHTTPServer(("0.0.0.0", 6969), Tracker) as tracker:
    tracker.serve_forever()
