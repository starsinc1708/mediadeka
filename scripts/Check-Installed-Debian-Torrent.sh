#!/usr/bin/env bash
set -euo pipefail

[[ $# -eq 1 && "$(id -u)" -eq 0 ]] || {
    echo 'Usage: inside the isolated Debian CI container, pass the evidence directory.' >&2
    exit 2
}
repository="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
source "$repository/scripts/Linux-Torrent-Worker-Release.sh"
torrent_require_debian_runtime >/dev/null
test "$(stat -c '%u:%a' /usr/lib/mediadeka/mediadeka)" = 0:755
test "$(stat -c '%u:%a' /usr/lib/mediadeka/mediadeka-torrent-worker)" = 0:755
test "$(readlink -f /usr/bin/mediadeka)" = /usr/lib/mediadeka/mediadeka
evidence="$(mkdir -p "$1" && realpath "$1")"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
test_user=mediadeka-ci
if ! id "$test_user" >/dev/null 2>&1; then
    useradd --system --no-create-home --shell /usr/sbin/nologin "$test_user"
fi
mkdir "$work/home" "$work/config" "$work/data" "$work/runtime" "$work/bin"
chmod 0700 "$work/runtime"
cd "$repository/app2"
export MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256
MEDIADEKA_BUNDLED_TORRENT_WORKER_SHA256="$(sha256sum /usr/lib/mediadeka/mediadeka-torrent-worker | cut -d ' ' -f1)"
cargo test --locked --release --features capture,bundled-torrent-worker --lib --no-run --message-format=json \
    > "$work/cargo.jsonl"
test_binary="$(python3 - "$work/cargo.jsonl" <<'PY'
import json
import sys
with open(sys.argv[1]) as messages:
    for line in messages:
        action = json.loads(line)
        if (action.get("reason") == "compiler-artifact" and action.get("executable")
            and action["profile"]["test"] and action["target"]["name"] == "mediadeka"):
            print(action["executable"])
            break
    else:
        raise SystemExit("Cargo did not produce the release acceptance binary.")
PY
)"
install -m 755 "$test_binary" "$work/bin/mediadeka-tests"
chown -R "$test_user" "$work"
{
    git rev-parse HEAD HEAD^{tree}
    sha256sum /usr/lib/mediadeka/mediadeka /usr/lib/mediadeka/mediadeka-torrent-worker \
        /usr/lib/mediadeka/libmpv.so.2 "$work/bin/mediadeka-tests"
    dpkg-query -W mediadeka "$torrent_engine_package" "$torrent_crypto_package"
} | tee "$evidence/provenance.log"
case_name=acquisition::acceptance::network_acceptance::native::installed_debian::dpkg_installed_desktop_resumes_approved_album_through_its_packaged_worker
printf 'Running exact installed-desktop test: %s\n' "$case_name" | tee "$evidence/installed-album.log"
runuser -u "$test_user" -- env -i PATH=/usr/local/bin:/usr/bin:/bin \
    HOME="$work/home" LC_ALL=C.UTF-8 XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" \
    XDG_RUNTIME_DIR="$work/runtime" TMPDIR="$work" MEDIADEKA_ACCEPT_INSTALLED_DEBIAN=1 \
    timeout 110s dbus-run-session -- xvfb-run -a -s '-screen 0 1280x900x24' \
    "$work/bin/mediadeka-tests" --exact "$case_name" --ignored --nocapture \
    | tee -a "$evidence/installed-album.log"
grep -Fq 'test result: ok. 1 passed; 0 failed;' "$evidence/installed-album.log"
