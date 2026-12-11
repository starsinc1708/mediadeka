import argparse
import hashlib
import json
import os
import re
import stat
import struct
import sys
from contextlib import ExitStack, contextmanager
from pathlib import Path


WORKER = "mediadeka-torrent-worker"
MANIFEST = "macos-torrent-worker-candidate.json"
APP_BUILD_INFO = "build-info.json"
MAX_WORKER_IMAGE = 64 * 1024 * 1024
MAX_APP_IMAGE = 256 * 1024 * 1024
MAX_MANIFEST = 4096
MAX_APP_BUILD_INFO = 16 * 1024
APP_BUILD_FIELDS = {"git_commit", "target", "profile", "working_tree_dirty", "executable_sha256"}
MACHO_ARM64_EXECUTABLE = (0xFEEDFACF, 0x0100000C, 2)
EXPECTED_METADATA = {
    "candidate": True,
    "application_bundled": False,
    "platform": "macos-arm64",
    "deployment_target": "15.0",
    "engine": "libtorrent",
    "engine_version": "2.0.11",
    "worker_liveness_pipe_smoke": "pass",
}


class PairError(Exception):
    pass


@contextmanager
def directory(name, parent=None):
    fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
    try:
        yield fd
    finally:
        os.close(fd)


@contextmanager
def regular(name, parent, maximum, executable=False):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or not 0 < info.st_size <= maximum:
            raise PairError("expected a bounded regular artifact")
        if info.st_nlink != 1:
            raise PairError("expected a standalone regular artifact")
        if executable and not info.st_mode & 0o111:
            raise PairError("expected an executable artifact")
        with os.fdopen(fd, "rb", closefd=False) as stream:
            yield stream, info.st_size
    finally:
        os.close(fd)


def unique_object(items):
    result = {}
    for key, value in items:
        if key in result:
            raise PairError("duplicate manifest field")
        result[key] = value
    return result


def invalid_constant(_):
    raise PairError("invalid JSON value in manifest")


def read_manifest(name, parent, maximum):
    with regular(name, parent, maximum) as (stream, size):
        encoded = stream.read(maximum + 1)
    if len(encoded) != size:
        raise PairError("manifest length changed")
    return json.loads(
        encoded.decode("utf-8"), object_pairs_hook=unique_object, parse_constant=invalid_constant,
    )


def metadata_digest(standalone, revision):
    result = read_manifest(MANIFEST, standalone, MAX_MANIFEST)
    if not isinstance(result, dict) or result.keys() != EXPECTED_METADATA.keys() | {"git_commit", "sha256"}:
        raise PairError("unexpected candidate manifest fields")
    if any(type(result[key]) is not type(value) or result[key] != value for key, value in EXPECTED_METADATA.items()):
        raise PairError("not a supported standalone macOS arm64 candidate")
    if result["git_commit"] != revision:
        raise PairError("candidate revision differs from the expected checkout")
    digest = result["sha256"]
    if not isinstance(digest, str) or re.fullmatch(r"[0-9a-f]{64}", digest) is None:
        raise PairError("invalid candidate digest")
    return digest


def application_digest(delivery, revision):
    result = read_manifest(APP_BUILD_INFO, delivery, MAX_APP_BUILD_INFO)
    if not isinstance(result, dict) or not APP_BUILD_FIELDS <= result.keys():
        raise PairError("missing application build metadata")
    if result["git_commit"] != revision:
        raise PairError("application revision differs from the expected checkout")
    if (result["target"] != "aarch64-apple-darwin" or result["profile"] != "release"
            or result["working_tree_dirty"] is not False):
        raise PairError("not a clean macOS arm64 release build")
    digest = result["executable_sha256"]
    if not isinstance(digest, str) or re.fullmatch(r"[0-9a-f]{64}", digest) is None:
        raise PairError("invalid application digest")
    return digest


def read_header(stream, size):
    header = stream.read(32)
    if len(header) != 32 or size % 4:
        raise PairError("expected a thin arm64 Mach-O executable")
    magic, cpu, _, kind, commands, command_bytes, _, _ = struct.unpack("<8I", header)
    if ((magic, cpu, kind) != MACHO_ARM64_EXECUTABLE or not commands
            or command_bytes < commands * 8 or command_bytes > size - 32 or command_bytes % 8):
        raise PairError("expected a thin arm64 Mach-O executable")
    return header


def check_executable(parent, name, limit, expected):
    with regular(name, parent, limit, executable=True) as (stream, size):
        header = read_header(stream, size)
        digest = hashlib.sha256(header)
        remaining = size - len(header)
        while remaining:
            block = stream.read(min(remaining, 64 * 1024))
            if not block:
                raise PairError("executable length changed")
            digest.update(block)
            remaining -= len(block)
        if stream.read(1):
            raise PairError("executable length changed")
        if digest.hexdigest() != expected:
            raise PairError(f"{name} digest differs from its manifest")


def verify(revision, candidate_dir, app):
    if re.fullmatch(r"[0-9a-f]{40}", revision) is None:
        raise PairError("expected a full lowercase checkout SHA")
    if app.name != "Mediadeka.app":
        raise PairError("expected the Mediadeka.app bundle")
    with ExitStack() as stack:
        standalone = stack.enter_context(directory(candidate_dir))
        expected = metadata_digest(standalone, revision)
        check_executable(standalone, WORKER, MAX_WORKER_IMAGE, expected)
        delivery = stack.enter_context(directory(app.parent))
        application = application_digest(delivery, revision)
        bundle = stack.enter_context(directory(app.name, delivery))
        contents = stack.enter_context(directory("Contents", bundle))
        executables = stack.enter_context(directory("MacOS", contents))
        check_executable(executables, "mediadeka", MAX_APP_IMAGE, application)
        check_executable(executables, WORKER, MAX_WORKER_IMAGE, expected)


def main():
    parser = argparse.ArgumentParser(description="Check matching macOS release executable and candidate worker metadata/bytes without launching a binary.")
    parser.add_argument("expected_revision")
    parser.add_argument("candidate_directory", type=Path)
    parser.add_argument("app_bundle", type=Path)
    args = parser.parse_args()
    try:
        if os.name != "posix":
            raise PairError("POSIX descriptor checks are required")
        verify(args.expected_revision, args.candidate_directory, args.app_bundle)
    except PairError as error:
        print(f"macOS worker pairing preflight failed: {error}.", file=sys.stderr)
        return 1
    except (OSError, ValueError, RecursionError, NotImplementedError):
        print("macOS worker pairing preflight failed: unreadable or invalid artifact.", file=sys.stderr)
        return 1
    print("macOS application and worker bytes match their same-revision metadata; signing, ABI and execution not verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
