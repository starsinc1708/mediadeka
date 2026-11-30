#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 || "$(uname -s):$(uname -m)" != Darwin:arm64 ]]; then
    echo "Usage on macOS ARM64: bash scripts/Build-MacOS-FFmpeg.sh <runtime-directory>" >&2
    exit 2
fi

version=7.1.5
source_sha=de668509caf9e35e3cd162473441fdb29538c6d96ed080292b3cf9e6fc5d558f
source_url="https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"
destination="$(mkdir -p "$1" && cd "$1" && pwd -P)"
export MACOSX_DEPLOYMENT_TARGET=15.0
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

archive="$work/ffmpeg-$version.tar.xz"
curl --fail --location --silent --show-error --retry 3 "$source_url" -o "$archive"
printf '%s  %s\n' "$source_sha" "$archive" | shasum -a 256 -c -
tar -xJf "$archive" -C "$work"
cd "$work/ffmpeg-$version"
options=(--prefix="$destination/ffmpeg" --target-os=darwin --arch=aarch64
    --enable-shared --disable-static --disable-programs --disable-doc --disable-debug
    --disable-autodetect --enable-securetransport --disable-gpl --disable-nonfree --disable-version3)
./configure "${options[@]}"
make -j "$(sysctl -n hw.logicalcpu)"
make install

mkdir -p "$destination/sources"
install -m 644 "$archive" "$destination/sources/"
install -m 644 COPYING.LGPLv2.1 "$destination/ffmpeg-LICENSE.LGPLv2.1"
printf '%q ' ./configure "${options[@]}" > "$destination/sources/ffmpeg-configure.txt"
printf '\n' >> "$destination/sources/ffmpeg-configure.txt"

python3 - "$destination" "$version" "$source_url" "$source_sha" <<'PY'
import ctypes
import json
from pathlib import Path
import sys

destination, version, url, sha = sys.argv[1:]
root = Path(destination)
avutil = ctypes.CDLL(str(root / "ffmpeg/lib/libavutil.dylib"))
avutil.avutil_license.restype = ctypes.c_char_p
license = avutil.avutil_license().decode()
if license != "LGPL version 2.1 or later":
    raise SystemExit(f"Unexpected FFmpeg license: {license}")
avformat = ctypes.CDLL(str(root / "ffmpeg/lib/libavformat.dylib"))
avformat.avio_enum_protocols.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_int]
avformat.avio_enum_protocols.restype = ctypes.c_char_p
state = ctypes.c_void_p()
supported = set()
while name := avformat.avio_enum_protocols(ctypes.byref(state), 0):
    supported.add(name)
if not {b"http", b"https"}.issubset(supported):
    raise SystemExit("FFmpeg did not build HTTP and HTTPS input protocols.")
notice = {"version": version, "license": license, "source_url": url, "source_sha256": sha}
(root / "ffmpeg-source.json").write_text(json.dumps(notice, indent=2) + "\n")
print(f"Verified FFmpeg {version} {license}, HTTP and HTTPS")
PY
