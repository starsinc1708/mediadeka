#!/usr/bin/env python3
import argparse
import hashlib
import json
from pathlib import Path
import re
import shlex


def required_file(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"Missing, empty or non-regular runtime evidence: {path}")
    return path


def manifest(path):
    payload = json.loads(required_file(path).read_text(encoding="utf-8"))
    if not isinstance(payload, dict):
        raise ValueError(f"Expected a runtime manifest object: {path}")
    return payload


def verify_source(component, metadata, sources, archive_name):
    if not isinstance(metadata, dict):
        raise ValueError(f"Missing {component} source metadata.")
    version = metadata.get("version")
    checksum = metadata.get("source_sha256")
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", version):
        raise ValueError(f"Invalid {component} source version.")
    if not isinstance(checksum, str) or not re.fullmatch(r"[a-fA-F0-9]{64}", checksum):
        raise ValueError(f"Invalid {component} source SHA-256.")
    archive = required_file(sources / archive_name.format(version=version))
    with archive.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if actual != checksum.lower():
        raise ValueError(f"{component} source archive SHA-256 does not match metadata: {archive}")
    return f"{component} {version}: {actual}"


def check(platform, root):
    if platform == "linux":
        docs = root / "usr/share/doc/mediadeka"
        build = manifest(docs / "build-info.json")
        required_file(docs / "libmpv-LICENSE.LGPL")
        print(verify_source("libmpv", build.get("libmpv"), docs, "libmpv-source.tar.gz"))
        return

    resources = root / "Mediadeka.app/Contents/Resources"
    sources = root / "Runtime Sources"
    build = manifest(root / "build-info.json")
    required_file(resources / "libmpv-LICENSE.LGPL")
    required_file(resources / "ffmpeg-LICENSE.LGPLv2.1")
    mpv = verify_source("libmpv", build.get("libmpv"), sources, "mpv-{version}.tar.gz")
    ffmpeg = verify_source(
        "FFmpeg",
        manifest(resources / "ffmpeg-source.json"),
        sources,
        "ffmpeg-{version}.tar.xz",
    )
    configure = required_file(sources / "ffmpeg-configure.txt")
    command = shlex.split(configure.read_text(encoding="utf-8"))
    options = set(command[1:])
    required = {"--disable-gpl", "--disable-nonfree", "--disable-version3"}
    conflicting = {"--enable-gpl", "--enable-nonfree", "--enable-version3"}
    if command[:1] != ["./configure"] or not required <= options or options & conflicting:
        raise ValueError("FFmpeg configure evidence does not match the recorded macOS build policy.")
    print(mpv)
    print(ffmpeg)
    print("Recorded FFmpeg configure flags:", " ".join(sorted(required)))


def main():
    parser = argparse.ArgumentParser(description="Check extracted release runtime source evidence.")
    parser.add_argument("platform", choices=("linux", "macos"))
    parser.add_argument("extracted", type=Path)
    args = parser.parse_args()
    try:
        check(args.platform, args.extracted)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Runtime source check failed: {error}\n")


if __name__ == "__main__":
    main()
