import hashlib
import json
import os
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("Check-Mac-TorrentWorkerPair.py")
REVIEWED_SHA = "1" * 40
WORKER = "mediadeka-torrent-worker"
MANIFEST = "macos-torrent-worker-candidate.json"


def image(cpu=0x0100000C):
    return struct.pack("<10I", 0xFEEDFACF, cpu, 0, 2, 1, 8, 0, 0, 0, 8) + b"fixture!"


@unittest.skipUnless(os.name == "posix", "requires POSIX descriptor checks")
class PairPreflight(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.candidate = self.root / "candidate"
        self.candidate.mkdir()
        self.app = self.root / "Mediadeka.app"
        self.contents = self.app / "Contents" / "MacOS"
        self.contents.mkdir(parents=True)
        self.manifest = self.candidate / MANIFEST
        self.original = self.candidate / WORKER
        self.embedded = self.contents / WORKER
        self.write_image(self.original)
        self.write_image(self.embedded)
        self.write_image(self.contents / "mediadeka")
        self.metadata = {
            "candidate": True,
            "application_bundled": False,
            "git_commit": REVIEWED_SHA,
            "platform": "macos-arm64",
            "deployment_target": "15.0",
            "engine": "libtorrent",
            "engine_version": "2.0.11",
            "sha256": hashlib.sha256(image()).hexdigest(),
            "worker_liveness_pipe_smoke": "pass",
        }
        self.write_manifest()

    def write_image(self, path, data=None):
        path.write_bytes(image() if data is None else data)
        path.chmod(0o755)

    def write_manifest(self):
        self.manifest.write_text(json.dumps(self.metadata), encoding="utf-8")

    def command(self):
        return subprocess.run(
            [sys.executable, "-B", SCRIPT, REVIEWED_SHA, self.candidate, self.app],
            capture_output=True, timeout=3, check=False,
        )

    def assert_rejected(self, reason):
        result = self.command()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        self.assertIn(reason, result.stderr)
        self.assertNotIn(str(self.root).encode(), result.stderr)

    def test_exact_pair_passes_without_executing_fake_macho(self):
        result = self.command()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stderr, b"")
        self.assertEqual(
            result.stdout, b"macOS worker metadata and bytes match; signing, ABI and execution not verified.\n",
        )

    def test_wrong_candidate_metadata_fails(self):
        for key, value, reason in [
            ("git_commit", "2" * 40, b"revision"),
            ("application_bundled", True, b"standalone"),
            ("candidate", 1, b"standalone"),
            ("deployment_target", "14.0", b"standalone"),
            ("engine_version", "other", b"standalone"),
            ("sha256", "not a digest", b"digest"),
            ("worker_liveness_pipe_smoke", "skip", b"standalone"),
        ]:
            with self.subTest(key=key):
                original = self.metadata[key]
                self.metadata[key] = value
                self.write_manifest()
                self.assert_rejected(reason)
                self.metadata[key] = original

    def test_duplicate_or_oversize_manifest_fails(self):
        data = self.manifest.read_text(encoding="utf-8")
        self.manifest.write_text(data[:-1] + ', "git_commit": "duplicate"}', encoding="utf-8")
        self.assert_rejected(b"duplicate")
        self.manifest.write_bytes(b" " * 4097)
        self.assert_rejected(b"bounded regular artifact")

    def test_application_path_and_embedded_worker_fail_closed(self):
        self.embedded.unlink()
        self.assert_rejected(b"unreadable")
        self.embedded.symlink_to(self.original)
        self.assert_rejected(b"unreadable")
        self.embedded.unlink()
        os.link(self.original, self.embedded)
        self.assert_rejected(b"standalone regular artifact")
        self.embedded.unlink()
        os.mkfifo(self.embedded)
        self.assert_rejected(b"regular artifact")
        self.embedded.unlink()
        self.write_image(self.embedded)
        self.embedded.chmod(0o644)
        self.assert_rejected(b"executable artifact")
        self.write_image(self.embedded)
        actual = self.contents.with_name("displaced")
        self.contents.rename(actual)
        self.contents.symlink_to(actual, target_is_directory=True)
        self.assert_rejected(b"unreadable")

    def test_macho_and_both_worker_hashes_are_checked(self):
        self.write_image(self.embedded, image(0x01000007))
        self.assert_rejected(b"arm64 Mach-O")
        self.write_image(self.embedded, image()[:-4] + b"fail")
        self.assert_rejected(b"digest")
        self.write_image(self.embedded)
        self.write_image(self.original, image()[:-4] + b"fail")
        self.assert_rejected(b"digest")
        self.write_image(self.original)
        (self.contents / "mediadeka").unlink()
        self.assert_rejected(b"unreadable")

    def test_nonliteral_revision_rejected_before_path_access(self):
        result = subprocess.run(
            [sys.executable, "-B", SCRIPT, "HEAD", self.root / "unavailable", self.app],
            capture_output=True, timeout=3, check=False,
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"full lowercase checkout SHA", result.stderr)


if __name__ == "__main__":
    unittest.main()
