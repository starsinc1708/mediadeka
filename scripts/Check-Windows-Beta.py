import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys
import tarfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
PREVIOUS_SHA256 = "b7a34e20d484949146df6472fa256ff823f6b5d82188c32f13d046a476d0faea"
PREVIOUS_REVISION = "119bbc70ff35348d5a5563a6cd2af700fe7d9377"
DATABASE = "mediadeka.sqlite3"
PACKAGE = "Mediadeka-0.4.0-beta-windows-x64"
VC_RUNTIME = ("vcruntime140.dll", "vcruntime140_1.dll")
MEDIA_SOURCES = {
    "libmpv": ("mpv-player/mpv", ("LICENSE.LGPL", "LICENSE.GPL")),
    "FFmpeg": ("FFmpeg/FFmpeg", (
        "COPYING.LGPLv2.1", "COPYING.LGPLv3", "COPYING.GPLv2", "COPYING.GPLv3", "LICENSE.md",
    )),
    "zhongfly-mpv-winbuild": ("zhongfly/mpv-winbuild", ()),
    "shinchiro-mpv-winbuild-cmake": ("shinchiro/mpv-winbuild-cmake", ()),
}
PROFILE_PREFERENCES_DEFAULTS = {
    "display_name": "",
    "auto_refresh": 1,
    "download_folder": None,
    "download_mib_per_second": 0,
    "interface_size": 100,
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def run(command, evidence, env, expected=0, timeout=120):
    with evidence.open("xb") as log:
        result = subprocess.run(
            command, cwd=evidence.parent, env=env, stdout=log,
            stderr=subprocess.STDOUT, timeout=timeout, check=False,
        )
    require(result.returncode == expected, f"Exit {result.returncode}, expected {expected}. See {evidence}")


def launch(executable, profile, evidence, env, element, enter_guest=False, *, reuse=False, app_local=False):
    switches = ["-EnterGuest"] if enter_guest else []
    if reuse:
        switches.append("-ReuseProfile")
    if app_local:
        switches.append("-RequireAppLocalVCRuntime")
    run(
        ["powershell.exe", "-STA", "-NoProfile", "-File", ROOT / "app2/scripts/check-window.ps1",
         "-Executable", executable, "-Evidence", evidence.with_suffix(""),
         "-ExpectedElementId", element, "-StartupTimeoutSeconds", "30", "-Interactive", *switches],
        evidence, {**env, "MEDIADEKA_PROFILE_DIR": str(profile)}, timeout=150,
    )


def export(executable, profile, evidence, env, version, expected=0):
    run(
        [executable, "--profile-backup", "export", evidence, "--profile", profile],
        evidence.with_suffix(".log"), env, expected,
    )
    if expected:
        require(not evidence.exists(), "An incompatible profile was exported")
        return None
    snapshot = read_json(evidence)
    require(snapshot["app_version"] == version, f"Unexpected application version in {evidence}")
    require(snapshot["format"] == "mediadeka-profile-backup", f"Unexpected format in {evidence}")
    if snapshot["schema_version"] >= 74:
        require(snapshot["sections"]["settings"].get("local_preferences") is None,
                "The installed application exported customized preferences for an unchanged profile")
    return snapshot["schema_version"]


def verify_package(install, revision):
    info = read_json(install / "build-info.json")
    require(
        (info["version"], info["channel"], info["target"], info["profile"],
         info["git_commit"], info["working_tree_dirty"], set(info["features"])) ==
        ("0.4.0", "beta", "x86_64-pc-windows-msvc", "release",
         revision, False, {"embedded-dxbc", "windows-torrent-worker"}),
        "Windows package provenance differs from the expected clean revision",
    )
    lock = subprocess.check_output(["git", "-C", ROOT, "show", f"{revision}:app2/Cargo.lock"])
    lf = lock.replace(b"\r\n", b"\n")
    checkout_hashes = {hashlib.sha256(data).hexdigest() for data in (lf, lf.replace(b"\n", b"\r\n"))}
    require(info["cargo_lock_sha256"] in checkout_hashes,
            "Windows package Cargo.lock differs from the expected revision")
    worker = read_json(install / "torrent-worker-build-info.json")
    require(
        (worker["git_commit"], worker["working_tree_dirty"], worker["worker_sha256"]) ==
        (revision, False, info["torrent_worker_sha256"]),
        "Installed application and worker provenance differ",
    )
    hashes = {
        "mediadeka.exe": info["executable_sha256"],
        "libmpv-2.dll": info["libmpv_sha256"],
        "mediadeka-torrent-worker.exe": info["torrent_worker_sha256"],
        **info["bundled_runtime_sha256"],
    }
    require(set(info["bundled_runtime_sha256"]) == {"vulkan-1.dll", *VC_RUNTIME},
            "Unexpected bundled runtime inventory")
    for member, sha256 in hashes.items():
        require(digest(install / member) == sha256, f"{member} differs from build metadata")
    for name in ("torrent-worker-libtorrent.txt", "torrent-worker-openssl.txt", "Vulkan-Loader.txt",
                 "libmpv-LICENSE.LGPL", "FFmpeg-COPYING.LGPLv3"):
        with (install / "licenses" / name).open("rb") as notice:
            require(notice.read(1), f"Empty notice {name}")
    return info


def verify_media_sources(dist, payload, build):
    sources = build["media_sources"]
    require(sorted(entry["component"] for entry in sources) == sorted(MEDIA_SOURCES),
            "Unexpected Windows media source inventory")
    checksums = {}
    for entry in sources:
        component = entry["component"]
        repository, notices = MEDIA_SOURCES[component]
        revision = entry["revision"]
        archive_name = f"{component}-source.tar.gz"
        require(re.fullmatch(r"[a-f0-9]{40}", revision) and entry["source_archive"] == archive_name and
                entry["source_url"] == f"https://codeload.github.com/{repository}/tar.gz/{revision}",
                f"Invalid {component} source metadata")
        if component == "FFmpeg":
            ffmpeg = build["ffmpeg_upstream_build"]
            require(re.fullmatch(rf"N-[0-9]+-g{revision[:9]}", ffmpeg["version"]) and
                    re.fullmatch(r"[a-f0-9]{64}", ffmpeg["companion_sha256"]) and
                    ffmpeg["companion_configure_version3"] is True and
                    ffmpeg["companion_configure_gpl"] is False and
                    ffmpeg["companion_configure_nonfree"] is False,
                    "Windows FFmpeg companion provenance differs from the recorded LGPL build")
        name = f"{PACKAGE}-media-sources/{archive_name}"
        path = dist / name
        sha256 = digest(path)
        require(sha256 == entry["source_sha256"], f"{component} source archive differs from build metadata")
        checksums[name] = sha256
        prefix = f"{repository.split('/')[-1]}-{revision}"
        with tarfile.open(path, "r:gz") as archive:
            for notice in notices:
                member = archive.getmember(f"{prefix}/{notice}")
                require(member.isfile() and member.size > 0, f"Missing upstream {component} {notice}")
                with archive.extractfile(member) as original:
                    packed = payload / "licenses" / f"{component}-{notice}"
                    with packed.open("rb") as bundled:
                        require(bundled.read() == original.read(), f"{packed.name} differs from upstream archive")
            if component == "zhongfly-mpv-winbuild":
                patch = archive.getmember(f"{prefix}/compile-lgpl-libmpv.patch")
                require(patch.isfile() and patch.size > 0, "Missing upstream LGPL build patch")
    return checksums


def verify_dist(dist, revision, installed=None):
    require(re.fullmatch(r"[a-f0-9]{40}", revision), "Expected a full Git commit SHA")
    archive_name = f"{PACKAGE}.zip"
    setup_name = f"{PACKAGE}-setup.exe"
    with zipfile.ZipFile(dist / archive_name) as archive:
        names = [member.filename.casefold() for member in archive.infolist()]
        require(len(names) == len(set(names)), "Duplicate Windows ZIP member")
        payload = zipfile.Path(archive)
        build = verify_package(payload, revision)
        verified = verify_media_sources(dist, payload, build)
        installed_members = None
        if installed is not None:
            files = {path.relative_to(installed).as_posix(): path
                     for path in installed.rglob("*") if path.is_file()}
            members = {member.filename for member in archive.infolist() if not member.is_dir()}
            require(files.keys() == members, "Installed file inventory differs from the Windows ZIP")
            for name, path in sorted(files.items()):
                require(not path.is_symlink() and digest(path) == digest(payload / name),
                        f"Installed {name} differs from the Windows ZIP")
            installed_members = len(files)
    verified.update({
        archive_name: digest(dist / archive_name),
        setup_name: digest(dist / setup_name),
        f"{PACKAGE}/mediadeka.exe": build["executable_sha256"],
        f"{PACKAGE}/mediadeka-torrent-worker.exe": build["torrent_worker_sha256"],
    })
    recorded = {}
    for line in (dist / "SHA256SUMS-windows-x64-beta.txt").read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([a-f0-9]{64}) \*(.+)", line)
        require(match, "Invalid Windows checksum entry")
        checksum, name = match.groups()
        require(name not in recorded, f"Duplicate checksum entry: {name}")
        recorded[name] = checksum
    require(recorded.keys() == verified.keys(), "Windows checksum file differs from the dist inventory")
    for name, sha256 in verified.items():
        require(recorded[name] == sha256, f"Windows checksum file differs for {name}")
    return dict(passed=True, revision=revision, mode="distribution", sha256=verified, build=build,
                installed_members_verified=installed_members)


def check_windows_runtime(evidence, env):
    import winreg

    version = sys.getwindowsversion()
    require(sys.maxsize > 2**32 and env.get("PROCESSOR_ARCHITECTURE", "").upper() == "AMD64" and
            version.product_type == 1 and version.build >= 26200,
            "Use x64 Python on client Windows 11 25H2 x64 or newer")
    current_version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, current_version) as key:
        edition = winreg.QueryValueEx(key, "EditionID")[0]
        display_version = winreg.QueryValueEx(key, "DisplayVersion")[0]
        update_revision = winreg.QueryValueEx(key, "UBR")[0]
    windows = Path(env["SYSTEMROOT"])
    search_dirs = {windows, windows / "System32", windows / "SysWOW64"}
    for item in env.get("PATH", "").split(os.pathsep):
        if item:
            directory = Path(item.strip('"'))
            require(directory.is_absolute(), "Use an absolute PATH on the clean Windows stand")
            search_dirs.add(directory)
    found = sorted(str(folder / name) for folder in search_dirs for name in VC_RUNTIME
                   if (folder / name).is_file())
    registered = {}
    for arch, view in (("x64", winreg.KEY_WOW64_64KEY), ("x86", winreg.KEY_WOW64_32KEY)):
        key = rf"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\{arch}"
        try:
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, key, access=winreg.KEY_READ | view) as runtime:
                registered[arch] = winreg.QueryValueEx(runtime, "Installed")[0]
        except FileNotFoundError:
            registered[arch] = None
    snapshot = dict(windows_version=[version.major, version.minor, version.build], architecture="AMD64", edition=edition,
                    display_version=display_version, update_revision=update_revision,
                    registered=registered, dlls=found)
    evidence.write_text(json.dumps(snapshot, indent=2), encoding="utf-8")
    require(not found and not any(registered.values()), f"VC++ runtime detected. See {evidence}")


def sqlite_connection(profile, writable=False):
    uri = (profile / DATABASE).as_uri() + ("?mode=rw" if writable else "?mode=ro")
    connection = sqlite3.connect(uri, uri=True)
    connection.execute("PRAGMA foreign_keys=ON")
    for name in ("mediadeka_normalize", "mediadeka_search_normalize"):
        connection.create_function(name, 1, str.lower, deterministic=True)
    return closing(connection)


def seed_previous(profile, track):
    rules = json.dumps(dict(source="local", artist=None, history="any", liked="any", offline_only=True))
    payload = dict(id=str(track), title="Upgrade tone", artist="Mediadeka fixture", album=None,
                   artwork=None, added=None, duration=1, media={"File": str(track)})
    with sqlite_connection(profile, writable=True) as db, db:
        db.execute("INSERT INTO startup (id, kind) VALUES (1, 'guest')")
        db.execute("INSERT INTO interface_language VALUES (1, 'en')")
        db.execute("INSERT INTO workspace_route VALUES (1, ?)", (json.dumps("History"),))
        db.execute("INSERT INTO sound_preferences VALUES (1, ?)", ('{"prefer_uncensored":true}',))
        db.execute("INSERT INTO local_playlist (id, name) VALUES (1, 'Upgrade playlist')")
        db.execute("""INSERT INTO local_playlist_track
                       (playlist_id, ordinal, path, title, artist, duration, added)
                       VALUES (1, 0, ?, 'Upgrade tone', 'Mediadeka fixture', 1, '2026-01-01')""", (str(track),))
        db.execute("""INSERT INTO listening_history
                       (started, playlist_kind, provider, profile_id, playlist_id, platform, source_kind, source_provider, track)
                       VALUES (1767225600, 'local', '', '', '1', '', 'local', '', ?)""", (json.dumps(payload),))
        db.execute("INSERT INTO smart_playlist VALUES (42, 'Upgrade local rule', 1, ?)", (rules,))
        db.execute("UPDATE sqlite_sequence SET seq=77 WHERE name='smart_playlist'")
        db.execute("INSERT INTO favorite_track VALUES ('local', '', '', ?)", (str(track),))


def verify_profile_preference_defaults(db):
    columns = ", ".join(PROFILE_PREFERENCES_DEFAULTS)
    defaults = tuple(PROFILE_PREFERENCES_DEFAULTS.values())
    actual = db.execute(f"SELECT {columns} FROM profile_preferences").fetchall()
    require(actual in ([], [defaults]), "Unexpected persisted preferences after profile migration")
    ddl = db.execute("SELECT sql FROM sqlite_schema WHERE name='profile_preferences' AND type='table'").fetchone()
    require(ddl is not None, "Missing profile preferences table")
    with closing(sqlite3.connect(":memory:")) as scratch:
        scratch.execute(ddl[0])
        row = scratch.execute(f"INSERT INTO profile_preferences DEFAULT VALUES RETURNING {columns}").fetchone()
    require(row == defaults, f"Profile preferences defaults differ: {row}")


def profile_state(profile, schema, allow_unset_guest=False):
    with sqlite_connection(profile) as db:
        require(db.execute("PRAGMA user_version").fetchone() == (schema,), f"Wrong schema in {profile}")
        require(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], f"Damaged profile {profile}")
        require(not db.execute("PRAGMA foreign_key_check").fetchall(), f"Broken references in {profile}")
        routes = [[], [("guest", None, None)]] if allow_unset_guest else [[("guest", None, None)]]
        require(db.execute("SELECT kind, provider, profile_id FROM startup").fetchall() in routes,
                f"Guest mode did not persist in {profile}")
        for table in ("account", "account_source"):
            require(db.execute(f"SELECT count(*) FROM {table}").fetchone() == (0,),
                    f"{profile} had a connected account")
        if schema >= 72:
            require(not db.execute("SELECT name FROM sqlite_schema WHERE name='smart_playlist'").fetchall(),
                    "Legacy smart_playlist table survived migration")
        if schema >= 73:
            require(db.execute("""SELECT count(*) FROM local_playlist_track
                                  WHERE embedded_cover_sha256 IS NOT NULL""").fetchone() == (0,),
                    "Migration assigned an unverified embedded cover to a legacy track")
        if schema >= 74:
            verify_profile_preference_defaults(db)
        if schema >= 75:
            key = db.execute("SELECT name FROM pragma_table_info('liked_remote_change') WHERE pk > 0 ORDER BY pk")
            require([row[0] for row in key] == ["provider", "profile_id", "track_id", "state"],
                    "Pending likes must not replace confirmed likes")
            confirmed = db.execute("SELECT type FROM pragma_table_info('liked_remote_change') WHERE name='confirmed_at_ms'")
            require(confirmed.fetchone() == ("INTEGER",), "Missing remote like confirmation time")
        smart = "smart_playlist" if schema == 71 else "smart_playlist_rule"
        queries = {
            "local_playlist": "SELECT id, name FROM local_playlist ORDER BY id",
            "local_playlist_track": """SELECT playlist_id, ordinal, path, title, artist, album, duration, added
                                      FROM local_playlist_track ORDER BY playlist_id, ordinal""",
            "favorite_track": "SELECT kind, provider, profile_id, track_id FROM favorite_track ORDER BY track_id",
            "listening_history": """SELECT id, started, playlist_kind, provider, profile_id, playlist_id,
                                    platform, source_kind, source_provider, track, sound_details
                                    FROM listening_history ORDER BY id""",
            "workspace_route": "SELECT id, payload FROM workspace_route",
            "interface_language": "SELECT singleton, language_tag FROM interface_language",
            "sound_preferences": "SELECT singleton, payload FROM sound_preferences",
            "smart_playlist": f"SELECT id, name, rules_version, rules FROM {smart} ORDER BY id",
            "smart_sequence": f"SELECT seq FROM sqlite_sequence WHERE name='{smart}'",
        }
        return {key: db.execute(query).fetchall() for key, query in queries.items()}


def main():
    if sys.argv[1:2] == ["verify-dist"]:
        parser = argparse.ArgumentParser(prog=f"{Path(__file__).name} verify-dist")
        parser.add_argument("dist", type=Path)
        parser.add_argument("revision")
        parser.add_argument("--installed", type=Path, help="Compare the isolated setup payload with all ZIP files")
        args = parser.parse_args(sys.argv[2:])
        print(json.dumps(verify_dist(args.dist, args.revision, args.installed), indent=2))
        return
    parser = argparse.ArgumentParser(epilog="Use verify-dist DIST REVISION to check files without launching Windows setup.")
    parser.add_argument("setup", type=Path)
    parser.add_argument("setup_sha256")
    parser.add_argument("previous_zip", type=Path)
    parser.add_argument("evidence", type=Path)
    parser.add_argument("--expected-schema", type=int, default=75, help="Expected current SQLite schema (default: 75)")
    parser.add_argument("--headless", action="store_true", help="Check migration via the backup CLI, without testing the desktop")
    parser.add_argument("--legacy-welcome", action="store_true",
                        help="Enter Guest on a packaging-only branch that predates the independent first launch")
    parser.add_argument("--require-no-vc-runtime", action="store_true",
                        help="Check system and PATH runtime before installing and observe app-local DLLs at startup")
    args = parser.parse_args()
    require(sys.platform == "win32", "Run on Windows x64")
    require(not (args.require_no_vc_runtime and args.headless), "Clean Windows runtime acceptance requires a desktop")
    require(args.expected_schema >= 72, "The Beta must support the schema 72 migration")
    evidence = args.evidence.resolve()
    require(not evidence.is_relative_to(Path(os.environ["LOCALAPPDATA"]).resolve()),
            "Use an isolated evidence root outside LOCALAPPDATA")
    evidence.mkdir()
    install = evidence / "install"
    scratch = evidence / "temp"
    scratch.mkdir()
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("MEDIADEKA_")}
    env.update(TEMP=str(scratch), TMP=str(scratch), NO_PROXY="")
    env.update({key: "http://127.0.0.1:1" for key in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY")})
    revision = subprocess.check_output(["git", "-C", ROOT, "rev-parse", "HEAD"], text=True).strip()
    require(not subprocess.check_output(["git", "-C", ROOT, "status", "--porcelain"]),
            "Test the installer from a clean checkout")
    setup = args.setup.resolve(strict=True)
    require(digest(setup) == args.setup_sha256.lower(), "The setup SHA-256 differs")
    previous_zip = args.previous_zip.resolve(strict=True)
    require(digest(previous_zip) == PREVIOUS_SHA256, "Expected the published 0.3.2 Windows paired Preview")
    if args.require_no_vc_runtime:
        check_windows_runtime(evidence / "windows-runtime-before.json", env)

    run([setup, "/ISOLATED=1", "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-",
         f"/DIR={install}", f"/LOG={evidence / 'setup-native.log'}"], evidence / "setup.log", env)
    build = verify_package(install, revision)
    require(not list(install.glob("unins*.exe")), "Isolated installation registered uninstallation support")
    executable = install / "mediadeka.exe"
    run([sys.executable, ROOT / "native/torrent-worker/verify_worker.py", install / "mediadeka-torrent-worker.exe",
         "--startup-timeout", "45"], evidence / "installed-worker.log", env, timeout=160)
    clean = evidence / "clean"
    clean_element = "home-space-header" if args.legacy_welcome else "music-liked-page"
    if not args.headless:
        launch(executable, clean, evidence / "clean-start.log", env, clean_element,
               enter_guest=args.legacy_welcome, app_local=args.require_no_vc_runtime)
    schema = export(executable, clean, evidence / "clean-export.json", env, "0.4.0")
    require(schema == args.expected_schema, f"Expected Beta schema {args.expected_schema}, found {schema}")
    allow_unset_guest = not args.legacy_welcome or args.headless
    empty = profile_state(clean, schema, allow_unset_guest=allow_unset_guest)
    require(empty["smart_sequence"] in ([], [(0,)]), "Unexpected clean smart playlist sequence")
    if args.headless:
        require(not empty["workspace_route"], "A fresh command-line profile already has a workspace route")
    elif not args.legacy_welcome:
        route = empty["workspace_route"]
        require(len(route) == 1 and route[0][0] == 1 and json.loads(route[0][1]) == {"Library": "Tracks"},
                "Independent startup did not persist the Tracks route")
    require(not any(rows for name, rows in empty.items() if name not in {"smart_sequence", "workspace_route"}),
            "A fresh guest profile already has user data")
    if args.headless:
        require(export(executable, clean, evidence / "clean-reopen.json", env, "0.4.0") == schema,
                "Could not reopen the clean profile")
    else:
        launch(executable, clean, evidence / "clean-restart.log", env, clean_element, reuse=True)
    require(profile_state(clean, schema, allow_unset_guest=allow_unset_guest) == empty,
            "The fresh profile changed after restart")

    previous = evidence / "preview"
    with zipfile.ZipFile(previous_zip) as archive:
        archive.extractall(previous)
    previous_build = read_json(previous / "build-info.json")
    old = previous / "mediadeka.exe"
    require(previous_build["git_commit"] == PREVIOUS_REVISION and
            previous_build["executable_sha256"] == digest(old), "Unexpected previous executable provenance")
    upgrade = evidence / "upgrade"
    old_schema = export(old, upgrade, evidence / "preview-empty.json", env, "0.3.2")
    require(old_schema == 71, f"Unexpected previous schema {old_schema}")
    audio = evidence / "owned-tone.flac"
    shutil.copyfile(ROOT / "app2/tests/torrent_acquisition_chain/two.flac", audio)
    audio_hash = digest(audio)
    seed_previous(upgrade, audio)
    before = profile_state(upgrade, old_schema)
    require(all(before.values()) and before["smart_sequence"] == [(77,)],
            "The previous profile fixture lacks data or has the wrong smart playlist sequence")
    require(export(old, upgrade, evidence / "preview-seeded.json", env, "0.3.2") == old_schema,
            "The previous application could not read the populated profile")
    backup = evidence / "before-upgrade"
    shutil.copytree(upgrade, backup)
    require(profile_state(backup, old_schema) == before, "The backup copy differs from the original profile")
    if args.headless:
        require(export(executable, upgrade, evidence / "upgrade-first.json", env, "0.4.0") == schema,
                "The Beta could not migrate the previous profile")
    else:
        launch(executable, upgrade, evidence / "upgrade-start.log", env, "history-title", reuse=True)
    require(profile_state(upgrade, schema) == before, "Migration changed previous profile data")
    if not args.headless:
        launch(executable, upgrade, evidence / "upgrade-restart.log", env, "history-title", reuse=True)
    require(export(executable, upgrade, evidence / "upgrade-export.json", env, "0.4.0") == schema,
            "The Beta could not export the upgraded profile")
    require(profile_state(upgrade, schema) == before, "The upgraded profile changed after restart")
    rejection = evidence / "preview-rejects-newer.json"
    export(old, upgrade, rejection, env, "0.3.2", expected=2)
    reason = rejection.with_suffix(".log").read_text(encoding="utf-8").lower()
    require(str(schema) in reason and ("newer" in reason or "новее" in reason),
            "The previous application failed for a reason other than the newer schema")
    require(profile_state(upgrade, schema) == before, "The previous application changed the newer database")
    rollback = evidence / "rollback"
    shutil.copytree(backup, rollback)
    if args.headless:
        require(export(old, rollback, evidence / "rollback-export.json", env, "0.3.2") == old_schema,
                "The previous application could not open the rollback copy")
    else:
        launch(old, rollback, evidence / "rollback-start.log", env, "history-title", reuse=True)
    require(profile_state(rollback, old_schema) == before, "Rollback lost previous profile data")
    require(profile_state(backup, old_schema) == before, "The backup copy changed during migration or rollback")
    require(digest(audio) == audio_hash, "The original media file changed")
    if args.require_no_vc_runtime:
        check_windows_runtime(evidence / "windows-runtime-after.json", env)

    report = dict(passed=True, mode="headless" if args.headless else "desktop", windows_build=sys.getwindowsversion().build,
                  revision=revision, setup_sha256=digest(setup), build=build,
                  app_local_vc_runtime_verified=args.require_no_vc_runtime,
                  legacy_welcome_used=args.legacy_welcome and not args.headless,
                  previous_archive_sha256=PREVIOUS_SHA256, previous_executable_sha256=digest(old),
                  migration=[old_schema, schema], preserved_sections=list(before), media_sha256=audio_hash,
                  profile_preferences_defaults=PROFILE_PREFERENCES_DEFAULTS if schema >= 74 else None,
                  connected_accounts=0, clean_desktop_launches=0 if args.headless else 2,
                  migrated_desktop_launches=0 if args.headless else 2, rollback_desktop_launches=0 if args.headless else 1,
                  verified_worker="installed worker, owned FLAC on loopback")
    (evidence / "result.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(evidence / "result.json")


if __name__ == "__main__":
    main()
