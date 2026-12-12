import multiprocessing
import os
import sqlite3
import tempfile
import unittest
from contextlib import closing
from pathlib import Path


SCHEMA = """
CREATE TABLE projection (scope TEXT PRIMARY KEY, genre TEXT NOT NULL);
CREATE TABLE cursor (scope TEXT, author TEXT, seq INTEGER NOT NULL,
                     PRIMARY KEY (scope, author));
CREATE TABLE receipt (scope TEXT, author TEXT, seq INTEGER, genre TEXT NOT NULL,
                      PRIMARY KEY (scope, author, seq));
"""


def applied(db, scope, author, seq, genre, *, commit=True):
    db.execute("BEGIN IMMEDIATE")
    try:
        previous = db.execute(
            "SELECT genre FROM receipt WHERE scope=? AND author=? AND seq=?",
            (scope, author, seq),
        ).fetchone()
        if previous is not None:
            db.rollback()
            return "duplicate" if previous == (genre,) else "different"
        current = db.execute(
            "SELECT seq FROM cursor WHERE scope=? AND author=?", (scope, author)
        ).fetchone()
        if seq != (current[0] if current else 0) + 1:
            db.rollback()
            return "gap"
        db.execute("INSERT OR REPLACE INTO projection VALUES (?, ?)", (scope, genre))
        db.execute("INSERT OR REPLACE INTO cursor VALUES (?, ?, ?)", (scope, author, seq))
        db.execute("INSERT INTO receipt VALUES (?, ?, ?, ?)", (scope, author, seq, genre))
    except sqlite3.Error:
        db.rollback()
        raise
    if commit:
        db.commit()
        return "applied"
    return "pending"


def snapshot(db, scope, author):
    return (
        db.execute("SELECT genre FROM projection WHERE scope=?", (scope,)).fetchone(),
        db.execute("SELECT seq FROM cursor WHERE scope=? AND author=?", (scope, author)).fetchone(),
        db.execute(
            "SELECT seq, genre FROM receipt WHERE scope=? AND author=? ORDER BY seq",
            (scope, author),
        ).fetchall(),
    )


def interrupted_writer(path, commit):
    db = sqlite3.connect(path)
    if db.execute("PRAGMA journal_mode").fetchone() != ("wal",):
        raise RuntimeError("expected WAL")
    result = applied(db, "space", "A", 2, "jazz", commit=commit)
    if result != ("applied" if commit else "pending"):
        raise RuntimeError(result)
    os._exit(17)


class SyncRestartProof(unittest.TestCase):
    def test_abrupt_exit_before_and_after_wal_commit(self):
        with tempfile.TemporaryDirectory(prefix="tim-102-wal-") as temp:
            path = Path(temp) / "replica.sqlite3"
            with closing(sqlite3.connect(path)) as db:
                self.assertEqual(db.execute("PRAGMA journal_mode=WAL").fetchone(), ("wal",))
                db.executescript(SCHEMA)
                self.assertEqual(applied(db, "space", "A", 1, "ambient"), "applied")
            for commit in (False, True):
                writer = multiprocessing.get_context("spawn").Process(
                    target=interrupted_writer, args=(path, commit)
                )
                writer.start()
                try:
                    writer.join(15)
                    self.assertEqual(writer.exitcode, 17)
                finally:
                    if writer.is_alive():
                        writer.kill()
                        writer.join()
                    writer.close()
                with closing(sqlite3.connect(path)) as db:
                    expected = [(1, "ambient"), (2, "jazz")] if commit else [(1, "ambient")]
                    self.assertEqual(
                        snapshot(db, "space", "A"),
                        ((expected[-1][1],), (len(expected),), expected),
                    )
                    if commit:
                        self.assertEqual(applied(db, "space", "A", 2, "jazz"), "duplicate")
                        self.assertEqual(applied(db, "space", "A", 3, "folk"), "applied")

    def test_only_committed_prefix_survives_reopen(self):
        scope, other, author = "selected-space", "other-space", "fixture-device"
        with tempfile.TemporaryDirectory(prefix="tim-102-restart-") as temp:
            path = Path(temp) / "fixture.sqlite3"
            with closing(sqlite3.connect(path)) as db:
                db.executescript(SCHEMA)
                self.assertEqual(applied(db, scope, author, 1, "ambient"), "applied")
                self.assertEqual(applied(db, other, author, 1, "classical"), "applied")
                self.assertEqual(
                    applied(db, scope, author, 2, "jazz", commit=False), "pending"
                )
                self.assertEqual(snapshot(db, scope, author)[1], (2,))
            with closing(sqlite3.connect(path)) as reopened:
                before = (("ambient",), (1,), [(1, "ambient")])
                self.assertEqual(snapshot(reopened, scope, author), before)
                self.assertEqual(applied(reopened, scope, author, 1, "ambient"), "duplicate")
                self.assertEqual(applied(reopened, scope, author, 1, "folk"), "different")
                self.assertEqual(applied(reopened, scope, author, 3, "folk"), "gap")
                self.assertEqual(snapshot(reopened, scope, author), before)
                self.assertEqual(applied(reopened, scope, author, 2, "jazz"), "applied")
            with closing(sqlite3.connect(path)) as final:
                self.assertEqual(applied(final, scope, author, 2, "jazz"), "duplicate")
                self.assertEqual(
                    snapshot(final, scope, author),
                    (("jazz",), (2,), [(1, "ambient"), (2, "jazz")]),
                )
                self.assertEqual(
                    snapshot(final, other, author), (("classical",), (1,), [(1, "classical")])
                )


if __name__ == "__main__":
    unittest.main()
