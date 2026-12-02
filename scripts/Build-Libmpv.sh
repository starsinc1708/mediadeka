#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: bash scripts/Build-Libmpv.sh <runtime-directory>" >&2
    exit 2
fi

version=0.40.0
source_sha=10a0f4654f62140a6dd4d380dcf0bbdbdcf6e697556863dc499c296182f081a3
source_url="https://codeload.github.com/mpv-player/mpv/tar.gz/refs/tags/v${version}"
destination="$(mkdir -p "$1" && cd "$1" && pwd -P)"
scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"

case "$(uname -s):$(uname -m)" in
    Linux:x86_64)
        if [[ "$(dpkg --print-architecture)" != amd64 ]]; then
            echo "An amd64 Ubuntu build environment is required." >&2
            exit 1
        fi
        output_flags=(-Dalsa=enabled -Dpipewire=enabled -Dpulse=enabled)
        library=libmpv.so.2
        ;;
    Darwin:arm64)
        export MACOSX_DEPLOYMENT_TARGET=15.0
        bash "$scripts/Build-MacOS-FFmpeg.sh" "$destination"
        libass="$(brew --prefix libass)"
        libplacebo="$(brew --prefix libplacebo)"
        export PKG_CONFIG_PATH="$destination/ffmpeg/lib/pkgconfig:$libass/lib/pkgconfig:$libplacebo/lib/pkgconfig"
        # Upstream puts CoreAudio's string helpers under Cocoa. Its Cocoa
        # clipboard backend also needs the Swift bridge.
        output_flags=(-Dcoreaudio=enabled -Dcocoa=enabled -Dswift-build=enabled)
        library=libmpv.2.dylib
        ;;
    *)
        echo "This script supports Linux x64 and macOS arm64." >&2
        exit 1
        ;;
esac

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
archive="$work/mpv.tar.gz"
curl --fail --location --silent --show-error --retry 3 "$source_url" -o "$archive"
printf '%s  %s\n' "$source_sha" "$archive" | shasum -a 256 -c -
tar -xzf "$archive" -C "$work"
source_dir="$work/mpv-$version"

meson setup "$work/build" "$source_dir" --prefix "$work/install" --libdir lib \
    --buildtype release --wrap-mode nodownload -Dgpl=false -Dcplayer=false \
    -Dlibmpv=true -Dbuild-date=false -Dauto_features=disabled -Dgl=disabled \
    -Dlua=disabled "${output_flags[@]}"
meson compile -C "$work/build"
meson install -C "$work/build"
install -m 755 "$work/install/lib/$library" "$destination/$library"
install -m 644 "$source_dir/LICENSE.LGPL" "$destination/libmpv-LICENSE.LGPL"
mkdir -p "$destination/sources"
install -m 644 "$archive" "$destination/sources/mpv-$version.tar.gz"

python3 - "$destination/$library" "$version" "$source_url" "$source_sha" <<'PY'
import ctypes
import json
from pathlib import Path
import sys

runtime, version, url, sha = sys.argv[1:]
library = ctypes.CDLL(runtime)
api = library.mpv_client_api_version
api.restype = ctypes.c_ulong
major, minor = divmod(api(), 65536)
if major != 2 or minor < 3:
    raise SystemExit(f"Incompatible libmpv API {major}.{minor}")

class RenderParam(ctypes.Structure):
    _fields_ = [("kind", ctypes.c_int), ("data", ctypes.c_void_p)]

library.mpv_create.restype = ctypes.c_void_p
library.mpv_set_option_string.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
library.mpv_initialize.argtypes = [ctypes.c_void_p]
library.mpv_render_context_create.argtypes = [
    ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p, ctypes.POINTER(RenderParam)
]
library.mpv_render_context_free.argtypes = [ctypes.c_void_p]
library.mpv_render_context_free.restype = None
library.mpv_terminate_destroy.argtypes = [ctypes.c_void_p]
library.mpv_terminate_destroy.restype = None
client = library.mpv_create()
if not client:
    raise SystemExit("Unable to create the libmpv client")
context = ctypes.c_void_p()
try:
    if library.mpv_set_option_string(client, b"config", b"no") < 0 or library.mpv_initialize(client) < 0:
        raise SystemExit("Unable to initialize the libmpv client")
    backend = ctypes.c_char_p(b"sw")
    params = (RenderParam * 2)(RenderParam(1, ctypes.cast(backend, ctypes.c_void_p)), RenderParam())
    if library.mpv_render_context_create(ctypes.byref(context), client, params) < 0 or not context:
        raise SystemExit("Bundled libmpv does not provide the software video renderer")
finally:
    if context:
        library.mpv_render_context_free(context)
    library.mpv_terminate_destroy(client)

info = {"version": version, "client_api": f"{major}.{minor}", "source_url": url, "source_sha256": sha}
Path(runtime).with_name("libmpv-source.json").write_text(json.dumps(info, indent=2) + "\n")
print(f"libmpv {version}, API {major}.{minor}")
PY
