import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

BASE = "8eab9b9bc8f6238f4003e11c7acb0a5746f5b113"
HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
NAMESPACE = "storage::native_library_acceptance::"
REGISTRATION = '\n#[cfg(test)]\n#[path = "../tests/native_library/fixture.rs"]\nmod native_library_acceptance;\n'


def command(args, cwd=REPO, env=None):
    return subprocess.check_output(args, cwd=cwd, env=env, text=True, errors="replace").strip()


def digest(path):
    value = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def build(tree, label, target, report, features=None):
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(target)
    args = ["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json"]
    if features:
        args += ["--features", features]
    proc = subprocess.Popen(args, cwd=tree / "app2", env=env, stdout=subprocess.PIPE,
                            text=True, errors="replace")
    matches = []
    for line in proc.stdout:
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("reason") == "compiler-message":
            print(event["message"].get("rendered", ""), file=sys.stderr, end="")
        if event.get("executable") and "lib" in event["target"]["kind"] and event["profile"]["test"]:
            matches.append(Path(event["executable"]))
    code = proc.wait()
    if code or len(matches) != 1:
        raise RuntimeError(f"{label} build failed: exit {code}, {len(matches)} matching binaries")
    binary = matches[0]
    report["artifacts"][label] = {
        "commit": command(["git", "rev-parse", "HEAD"], tree),
        "status": command(["git", "status", "--porcelain"], tree),
        "target": str(target), "binary_sha256": digest(binary), "binary": str(binary),
        "features": features or "default", "instrumentation_sha256": digest(HERE / "fixture.rs")
    }
    return binary


def run_case(binary, name, stage, profile, label, report, ignored=False, trace=False, extra=None):
    env = os.environ.copy()
    env.update(MEDIADEKA_NATIVE_QA_STAGE=str(stage), MEDIADEKA_PROFILE_DIR=str(profile))
    env.update(extra or {})
    args = [str(binary), name, "--exact", "--nocapture", "--test-threads=1"]
    if ignored:
        args.append("--ignored")
    trace_path = stage / "opens.log"
    if trace:
        args = ["strace", "-f", "-qq", "-e", "trace=open,openat,openat2", "-o", str(trace_path), *args]
    proc = subprocess.run(args, cwd=REPO / "app2", env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, errors="replace")
    print(proc.stdout, flush=True)
    metrics = [json.loads(line.split("NATIVE_QA ", 1)[1]) for line in proc.stdout.splitlines()
               if "NATIVE_QA " in line]
    passed = proc.returncode == 0 and "1 passed; 0 failed;" in proc.stdout
    row = {"variant": label, "test": name, "pass": passed, "metrics": metrics}
    if trace and trace_path.exists():
        counts = {}
        active = None
        for line in trace_path.open(errors="replace"):
            marker = re.search(r'/mark-([a-z0-9_]+)"', line)
            if marker:
                active = marker.group(1)
                if active == "end":
                    active = None
                else:
                    counts.setdefault(active, 0)
            elif active and "/media-scale/" in line and '.wav"' in line and "O_RDONLY" in line and re.search(r'= [0-9]+$', line.rstrip()):
                counts[active] += 1
        row["wav_read_opens"] = counts
    report["checks"].append(row)
    if not passed:
        row["diagnostic"] = proc.stdout[-2000:]


def snapshot(source, dest):
    dest.mkdir()
    with sqlite3.connect(source / "mediadeka.sqlite3") as original:
        original.execute("VACUUM INTO ?", (str(dest / "mediadeka.sqlite3"),))


def exercise(base, candidate, scratch, report, options):
    stage = scratch / "migration"
    stage.mkdir()
    if base is not None:
        seed = stage / "pre-wave"
        run_case(base, NAMESPACE + "seed_legacy", stage, seed, "base", report, True)
        if not report["checks"][-1]["pass"]:
            raise RuntimeError("baseline did not create intact migration fixture")
        migrated, rollback = stage / "upgrade", stage / "restore"
        snapshot(seed, migrated)
        snapshot(seed, rollback)
        run_case(candidate, NAMESPACE + "fixture::verify_legacy", stage, migrated, "candidate", report, True)
        run_case(base, NAMESPACE + "verify_legacy", stage, rollback, "rollback-baseline", report, True)
    run_case(candidate, NAMESPACE + "migration::historical_v75_collection_survives_upgrade_and_rollback_copy",
             stage, stage / "fixture-migration", "candidate", report)
    run_case(candidate, NAMESPACE + "rename_replacement_disconnect_and_reopen_preserve_personal_state",
             stage, stage / "independent", "candidate", report)
    run_case(candidate, NAMESPACE + "catalog_scale::catalog_search_after_restart", stage,
             stage / "catalog", "candidate", report, True)
    if options.second_volume:
        run_case(candidate, NAMESPACE + "unique_move_across_physical_filesystems", stage, stage / "cross-device",
                 "candidate", report, True, extra={"MEDIADEKA_NATIVE_QA_SECOND_VOLUME": str(options.second_volume.resolve())})
    test_names = {line.removesuffix(": test") for line in command([str(candidate), "--list"]).splitlines() if line.endswith(": test")}
    ignored = {line.removesuffix(": test") for line in command([str(candidate), "--list", "--ignored"]).splitlines() if line.endswith(": test")}
    report["ignored_component_tests"] = []
    for namespace in (
        "storage::native_metadata::", "storage::native_catalog::", "storage::native_watch::",
        "music::library::native_matching::", "music::links::musicbrainz::catalog::native::tests::",
        "music::independent::native::tests::temporary_service_failure_keeps_complete_result_and_continuation_across_restart",
        "storage::playlists::folders::tests::managed_file_identity_separates_a_move_from_a_replacement_after_restart",
        "storage::playlists::imports::cache::tests::extended_tag_cache_is_stamp_bound_bounded_and_rebuilt_from_old_rows",
        "ui::native_library::tests::narrow_guest_can_follow_exact_edition_by_keyboard_without_audio_or_network",
        "ui::music::search::dispatch::tests::guest_local_track_is_ready_while_all_network_workers_are_busy",
    ):
        found = sorted(name for name in test_names if name.startswith(namespace))
        if not found:
            report["checks"].append({"variant": "candidate", "test": namespace, "pass": False, "diagnostic": "no registered tests"})
        for name in found:
            if name in ignored:
                report["ignored_component_tests"].append(name)
                continue
            run_case(candidate, name, stage, stage / "components", "candidate", report)
    for suffix in ("replacing_mount_or_escaping_managed_root_cannot_adopt_a_favorite", "partial_directory_walk_preserves_index_until_a_complete_scan"):
        for name in sorted(name for name in test_names if suffix in name and name not in ignored):
            run_case(candidate, name, stage, stage / "components", "candidate", report)
    for variant, binary, prefix in [("base", base, ""), ("candidate", candidate, "fixture::")]:
        if binary is None:
            continue
        for test in ("scale_search", "scale_inventory"):
            dest = scratch / f"{variant}-{test}"
            dest.mkdir()
            run_case(binary, NAMESPACE + prefix + test, dest, dest / "profile", variant, report, True)
        if options.trace_opens:
            dest = scratch / f"{variant}-file-opens"
            dest.mkdir()
            run_case(binary, NAMESPACE + prefix + "scale_inventory", dest, dest / "profile",
                     variant + "-strace", report, True, True)
    if options.audio_driver:
        stage = scratch / "audio"
        stage.mkdir()
        run_case(candidate, "playback::tests::unix::native_audio_transport_and_http_stream",
                 stage, stage / "profile", "candidate-native", report, True,
                 extra={"MEDIADEKA_AUDIO_EXPECTED_OUTPUT": options.audio_driver})


def main():
    parser = argparse.ArgumentParser(description="Offline native library acceptance, exact pre-wave -> current tree")
    parser.add_argument("--candidate-only", action="store_true", help="measure current tree only, no migration/rollback claim")
    parser.add_argument("--candidate-target", type=Path, help="existing Cargo target owned exclusively by this checkout")
    parser.add_argument("--features", help="candidate Cargo features, e.g. capture,embedded-dxbc")
    parser.add_argument("--target-root", type=Path, help="directory for separate baseline and candidate Cargo targets")
    parser.add_argument("--report", type=Path, required=True, help="write JSON here, outside the working tree")
    parser.add_argument("--trace-opens", action="store_true", help="separate Linux strace pass; counts fixture WAV read opens")
    parser.add_argument("--second-volume", type=Path, help="Unix: writable scratch directory on a second real filesystem")
    parser.add_argument("--audio-driver", help="optional Linux/macOS libmpv native output; isolated audio sink required")
    options = parser.parse_args()
    output = options.report.expanduser().resolve()
    if output.exists() or output.is_relative_to(REPO):
        parser.error("use a new report filename outside the checkout")
    if options.second_volume and (os.name != "posix" or not options.second_volume.is_dir()):
        parser.error("--second-volume needs a Unix scratch directory")
    if options.trace_opens and (platform.system() != "Linux" or not shutil.which("strace")):
        parser.error("--trace-opens needs strace on Linux")
    output.parent.mkdir(parents=True, exist_ok=True)
    report = {"base": BASE, "candidate": command(["git", "rev-parse", "HEAD"]),
              "platform": platform.platform(), "architecture": platform.machine(),
              "cpu": platform.processor(), "cores_visible": os.cpu_count(),
              "rust": command(["rustc", "-Vv"]), "cargo": command(["cargo", "-V"]),
              "artifacts": {}, "checks": [], "audio_driver": options.audio_driver,
              "candidate_only": options.candidate_only}
    try:
        if command(["git", "status", "--porcelain"]):
            raise RuntimeError("candidate tree must be clean")
        if not options.candidate_only:
            command(["git", "cat-file", "-e", f"{BASE}^{{commit}}"])
        with tempfile.TemporaryDirectory(prefix="mediadeka-native-qa-") as directory:
            scratch = Path(directory).resolve()
            base_root = scratch / "base"
            target = (options.target_root or scratch / "targets").resolve()
            if target.is_relative_to(REPO):
                raise ValueError("use an isolated target-root outside the checkout")
            candidate_target = (options.candidate_target or target / "candidate").resolve()
            if candidate_target == target / "base":
                raise ValueError("base and candidate must not share build artifacts")
            base = None
            if not options.candidate_only:
                command(["git", "worktree", "add", "--detach", str(base_root), BASE])
                try:
                    fixtures = base_root / "app2/tests/native_library"
                    fixtures.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(HERE / "fixture.rs", fixtures / "fixture.rs")
                    with (base_root / "app2/src/storage.rs").open("a", encoding="utf-8") as file:
                        file.write(REGISTRATION)
                    base = build(base_root, "base", target / "base", report, options.features)
                finally:
                    command(["git", "worktree", "remove", "--force", str(base_root)])
            candidate = build(REPO, "candidate", candidate_target, report, options.features)
            exercise(base, candidate, scratch, report, options)
    except (OSError, ValueError, RuntimeError, sqlite3.Error, subprocess.SubprocessError) as error:
        report["blocked"] = str(error)
    report["passed"] = sum(row["pass"] for row in report["checks"])
    report["executed"] = len(report["checks"])
    output.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f'{report["passed"]}/{report["executed"]}: {output}', flush=True)
    return int("blocked" in report or not report["executed"] or report["passed"] != report["executed"])


if __name__ == "__main__":
    sys.exit(main())
