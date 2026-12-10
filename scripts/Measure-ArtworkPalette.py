import argparse
import hashlib
import pathlib
import re
import sqlite3
import struct
import subprocess
import tempfile
import time
import zlib


def chunk(name, body):
    return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))


def album(number):
    rgb = number.to_bytes(3, "big")
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(b"\0" + rgb)) + chunk(b"IEND", b""))
    return hashlib.sha256(b"\x02" + png).digest(), struct.pack("<IBIf", number, 1, number, 1.0)


def sql(revision):
    path = "app2/src/storage/artwork_palette.rs"
    if revision:
        source = subprocess.check_output(["git", "show", f"{revision}:{path}"], text=True)
    else:
        source = pathlib.Path(path).read_text(encoding="utf-8")
    statements = re.findall(r'"((?:CREATE TABLE|SELECT swatches|DELETE FROM|INSERT INTO)[^"]+)"', source)
    ddl, read, sweep, write, evict, _clear = statements
    return ddl, read, (sweep, write, evict)


def measure(revision):
    ddl, read, (sweep, write, evict) = sql(revision)
    fixture = [album(i) for i in range(1250)]
    with tempfile.TemporaryDirectory() as temp:
        db = sqlite3.connect(pathlib.Path(temp) / "profile.sqlite3", isolation_level=None)
        try:
            db.execute("PRAGMA journal_mode=WAL")
            db.execute("PRAGMA foreign_keys=ON")
            db.execute(ddl)

            def save(index, generation=0, limit=960):
                content, data = fixture[index]
                db.execute("BEGIN IMMEDIATE")
                db.execute(sweep, (generation,))
                db.execute(write, (content, 1, generation, data))
                db.execute(evict, (limit,))
                db.execute("COMMIT")

            def walk(routes):
                hits = 0
                start = time.perf_counter_ns()
                for route in routes:
                    for track in range(route * 100, route * 100 + 100):
                        index = track // 8
                        key, payload = fixture[index]
                        hit = db.execute(read, (key, 1, 0)).fetchone()
                        if hit is None:
                            save(index)
                        else:
                            assert hit == (payload,)
                            hits += 1
                return hits, round((time.perf_counter_ns() - start) / 1e6, 2)

            cold, warm = walk(range(100)), walk(reversed(range(100)))
            assert cold[0] == 8750 and warm[0] == 9700, (cold, warm)
            assert db.execute("SELECT count(*) FROM artwork_palette").fetchone() == (960,)
            keys = [row[0] for row in db.execute("SELECT content_hash FROM artwork_palette ORDER BY rowid")]
            order = dict.fromkeys(content for content, _ in fixture[290:])
            for route in reversed(range(100)):
                for track in range(route * 100, route * 100 + 100):
                    order[fixture[track // 8][0]] = None
                    if len(order) > 960:
                        del order[next(iter(order))]
            assert keys == list(order)
            db.execute("BEGIN IMMEDIATE")
            db.execute(write, (bytes(32), 1, 0, bytes(5)))
            steps = 0

            def step():
                nonlocal steps
                steps += 1
                return 0

            db.set_progress_handler(step, 1)
            db.execute(evict, (960,))
            db.set_progress_handler(None, 0)
            db.execute("ROLLBACK")
            db.execute("DELETE FROM artwork_palette WHERE rowid % 3 = 0")
            for limit in [100, 1, 0]:
                save(42, limit=limit)
                assert db.execute("SELECT count(*) FROM artwork_palette").fetchone() == (limit,)
            save(2, 1)
            save(3, 2)
            assert db.execute("SELECT content_hash FROM artwork_palette").fetchall() == [(fixture[3][0],)]
            return cold, warm, steps
        finally:
            db.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Exercise the repository's artwork SQL in a disposable WAL profile")
    parser.add_argument("--baseline", required=True, help="Local Git revision containing the previous SQL")
    args = parser.parse_args()
    print("SQLite", sqlite3.sqlite_version, "cold/warm=(hits/10000, ms) steps=single eviction")
    for revision in [args.baseline, None, None, args.baseline] * 2:
        print(revision or "worktree", *measure(revision))
