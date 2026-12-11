#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
    echo "Usage: bash scripts/Build-Mac-TorrentWorker.sh <pinned-static-dependency-prefix> <output-directory>" >&2
    exit 2
fi
[[ "$(uname -s):$(uname -m)" == Darwin:arm64 ]] || {
    echo "This opt-in candidate must be built and checked on native macOS arm64." >&2
    exit 1
}
prefix="$(cd "$1" && pwd -P)"
output="$(mkdir -p "$2" && cd "$2" && pwd -P)"
repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
revision="$(git -C "$repository" rev-parse --verify HEAD)"
[[ -z "$(git -C "$repository" status --porcelain)" ]] || {
    echo "Build the macOS worker candidate from a clean checkout." >&2
    exit 1
}
worker="$output/mediadeka-torrent-worker"
manifest="$output/macos-torrent-worker-candidate.json"
if [[ -e "$worker" || -L "$worker" || -e "$manifest" || -L "$manifest" ]]; then
    echo "Choose a clean output directory for the candidate." >&2
    exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
cmake -S "$repository/native/torrent-worker" -B "$work/build" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0 -DCMAKE_PREFIX_PATH="$prefix" \
    -DOPENSSL_ROOT_DIR="$prefix" -DMEDIADEKA_TORRENT_STATIC_MACOS_CANDIDATE=ON
cmake --build "$work/build" --config Release --parallel 2
cmake --install "$work/build" --config Release --prefix "$work/install"
built="$work/install/bin/mediadeka-torrent-worker"
[[ "$(lipo -archs "$built")" == arm64 ]]
otool -L "$built" > "$work/links"
if tail -n +2 "$work/links" | grep -Ev '^[[:space:]]+(/usr/lib/|/System/Library/)'; then
    echo "The statically paired macOS candidate depends on a non-system library." >&2
    exit 1
fi
otool -l "$built" > "$work/commands"
if grep -Eq '^[[:space:]]*cmd LC_RPATH$' "$work/commands"; then
    echo "The macOS candidate must not have a mutable runtime library path." >&2
    exit 1
fi

identity="${MEDIADEKA_MACOS_SIGN_IDENTITY:--}"
if [[ "$identity" == - ]]; then
    codesign --force --sign - "$built"
else
    codesign --force --options runtime --timestamp --sign "$identity" "$built"
fi
codesign --verify --strict --verbose=2 "$built"
python3 "$repository/scripts/Check-Mac-TorrentWorker.py" "$built"
digest="$(shasum -a 256 "$built" | cut -d ' ' -f 1)"
install -m 755 "$built" "$worker"
[[ "$(shasum -a 256 "$worker" | cut -d ' ' -f 1)" == "$digest" ]]
codesign --verify --strict "$worker"
python3 - "$manifest" "$revision" "$digest" <<'PY'
import json
from pathlib import Path
import sys

file, revision, sha256 = sys.argv[1:]
Path(file).write_text(json.dumps({
    "candidate": True,
    "application_bundled": False,
    "git_commit": revision,
    "platform": "macos-arm64",
    "deployment_target": "15.0",
    "engine": "libtorrent",
    "engine_version": "2.0.11",
    "sha256": sha256,
    "worker_liveness_pipe_smoke": "pass"
}, indent=2) + "\n")
PY
printf 'Mac worker-only candidate: %s (%s)\n' "$worker" "$digest"
