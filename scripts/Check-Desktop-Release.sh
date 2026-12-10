#!/usr/bin/env bash
set -euo pipefail

mode="${2:-}"
if [[ $# -lt 1 || $# -gt 2 ]]; then
    echo "Usage: bash scripts/Check-Desktop-Release.sh <package> [--live-soloist | --silent-video-only | --verify-worker-only | --verify-installed-worker]" >&2
    exit 2
fi
case "$mode" in
    ""|--live-soloist|--silent-video-only|--verify-worker-only|--verify-installed-worker) ;;
    *) echo "Unsupported package check mode: $mode" >&2; exit 2 ;;
esac
package="$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"
repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
work="$(mktemp -d)"
app_pid=
pulse_pid=
previous_output=
keychain=
previous_keychain=
previous_keychains=()
cleanup() {
    if [[ -n "$app_pid" ]]; then kill "$app_pid" 2>/dev/null || true; wait "$app_pid" 2>/dev/null || true; fi
    if [[ -n "$pulse_pid" ]]; then kill "$pulse_pid" 2>/dev/null || true; wait "$pulse_pid" 2>/dev/null || true; fi
    if [[ -n "$previous_output" ]]; then SwitchAudioSource -t output -s "$previous_output" || true; fi
    if [[ -n "$keychain" ]]; then
        security list-keychains -d user -s "${previous_keychains[@]}" || true
        security default-keychain -d user -s "$previous_keychain" || true
        security delete-keychain "$keychain" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

mkdir "$work/extracted" "$work/gui-profile" "$work/audio-profile" "$work/video-profile" \
    "$work/soloist-profile" "$work/jellyfin-profile" "$work/soundcloud-profile"
unset MEDIADEKA_LIBMPV_PATH
export MEDIADEKA_PROFILE_DIR="$work/gui-profile"

check_gui_profile() {
    for _ in {1..100}; do
        if [[ -f "$MEDIADEKA_PROFILE_DIR/mediadeka.sqlite3" ]]; then return 0; fi
        sleep .1
    done
    echo "The application did not initialize its isolated profile." >&2
    return 1
}

verify_build_info() {
    local binary="$1" library="$2" info="$3" target="$4" revision
    revision="$(git -C "$repository" rev-parse --verify HEAD)"
    python3 - "$binary" "$library" "$info" "$target" "$revision" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

binary, library, info, target, revision = sys.argv[1:]
build = json.loads(Path(info).read_text())

def digest(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()

if (build["target"], build["git_commit"], build["working_tree_dirty"]) != (target, revision, False):
    raise SystemExit("Package source revision, target or build state does not match the test checkout.")
if build["executable_sha256"] != digest(binary) or build["libmpv"]["sha256"] != digest(library):
    raise SystemExit("A packaged binary does not match its build metadata.")
worker = Path(binary).resolve().parent / "mediadeka-torrent-worker"
native = build.get("torrent_worker")
enabled = "bundled-torrent-worker" in build.get("features", [])
if enabled and target != "x86_64-unknown-linux-gnu":
    raise SystemExit("Native torrent worker releases are not supported on this platform.")
if enabled != bool(native) or enabled != worker.exists() or worker.is_symlink() or (enabled and not worker.is_file()):
    raise SystemExit("Packaged torrent worker does not match the enabled features.")
if enabled and native["sha256"] != digest(worker):
    raise SystemExit("The packaged torrent worker does not match the release metadata.")
print(f"Verified package at {revision} for {target}, bundled libmpv {build['libmpv']['version']}")
PY
}

run_linux_gui() {
    env -u WAYLAND_DISPLAY xvfb-run -a bash -euo pipefail -c '
        "$1" &
        app=$!
        trap "kill \"$app\" 2>/dev/null || true; wait \"$app\" 2>/dev/null || true" EXIT
        timeout 20s xdotool search --sync --onlyvisible --name "^Mediadeka$"
    ' _ "$1"
    check_gui_profile
}

run_macos_gui() {
    cat > "$work/window.swift" <<'SWIFT'
import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2, let process = Int(CommandLine.arguments[1]) else {
    fatalError("Expected the process ID of the packaged application")
}
for _ in 0..<100 {
    let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]]
    if windows?.contains(where: {
        ($0[kCGWindowOwnerPID as String] as? Int) == process
            && ($0[kCGWindowLayer as String] as? Int) == 0
    }) == true {
        print("Found a native Mediadeka window")
        exit(0)
    }
    Thread.sleep(forTimeInterval: 0.1)
}
FileHandle.standardError.write(Data("Mediadeka did not open an on-screen window.\n".utf8))
exit(1)
SWIFT
    "$1" > "$work/gui.log" 2>&1 &
    app_pid=$!
    if ! check_gui_profile || ! swift "$work/window.swift" "$app_pid" || ! kill -0 "$app_pid" 2>/dev/null; then
        cat "$work/gui.log" >&2
        return 1
    fi
    kill "$app_pid"
    wait "$app_pid" || true
    app_pid=
}

start_linux_audio() {
    export PULSE_RUNTIME_PATH="$work/pulse" PIPEWIRE_RUNTIME_DIR="$work/no-pipewire"
    export PULSE_SERVER="unix:$PULSE_RUNTIME_PATH/native" PULSE_COOKIE="$work/pulse.cookie"
    install -d -m 700 "$PULSE_RUNTIME_PATH" "$PIPEWIRE_RUNTIME_DIR"
    cat > "$work/ci.pa" <<PULSE
load-module module-native-protocol-unix socket="$PULSE_RUNTIME_PATH/native" auth-cookie="$PULSE_COOKIE"
load-module module-null-sink sink_name=mediadeka_ci format=s16le rate=48000 channels=2
set-default-sink mediadeka_ci
PULSE
    pulseaudio -n --daemonize=no --exit-idle-time=-1 --log-target=stderr \
        --file "$work/ci.pa" > "$work/pulse.log" 2>&1 &
    pulse_pid=$!
    for _ in {1..50}; do
        if pactl info >/dev/null 2>&1; then
            pactl list short sinks
            pactl list short sources
            export MEDIADEKA_AUDIO_EXPECTED_OUTPUT=pulse MEDIADEKA_AUDIO_MONITOR_SOURCE=mediadeka_ci.monitor
            return 0
        fi
        sleep .1
    done
    cat "$work/pulse.log" >&2
    return 1
}

start_macos_audio() {
    export MEDIADEKA_AUDIO_EXPECTED_OUTPUT=coreaudio
    if [[ "${MEDIADEKA_TEST_MACOS_LOOPBACK:-}" == 1 ]]; then
        if ! SwitchAudioSource -a -t output | grep -Fxq 'BlackHole 2ch'; then
            sudo killall coreaudiod
        fi
        for _ in {1..30}; do
            if SwitchAudioSource -a -t output | grep -Fxq 'BlackHole 2ch'; then
                previous_output="$(SwitchAudioSource -c -t output)"
                SwitchAudioSource -t output -s 'BlackHole 2ch'
                [[ "$(SwitchAudioSource -c -t output)" == 'BlackHole 2ch' ]]
                return 0
            fi
            sleep .5
        done
        echo "CoreAudio did not expose the loopback output." >&2
        return 1
    fi
}

case "$(uname -s):$(uname -m)" in
    Linux:x86_64)
        if [[ "$mode" == --verify-worker-only || "$mode" == --verify-installed-worker ]]; then
            source "$repository/scripts/Linux-Torrent-Worker-Release.sh"
            torrent_check_archive_paths "$package"
        fi
        dpkg-deb --extract "$package" "$work/extracted"
        binary="$work/extracted/usr/bin/mediadeka"
        library="$work/extracted/usr/lib/mediadeka/libmpv.so.2"
        [[ "$(file -Lb "$binary")" == *'ELF 64-bit'*'x86-64'* ]]
        info="$work/extracted/usr/share/doc/mediadeka/build-info.json"
        verify_build_info "$binary" "$library" "$info" x86_64-unknown-linux-gnu
        python3 "$repository/scripts/Check-Desktop-Runtime-Sources.py" linux "$work/extracted"
        package_binary="$(readlink -f "$binary")"
        if [[ -f "$(dirname "$package_binary")/mediadeka-torrent-worker" ]]; then
            source "$repository/scripts/Linux-Torrent-Worker-Release.sh"
            mkdir "$work/worker-runtime"
            torrent_verify_archive "$package" "$package_binary" "$info" "$work/worker-runtime"
            echo "Paired Debian worker archive verified against the installed system ABI; extracted only."
            if [[ "$mode" == --verify-installed-worker ]]; then
                torrent_verify_installed "$package" "$package_binary" "$info" "$work/worker-runtime"
                echo "The dpkg-installed Mediadeka and worker match the verified archive."
                exit 0
            fi
            if [[ "$mode" == --verify-worker-only ]]; then exit 0; fi
        elif [[ "$mode" == --verify-worker-only || "$mode" == --verify-installed-worker ]]; then
            echo "The supplied archive does not contain a paired torrent worker." >&2
            exit 1
        fi
        ldd "$binary" "$library" | tee "$work/ldd.log"
        if grep -Fq 'not found' "$work/ldd.log"; then exit 1; fi
        if [[ "$mode" != --silent-video-only ]]; then
            run_linux_gui "$binary"
            start_linux_audio
        fi
        test_directory="$work/test-package"
        mkdir "$test_directory"
        cp "$library" "$test_directory/"
        ;;
    Darwin:arm64)
        if [[ "$mode" == --verify-worker-only || "$mode" == --verify-installed-worker ]]; then
            echo "macOS torrent worker packages are not enabled." >&2
            exit 1
        fi
        ditto -x -k "$package" "$work/extracted"
        app="$work/extracted/Mediadeka.app"
        binary="$app/Contents/MacOS/mediadeka"
        library="$app/Contents/Frameworks/libmpv.2.dylib"
        [[ "$(lipo -archs "$binary")" == arm64 ]]
        codesign --verify --deep --strict --verbose=2 "$app"
        verify_build_info "$binary" "$library" \
            "$work/extracted/build-info.json" aarch64-apple-darwin
        python3 "$repository/scripts/Check-Desktop-Runtime-Sources.py" macos "$work/extracted"
        if [[ "$mode" != --silent-video-only ]]; then
            run_macos_gui "$binary"
            start_macos_audio
        fi
        test_directory="$work/NativeTests.app/Contents/MacOS"
        mkdir -p "$test_directory"
        ditto "$app/Contents/Frameworks" "$test_directory/../Frameworks"
        ;;
    *)
        echo "This script supports Linux x64 and macOS arm64." >&2
        exit 1
        ;;
esac

cd "$repository/app2"
cargo test --locked --features capture --lib --no-run --message-format=json > "$work/cargo.jsonl"
test_executable="$(python3 - "$work/cargo.jsonl" <<'PY'
import json
import sys

with open(sys.argv[1]) as messages:
    for line in messages:
        message = json.loads(line)
        if (message.get("reason") == "compiler-artifact" and message.get("executable")
                and message["profile"]["test"] and message["target"]["name"] == "mediadeka"):
            print(message["executable"])
            break
    else:
        raise SystemExit("Cargo did not produce the Mediadeka library test executable.")
PY
)"
install -m 755 "$test_executable" "$test_directory/mediadeka-native-tests"

run_native_test() {
    local test_name="$1" profile="$2" log="$3"
    MEDIADEKA_PROFILE_DIR="$profile" "$test_directory/mediadeka-native-tests" \
        --exact "$test_name" --ignored --nocapture | tee "$log"
    grep -Fqx "test $test_name ... ok" "$log"
}

run_video_tests() {
    run_native_test playback::video::tests::sparse_video_keeps_old_checkpoint_until_mpv_confirms_seek \
        "$work/video-profile" "$work/native-video.log"
    local network_test=playback::video::tests::unix_network_video_uses_relay_and_confirms_seek
    env MEDIADEKA_PROFILE_DIR="$work/video-profile" \
        http_proxy=http://127.0.0.1:1 HTTP_PROXY=http://127.0.0.1:1 \
        https_proxy=http://127.0.0.1:1 HTTPS_PROXY=http://127.0.0.1:1 \
        all_proxy=http://127.0.0.1:1 ALL_PROXY=http://127.0.0.1:1 no_proxy= NO_PROXY= \
        "$test_directory/mediadeka-native-tests" --exact "$network_test" --ignored --nocapture \
        | tee "$work/native-network-video.log"
    grep -Fqx "test $network_test ... ok" "$work/native-network-video.log"
}

if [[ "$mode" == --silent-video-only ]]; then
    run_video_tests
    exit 0
fi

run_native_test playback::tests::unix::native_audio_transport_and_http_stream \
    "$work/audio-profile" "$work/native-audio.log"
if [[ "$mode" == --live-soloist ]]; then
    run_native_test soloist::install::unix::tests::live_desktop_install_from_spotify_cdn \
        "$work/soloist-profile" "$work/native-spotify-installer.log"
fi

jellyfin_test=playback::tests::unix::native_jellyfin_plays_authenticated_stream_from_saved_profile
if [[ "$(uname -s)" == Linux ]]; then
    keyring_dir="$work/linux-keyring"
    mkdir -p "$keyring_dir/data" "$keyring_dir/config"
    install -d -m 700 "$keyring_dir/runtime"
    env -u GNOME_KEYRING_CONTROL HOME="$keyring_dir" \
        XDG_DATA_HOME="$keyring_dir/data" XDG_CONFIG_HOME="$keyring_dir/config" XDG_RUNTIME_DIR="$keyring_dir/runtime" \
        MEDIADEKA_PROFILE_DIR="$work/jellyfin-profile" dbus-run-session -- bash -euo pipefail -c '
            printf "%s\n" "isolated-mediadeka-test-keyring" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
            "$1" --exact "$2" --ignored --nocapture
        ' _ "$test_directory/mediadeka-native-tests" "$jellyfin_test" | tee "$work/native-jellyfin.log"
    grep -Fqx "test $jellyfin_test ... ok" "$work/native-jellyfin.log"
    soundcloud_test=providers::soundcloud::browser_linux::view::tests::native_browser_opens_and_uses_a_scoped_cookie_database
    env -u WAYLAND_DISPLAY MEDIADEKA_PROFILE_DIR="$work/soundcloud-profile" \
        dbus-run-session -- xvfb-run -a "$test_directory/mediadeka-native-tests" \
        --exact "$soundcloud_test" --ignored --nocapture | tee "$work/native-soundcloud.log"
    grep -Fqx "test $soundcloud_test ... ok" "$work/native-soundcloud.log"
else
    previous_keychain="$(security default-keychain -d user | sed -E 's/^[[:space:]]*"//; s/"[[:space:]]*$//')"
    test -n "$previous_keychain"
    keychain_search="$(security list-keychains -d user | sed -E 's/^[[:space:]]*"//; s/"[[:space:]]*$//')"
    test -n "$keychain_search"
    while IFS= read -r entry; do
        if [[ -n "$entry" ]]; then previous_keychains+=("$entry"); fi
    done <<< "$keychain_search"
    keychain_password="$(python3 -c 'import secrets; print(secrets.token_hex(24))')"
    security create-keychain -p "$keychain_password" "$work/jellyfin-test.keychain-db"
    keychain="$work/jellyfin-test.keychain-db"
    security list-keychains -d user -s "$keychain" "${previous_keychains[@]}"
    security default-keychain -d user -s "$keychain"
    security unlock-keychain -p "$keychain_password" "$keychain"
    run_native_test "$jellyfin_test" "$work/jellyfin-profile" "$work/native-jellyfin.log"
fi

run_video_tests
