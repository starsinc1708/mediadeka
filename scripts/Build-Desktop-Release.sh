#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || ( $# == 3 && "$3" != --with-torrent-worker ) ]]; then
    echo "Usage: bash scripts/Build-Desktop-Release.sh <runtime-directory> <output-directory> [--with-torrent-worker]" >&2
    exit 2
fi

runtime="$(cd "$1" && pwd -P)"
output="$(mkdir -p "$2" && cd "$2" && pwd -P)"
repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
revision="$(git -C "$repository" rev-parse --verify HEAD)"
if [[ -n "$(git -C "$repository" status --porcelain)" ]]; then
    echo "Commit source changes before assembling a release archive." >&2
    exit 1
fi

case "$(uname -s):$(uname -m)" in
    Linux:x86_64)
        platform=linux-x64
        target=x86_64-unknown-linux-gnu
        ;;
    Darwin:arm64)
        platform=macos-arm64
        target=aarch64-apple-darwin
        export MACOSX_DEPLOYMENT_TARGET=15.0
        ;;
    *)
        echo "This script supports Linux x64 and macOS arm64." >&2
        exit 1
        ;;
esac
test "$(rustc --print host-tuple)" = "$target"

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
features=()
torrent_worker=
if [[ "${3:-}" == --with-torrent-worker ]]; then
    if [[ "$platform" != linux-x64 ]]; then
        echo "Bundled torrent transport release packaging is enabled only on Linux x64." >&2
        exit 1
    fi
    cmake -S "$repository/native/torrent-worker" -B "$work/torrent-build" -DCMAKE_BUILD_TYPE=Release
    cmake --build "$work/torrent-build" --config Release
    cmake --install "$work/torrent-build" --config Release --prefix "$work/torrent-runtime"
    torrent_worker="$work/torrent-runtime/bin/mediadeka-torrent-worker"
    test -x "$torrent_worker" && test ! -L "$torrent_worker"
    export MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256
    MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256="$(sha256sum "$torrent_worker" | cut -d ' ' -f 1)"
    features=(--features bundled-torrent-worker)
else
    unset MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256
fi
cd "$repository/app2"
metadata="$(cargo metadata --locked --format-version 1 --no-deps)"
version="$(python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "mediadeka"))' <<< "$metadata")"
target_dir="$(python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])' <<< "$metadata")"
cargo build --locked --release --bin mediadeka "${features[@]}"
executable="$target_dir/release/mediadeka"
compiler="$(rustc --version)"

write_build_info() {
    python3 - "$1" "$2" "$3" "$revision" "$version" "$target" "$compiler" \
        "$repository/app2/Cargo.lock" "$runtime/libmpv-source.json" "${4:-}" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

output, exe, mpv, revision, version, target, compiler, lock, mpv_info, worker = sys.argv[1:]

def digest(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

runtime = json.loads(Path(mpv_info).read_text())
runtime["sha256"] = digest(mpv)
build = dict(
    version=version, target=target, profile="release",
    features=[], git_commit=revision,
    working_tree_dirty=False, rustc=compiler, cargo_lock_sha256=digest(lock),
    executable_sha256=digest(exe), libmpv=runtime,
)
if worker:
    build["features"].append("bundled-torrent-worker")
    build["torrent_worker"] = dict(sha256=digest(worker), engine="libtorrent", version="2.0.11")
Path(output).write_text(json.dumps(build, indent=2) + "\n")
PY
}

make_linux_package() {
    local stage="$work/debian/mediadeka" binary library docs dependencies
    local package="$output/Mediadeka-$version-preview-$platform.deb"
    binary="$stage/usr/lib/mediadeka/mediadeka"
    library="$stage/usr/lib/mediadeka/libmpv.so.2"
    docs="$stage/usr/share/doc/mediadeka"
    mkdir -p "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/share/applications" \
        "$stage/usr/share/icons/hicolor/scalable/apps" "$(dirname "$binary")" "$docs"
    install -m 755 "$executable" "$binary"
    install -m 755 "$runtime/libmpv.so.2" "$library"
    ln -s ../lib/mediadeka/mediadeka "$stage/usr/bin/mediadeka"
    install -m 644 "$repository/app2/assets/mediadeka-icon-tile.svg" \
        "$stage/usr/share/icons/hicolor/scalable/apps/mediadeka.svg"
    install -m 644 "$repository/LICENSE" "$docs/copyright"
    install -m 644 "$repository/licenses/GPUI-LICENSE.txt" "$docs/GPUI-LICENSE.txt"
    install -m 644 "$repository/licenses/GPUI-NOTICE.txt" "$docs/GPUI-NOTICE.txt"
    install -m 644 "$runtime/libmpv-LICENSE.LGPL" "$docs/libmpv-LICENSE.LGPL"
    install -m 644 "$runtime"/sources/mpv-*.tar.gz "$docs/libmpv-source.tar.gz"
    local worker=
    if [[ -n "$torrent_worker" ]]; then
        worker="$(dirname "$binary")/mediadeka-torrent-worker"
        install -m 755 "$torrent_worker" "$worker"
        [[ "$(sha256sum "$worker" | cut -d ' ' -f 1)" == "$MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256" ]]
    fi
    write_build_info "$docs/build-info.json" "$binary" "$library" "$worker"
    cat > "$stage/usr/share/applications/mediadeka.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Mediadeka
Comment=Music player
Exec=mediadeka
Icon=mediadeka
Terminal=false
Categories=AudioVideo;Audio;Player;
DESKTOP
    printf 'Source: mediadeka\n\nPackage: mediadeka\nArchitecture: amd64\n' > "$work/debian/control"
    local elf=("-e${binary#"$work"/}" "-e${library#"$work"/}")
    if [[ -n "$worker" ]]; then elf+=("-e${worker#"$work"/}"); fi
    dependencies="$(cd "$work" && dpkg-shlibdeps -O "${elf[@]}")"
    [[ "$dependencies" == shlibs:Depends=* ]]
    cat > "$stage/DEBIAN/control" <<CONTROL
Package: mediadeka
Version: $version~preview
Architecture: amd64
Maintainer: Mediadeka contributors <starsinc1708@users.noreply.github.com>
Section: sound
Priority: optional
Depends: ${dependencies#shlibs:Depends=}, libvulkan1, ca-certificates, libsecret-1-0, libgtk-3-0t64, libwebkit2gtk-4.1-0
Recommends: mesa-vulkan-drivers | vulkan-icd, gnome-keyring
Description: Mediadeka music player
 Native desktop player for local audio and connected music libraries.
CONTROL
    [[ "$(file -b "$binary")" == *'ELF 64-bit'*'x86-64'* ]]
    dpkg-deb --root-owner-group --build "$stage" "$work/mediadeka.deb"
    mv -f "$work/mediadeka.deb" "$package"
    dpkg-deb --info "$package"
    (cd "$output" && sha256sum "$(basename "$package")" > "SHA256SUMS-$platform.txt")
}

make_macos_package() {
    local delivery="$work/package" app frameworks resources binary library
    local package="$output/Mediadeka-$version-preview-$platform.zip"
    app="$delivery/Mediadeka.app"
    frameworks="$app/Contents/Frameworks"
    resources="$app/Contents/Resources"
    binary="$app/Contents/MacOS/mediadeka"
    library="$frameworks/libmpv.2.dylib"
    mkdir -p "$(dirname "$binary")" "$frameworks" "$resources"
    install -m 755 "$executable" "$binary"
    install -m 644 "$repository/LICENSE" "$resources/LICENSE"
    install -m 644 "$repository/licenses/GPUI-LICENSE.txt" "$resources/GPUI-LICENSE.txt"
    install -m 644 "$repository/licenses/GPUI-NOTICE.txt" "$resources/GPUI-NOTICE.txt"
    install -m 644 "$runtime/libmpv-LICENSE.LGPL" "$resources/libmpv-LICENSE.LGPL"
    install -m 644 "$runtime/ffmpeg-LICENSE.LGPLv2.1" "$resources/ffmpeg-LICENSE.LGPLv2.1"
    install -m 644 "$runtime/ffmpeg-source.json" "$resources/ffmpeg-source.json"
    mkdir "$delivery/Runtime Sources"
    install -m 644 "$runtime"/sources/* "$delivery/Runtime Sources/"
    python3 "$repository/scripts/Relocate-MacOS-Libraries.py" "$runtime/libmpv.2.dylib" \
        "$frameworks" "$resources" "$(brew --prefix)"
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleDevelopmentRegion</key><string>ru</string>
    <key>CFBundleExecutable</key><string>mediadeka</string>
    <key>CFBundleIdentifier</key><string>io.github.starsinc1708.mediadeka</string>
    <key>CFBundleName</key><string>Mediadeka</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>15.0</string>
    <key>LSArchitecturePriority</key><array><string>arm64</string></array>
    <key>NSLocalNetworkUsageDescription</key><string>Mediadeka подключается к серверам Jellyfin и появляется в списке устройств Spotify Connect в локальной сети.</string>
    <key>NSBonjourServices</key><array><string>_spotify-connect._tcp</string></array>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
    plutil -lint "$app/Contents/Info.plist"
    [[ "$(lipo -archs "$binary")" == arm64 ]]
    if otool -L "$binary" | grep -Eq '^[[:space:]]+(/opt/|/usr/local/)'; then
        echo "The application executable links to a library outside the macOS bundle." >&2
        exit 1
    fi
    local identity="${MEDIADEKA_MACOS_SIGN_IDENTITY:--}"
    local signing_flags=(--force --sign "$identity")
    if [[ "$identity" != - ]]; then
        signing_flags+=(--options runtime --timestamp)
    fi
    local dylib
    for dylib in "$frameworks"/*.dylib; do
        codesign "${signing_flags[@]}" "$dylib"
    done
    codesign "${signing_flags[@]}" "$app"
    codesign --verify --deep --strict --verbose=2 "$app"
    write_build_info "$delivery/build-info.json" "$binary" "$library"
    ditto -c -k --sequesterRsrc "$delivery" "$work/mediadeka.zip"
    mv -f "$work/mediadeka.zip" "$package"
    (cd "$output" && shasum -a 256 "$(basename "$package")" > "SHA256SUMS-$platform.txt")
}

case "$platform" in
    linux-x64) make_linux_package ;;
    macos-arm64) make_macos_package ;;
esac
