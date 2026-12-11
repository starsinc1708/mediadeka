#!/usr/bin/env bash

torrent_engine_version=2.0.11
torrent_engine_package=libtorrent-rasterbar2.0t64
torrent_engine_development_package=libtorrent-rasterbar-dev
torrent_engine_debian_version=2.0.11-1
torrent_crypto_package=libssl3t64
torrent_lib=/usr/lib/x86_64-linux-gnu

torrent_worker_fail() {
    printf '%s\n' "$*" >&2
    return 1
}

torrent_debian_host() {
    (
        . /etc/os-release
        [[ "${ID:-}/${VERSION_ID:-}/${VERSION_CODENAME:-}" == debian/13/trixie &&
            "$(dpkg --print-architecture)" == amd64 ]]
    )
}

torrent_installed_version() {
    local package=$1 status architecture version
    IFS=$'\t' read -r status architecture version < <(
        dpkg-query -W -f='${db:Status-Abbrev}\t${Architecture}\t${Version}\n' "$package:amd64"
    ) || return 1
    [[ "$status" == 'ii ' && "$architecture" == amd64 && -n "$version" ]] || return 1
    printf '%s\n' "$version"
}

torrent_require_debian_runtime() {
    torrent_debian_host || torrent_worker_fail 'The paired torrent worker is supported only on Debian 13 (trixie) amd64.' || return
    local actual
    actual="$(torrent_installed_version "$torrent_engine_package")" &&
        [[ "$actual" == "$torrent_engine_debian_version" ]] ||
        torrent_worker_fail "Install $torrent_engine_package:amd64=$torrent_engine_debian_version from signed Debian APT." || return
    torrent_installed_version "$torrent_crypto_package" ||
        torrent_worker_fail "Install $torrent_crypto_package:amd64 from signed Debian APT."
}

torrent_build_worker() {
    local repository=$1 work=$2 development
    torrent_require_debian_runtime > /dev/null || return
    development="$(torrent_installed_version "$torrent_engine_development_package")" &&
        [[ "$development" == "$torrent_engine_debian_version" ]] ||
        torrent_worker_fail "Install $torrent_engine_development_package:amd64=$torrent_engine_debian_version from signed Debian APT." || return
    cmake -S "$repository/native/torrent-worker" -B "$work/torrent-build" \
        -DCMAKE_BUILD_TYPE=Release -DMEDIADEKA_TORRENT_LOCAL_TEST_LIBS=OFF \
        -DLibtorrentRasterbar_DIR="$torrent_lib/cmake/LibtorrentRasterbar" \
        -DOPENSSL_CRYPTO_LIBRARY="$torrent_lib/libcrypto.so" -DOPENSSL_INCLUDE_DIR=/usr/include &&
        cmake --build "$work/torrent-build" --config Release &&
        cmake --install "$work/torrent-build" --config Release --prefix "$work/torrent-runtime"
}

torrent_check_elf() {
    local worker=$1 headers dynamic interpreter needed
    [[ -f "$worker" && -x "$worker" && ! -L "$worker" ]] ||
        torrent_worker_fail 'Missing regular executable torrent worker.' || return
    headers="$(LC_ALL=C readelf -h "$worker")" &&
        grep -Eq '^  Class:[[:space:]]+ELF64$' <<<"$headers" &&
        grep -Eq '^  Machine:[[:space:]]+Advanced Micro Devices X86-64$' <<<"$headers" ||
        torrent_worker_fail 'Torrent worker does not have the Debian amd64 ELF ABI.' || return
    interpreter="$(LC_ALL=C readelf -l "$worker")" &&
        grep -Fq '[Requesting program interpreter: /lib64/ld-linux-x86-64.so.2]' <<<"$interpreter" ||
        torrent_worker_fail 'Torrent worker has unexpected ELF interpreter.' || return
    dynamic="$(LC_ALL=C readelf -d "$worker")" || return
    if grep -Eq '\((RPATH|RUNPATH|AUDIT|DEPAUDIT|FILTER|AUXILIARY)\)' <<<"$dynamic"; then
        torrent_worker_fail 'Torrent worker uses an unexpected library search or audit path.' || return
    fi
    needed="$(sed -n 's/.*(NEEDED).*\[\([^]]*\)\].*/\1/p' <<<"$dynamic")"
    grep -Fxq 'libtorrent-rasterbar.so.2.0' <<<"$needed" &&
        grep -Fxq 'libcrypto.so.3' <<<"$needed" &&
        ! grep -Fq / <<<"$needed" ||
        torrent_worker_fail 'Torrent worker does not request the supported system library ABI.'
}

torrent_check_pair() {
    local binary=$1 pin=$2
    [[ "$pin" =~ ^[0-9a-f]{64}$ ]] &&
        LC_ALL=C grep -aFq -- "$pin" "$binary" ||
        torrent_worker_fail 'The archive worker SHA-256 is not embedded in the paired Mediadeka executable.'
}

torrent_check_runtime_loader() {
    local worker=$1 scratch=$2 metadata resolved package pattern code
    torrent_require_debian_runtime > /dev/null || return
    metadata="$(env -i LC_ALL=C /lib64/ld-linux-x86-64.so.2 --list "$worker")" || return
    for package in "$torrent_engine_package:libtorrent-rasterbar.so.2.0" "$torrent_crypto_package:libcrypto.so.3"; do
        pattern=${package#*:}
        resolved="$(awk -v name="$pattern" '$1 == name && $2 == "=>" { print $3 }' <<<"$metadata")"
        [[ "$resolved" == /* ]] && resolved="$(realpath -e "$resolved")" &&
            [[ "$resolved" == "$torrent_lib/"* ]] &&
            [[ "$(stat -Lc '%u' "$resolved")" == 0 ]] &&
            [[ "$(dpkg-query -S "$resolved")" == "${package%%:*}:amd64: $resolved" ]] ||
            torrent_worker_fail "Torrent worker does not resolve $pattern from the installed system package." || return
    done
    code=0
    (
        cd "$scratch"
        env -i LC_ALL=C /usr/bin/timeout 5s "$worker" </dev/null >worker.stdout 2>worker.stderr
    ) || code=$?
    [[ "$code" == 2 && ! -s "$scratch/worker.stdout" &&
        "$(<"$scratch/worker.stderr")" == 'Torrent worker rejected or did not complete the request.' ]] ||
        torrent_worker_fail 'The packaged worker did not load and reject an empty unapproved request.'
}

torrent_check_archive_identity() {
    local identity
    identity="$(dpkg-deb --show --showformat='${Package}:${Architecture}' "$1")" &&
        [[ "$identity" == "mediadeka:amd64" ]] ||
        torrent_worker_fail 'Expected a mediadeka:amd64 Debian archive.'
}

torrent_check_installed_owners() {
    local path owner
    for path in /usr/bin/mediadeka /usr/lib/mediadeka/{mediadeka,mediadeka-torrent-worker,libmpv.so.2} \
        /usr/share/doc/mediadeka/build-info.json; do
        owner="$(LC_ALL=C dpkg-query -S "$path")" &&
            [[ "$owner" == "mediadeka: $path" || "$owner" == "mediadeka:amd64: $path" ]] ||
            torrent_worker_fail "Installed path is not uniquely owned by mediadeka:amd64: $path" || return
    done
}

torrent_check_archive_paths() {
    torrent_check_archive_identity "$1" || return
    dpkg-deb --fsys-tarfile "$1" | python3 -c '
import sys
import tarfile

required = {
    "usr/lib/mediadeka": ("directory", 0o755),
    "usr/lib/mediadeka/mediadeka": ("file", 0o755),
    "usr/lib/mediadeka/mediadeka-torrent-worker": ("file", 0o755),
    "usr/lib/mediadeka/libmpv.so.2": ("file", 0o755),
    "usr/share/doc/mediadeka/build-info.json": ("file", 0o644),
    "usr/bin/mediadeka": ("link", 0o777),
}
seen = set()
problem = None
with tarfile.open(fileobj=sys.stdin.buffer, mode="r|") as archive:
    for member in archive:
        path = member.name.removeprefix("./").removesuffix("/")
        if path not in required:
            if path.startswith("usr/lib/mediadeka/"):
                problem = problem or f"Unexpected runtime member: {path}"
            continue
        if path in seen:
            problem = problem or f"Duplicate package member: {path}"
        seen.add(path)
        kind, mode = required[path]
        matches = {"file": member.isfile(), "directory": member.isdir(),
                   "link": member.issym() and member.linkname == "../lib/mediadeka/mediadeka"}
        if not matches[kind] or member.uid or member.gid or member.mode != mode:
            problem = problem or f"Unexpected ownership, modes or type for {path}"
while sys.stdin.buffer.read(64 * 1024):
    pass
if problem:
    raise SystemExit(problem)
if missing := required.keys() - seen:
    raise SystemExit(f"Missing package members: {sorted(missing)}")
'
}

torrent_verify_archive() {
    local package=$1 binary=$2 info=$3 scratch=$4 pin
    local worker
    worker="$(dirname "$binary")/mediadeka-torrent-worker"
    torrent_check_archive_paths "$package" || return
    local depends
    depends="$(dpkg-deb --field "$package" Depends)" &&
        grep -Fxq "$torrent_engine_package (= $torrent_engine_debian_version)" < <(
            tr ',' '\n' <<<"$depends" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//'
        ) ||
        torrent_worker_fail 'The paired Debian archive lacks the exact libtorrent runtime dependency.' || return
    pin="$(python3 - "$info" "$torrent_engine_version" "$torrent_engine_package" \
        "$torrent_engine_debian_version" "$torrent_crypto_package" <<'PY'
import json
from pathlib import Path
import sys

info, version, package, revision, crypto = sys.argv[1:]
worker = json.loads(Path(info).read_text())["torrent_worker"]
packages = worker["system_packages"]
if ((worker["engine"], worker["version"], worker["target"], worker["platform"], worker["loader"])
    != ("libtorrent", version, "x86_64-unknown-linux-gnu", "debian-13-amd64", "system")
    or set(packages) != {package, crypto} or packages[package] != revision
    or not isinstance(packages[crypto], str) or not packages[crypto]):
    raise SystemExit("Unexpected torrent worker ABI provenance in the archive.")
print(worker["sha256"])
PY
    )" || return
    torrent_check_pair "$binary" "$pin" && torrent_check_elf "$worker" &&
        torrent_check_runtime_loader "$worker" "$scratch"
}

torrent_verify_installed() {
    local package=$1 extracted_binary=$2 extracted_info=$3 scratch=$4
    local installed=/usr/lib/mediadeka expected installed_version path relative
    expected="$(dpkg-deb --field "$package" Version)" &&
        installed_version="$(torrent_installed_version mediadeka)" &&
        [[ "$expected" == "$installed_version" ]] ||
        torrent_worker_fail 'The exact Mediadeka archive has not been installed through dpkg/apt.' || return
    torrent_check_installed_owners || return
    for path in /usr/lib "$installed" "$installed/mediadeka" "$installed/mediadeka-torrent-worker"; do
        [[ ! -L "$path" && "$(stat -c '%u:%g:%a' "$path")" == 0:0:755 ]] ||
            torrent_worker_fail "Untrusted ownership or modes: $path" || return
    done
    [[ -L /usr/bin/mediadeka && "$(stat -c '%u:%g' /usr/bin/mediadeka)" == 0:0 &&
        "$(readlink -f /usr/bin/mediadeka)" == "$installed/mediadeka" ]] ||
        torrent_worker_fail 'The installed launcher does not point to the verified Mediadeka executable.' || return
    for relative in mediadeka mediadeka-torrent-worker libmpv.so.2; do
        cmp --silent "$installed/$relative" "$(dirname "$extracted_binary")/$relative" ||
            torrent_worker_fail "Installed $relative differs from the verified archive." || return
    done
    cmp --silent /usr/share/doc/mediadeka/build-info.json "$extracted_info" &&
        torrent_check_runtime_loader "$installed/mediadeka-torrent-worker" "$scratch"
}
