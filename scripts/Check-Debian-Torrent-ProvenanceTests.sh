#!/usr/bin/env bash
set -euo pipefail

source "$(dirname "${BASH_SOURCE[0]}")/Linux-Torrent-Worker-Release.sh"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/pkg/DEBIAN" "$work/db/info" "$work/db/updates"

reject() {
    if "$@" >"$work/rejection" 2>&1; then
        printf 'Unexpected acceptance: %s\n' "$*" >&2
        exit 1
    fi
}

archive() {
    printf 'Package: %s\nVersion: 1\nArchitecture: %s\nMaintainer: Test <test@example.invalid>\nDescription: fixture\n' \
        "$1" "$2" >"$work/pkg/DEBIAN/control"
    dpkg-deb --root-owner-group --build "$work/pkg" "$work/fixture.deb" >/dev/null
}

archive mediadeka amd64
torrent_check_archive_identity "$work/fixture.deb"
archive other-player amd64
reject torrent_check_archive_identity "$work/fixture.deb"
archive mediadeka arm64
reject torrent_check_archive_identity "$work/fixture.deb"

dpkg-query() { command dpkg-query --admindir="$work/db" "$@"; }
for pkg in mediadeka other-player; do
    printf 'Package: %s\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1\nMaintainer: Test <test@example.invalid>\nDescription: fixture\n\n' \
        "$pkg" >>"$work/db/status"
    : >"$work/db/info/$pkg.list"
done
paths=(/usr/bin/mediadeka /usr/lib/mediadeka/mediadeka /usr/lib/mediadeka/mediadeka-torrent-worker
    /usr/lib/mediadeka/libmpv.so.2 /usr/share/doc/mediadeka/build-info.json)
printf '%s\n' "${paths[@]}" >"$work/db/info/mediadeka.list"
torrent_check_installed_owners
for path in "${paths[@]}"; do
    grep -Fxv "$path" "$work/db/info/mediadeka.list" >"$work/db/info/subset"
    mv "$work/db/info/subset" "$work/db/info/mediadeka.list"
    reject torrent_check_installed_owners
    printf '%s\n' "$path" >"$work/db/info/other-player.list"
    reject torrent_check_installed_owners
    printf '%s\n' "$path" >>"$work/db/info/mediadeka.list"
    reject torrent_check_installed_owners
    : >"$work/db/info/other-player.list"
done
torrent_check_installed_owners
printf 'Passed Debian archive identity and installed package ownership checks (private dpkg fixtures only).\n'
