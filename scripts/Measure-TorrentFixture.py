#!/usr/bin/env python3
"""Measure a local, self-generated torrent acceptance fixture on Linux."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import signal
import stat
import subprocess
import sys
import tempfile
import time


def digest(path):
    with open(path, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_stat(path):
    data = path.read_text().rsplit(")", 1)[1].split()
    if data[0] == "Z":
        return None
    return int(data[2]), int(data[11]) + int(data[12]), int(data[17]), int(data[21])


def process_sample(pgid, seen):
    rss = fds = threads = 0
    ticks = {}
    observed = 0
    for entry in Path("/proc").iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            proc = read_stat(entry / "stat")
            if proc is None:
                continue
            group, used, count, pages = proc
            if group != pgid:
                continue
            pid = int(entry.name)
            seen.add(pid)
            observed += 1
            rss += pages * os.sysconf("SC_PAGE_SIZE")
            threads += count
            ticks[pid] = used
            if fds is not None:
                try:
                    fds += len(list((entry / "fd").iterdir()))
                except (FileNotFoundError, ProcessLookupError, PermissionError):
                    fds = None
        except (FileNotFoundError, ProcessLookupError, PermissionError, ValueError, IndexError):
            continue
    return {
        "rss_bytes": rss if observed else None,
        "descriptors": fds if observed else None,
        "threads": threads if observed else None,
        "cpu_ticks_live": sum(ticks.values()) if observed else None,
    }


def storage_sample(root, count_limit):
    scratch = []
    observed = set()
    count = logical = allocated = 0
    for current, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            try:
                data = os.lstat(os.path.join(current, name))
            except FileNotFoundError:
                continue
            count += 1
            if count > count_limit:
                return None, None, None
            relative = Path(current).joinpath(name).relative_to(root)
            if (
                name.endswith((".part", ".parts", ".pcm"))
                or name == "native-transfer"
                or "native-transfer" in relative.parts
            ):
                scratch.append(relative.as_posix())
            if not stat.S_ISREG(data.st_mode):
                continue
            key = (data.st_dev, data.st_ino)
            if key not in observed:
                observed.add(key)
                logical += data.st_size
                allocated += data.st_blocks * 512
    return logical, allocated, sorted(scratch)


def terminate_group(pgid):
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        return
    time.sleep(0.25)
    try:
        os.killpg(pgid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def count_group(pgid):
    seen = set()
    process_sample(pgid, seen)
    return len(seen)


def positive(value):
    int_value = int(value)
    if int_value <= 0:
        raise argparse.ArgumentTypeError("must be greater than zero")
    return int_value


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--label", required=True, help="ordinary fixture scenario name")
    parser.add_argument("--source", required=True, help="source commit represented by the executable")
    parser.add_argument("--executable", type=Path, required=True, action="append",
                        help="include each acceptance or torrent worker executable in provenance")
    parser.add_argument("--timeout", type=positive, default=45)
    parser.add_argument("--sample-ms", type=positive, default=25)
    parser.add_argument("--max-files", type=positive, default=4096,
                        help="cap the work performed by a disk scan")
    parser.add_argument("--max-rss-mib", type=positive,
                        help="optional observed summed peak RSS upper bound")
    parser.add_argument("--max-stage-mib", type=positive,
                        help="optional observed temp allocation upper bound")
    parser.add_argument("--max-cpu-ms", type=positive,
                        help="optional reaped CPU time upper bound")
    parser.add_argument("--serialized-fixture", action="store_true",
                        help="record a fixture scheduled without another explicit fixture run")
    parser.add_argument("--require-test-pass", action="store_true",
                        help="require one passed Rust test, rejecting unmatched exact filters")
    parser.add_argument("--require-descendant", action="store_true",
                        help="fail unless at least one child besides the command was sampled")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    args.command = args.command[1:] if args.command[:1] == ["--"] else args.command
    if not args.command:
        parser.error("supply the checked-in acceptance command after --")
    if len(args.source) != 40 or any(ch not in "1234567890abcdefABCDEF" for ch in args.source):
        parser.error("--source must be a full Git SHA")
    return args


def run(args):
    with tempfile.TemporaryDirectory(prefix="mediadeka-torrent-measure-") as work:
        root = Path(work)
        stage = root / "temp"
        stage.mkdir(mode=0o700)
        profile = root / "profile"
        observer_env = os.environ.copy()
        observer_env.update(
            TMPDIR=str(stage),
            TMP=str(stage),
            TEMP=str(stage),
            MEDIADEKA_PROFILE_DIR=str(profile),
            XDG_CACHE_HOME=str(root / "cache"),
            XDG_CONFIG_HOME=str(root / "config"),
            XDG_DATA_HOME=str(root / "data"),
            XDG_STATE_HOME=str(root / "state"),
        )
        with (root / "trace.txt").open("w+b") as log:
            start = time.monotonic()
            child_before = resource.getrusage(resource.RUSAGE_CHILDREN)
            proc = subprocess.Popen(
                args.command,
                env=observer_env,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            pids = set()
            peak = {}
            over_file_count = False
            timed_out = False
            while proc.poll() is None:
                elapsed = time.monotonic() - start
                if elapsed >= args.timeout:
                    timed_out = True
                    terminate_group(proc.pid)
                    break
                values = process_sample(proc.pid, pids)
                logical, allocated, _ = storage_sample(stage, args.max_files)
                values.update(tmp_logical_bytes=logical, tmp_allocated_bytes=allocated)
                over_file_count |= logical is None
                for name, value in values.items():
                    if value is not None:
                        peak[name] = max(peak.get(name, 0), value)
                time.sleep(args.sample_ms / 1000)
            code = proc.wait(timeout=5)
            remaining_group = count_group(proc.pid)
            if remaining_group:
                terminate_group(proc.pid)
            wall_ms = int((time.monotonic() - start) * 1000)
            child_after = resource.getrusage(resource.RUSAGE_CHILDREN)
            cpu_ms = round(1000 * (child_after.ru_utime + child_after.ru_stime -
                                   child_before.ru_utime - child_before.ru_stime))
            _, _, leftovers = storage_sample(root, args.max_files)
            peak.setdefault("rss_bytes", None)
            peak.setdefault("descriptors", None)
            peak.setdefault("threads", None)
            peak.setdefault("cpu_ticks_live", None)
            peak.setdefault("tmp_logical_bytes", None)
            peak.setdefault("tmp_allocated_bytes", None)
            log.seek(max(0, log.tell() - 8192))
            trace = log.read().decode("utf-8", errors="replace")
            fixture_test_pass = "test result: ok. 1 passed; 0 failed;" in trace
            problems = []
            if code != 0:
                problems.append("fixture failed")
            if args.require_test_pass and not fixture_test_pass:
                problems.append("no single passed Rust fixture recorded")
            if timed_out:
                problems.append("whole-process-group timeout")
            if remaining_group:
                problems.append("descendants remained after fixture exit")
            if over_file_count or leftovers is None:
                problems.append("observer reached filesystem scan limit")
            if leftovers:
                problems.append("partial audio remains in disposable profile or scratch")
            if args.require_descendant and not (pids - {proc.pid}):
                problems.append("worker child not sampled")
            for limit, metric, scale in (
                (args.max_rss_mib, "rss_bytes", 1024**2),
                (args.max_stage_mib, "tmp_allocated_bytes", 1024**2),
                (args.max_cpu_ms, "cpu_ms", 1),
            ):
                if limit is None:
                    continue
                actual = cpu_ms if metric == "cpu_ms" else peak[metric]
                if actual is None or actual > limit * scale:
                    problems.append(f"budget not met: {metric}")
            log_hash = digest(root / "trace.txt")
    return {
        "label": args.label,
        "source": args.source.lower(),
        "command": args.command,
        "executables": [
            {"name": file.name, "sha256": digest(file)} for file in args.executable
        ],
        "linux_release": platform.release(),
        "machine": platform.machine(),
        "sample_interval_ms": args.sample_ms,
        "serialized_fixture": args.serialized_fixture,
        "wall_ms": wall_ms,
        "reaped_cpu_ms": cpu_ms,
        "sampled_process_count": len(pids),
        "remaining_live_processes": remaining_group,
        "sampled_peak": peak,
        "remaining_scratch_files": leftovers,
        "exit_code": code,
        "problems": problems,
        "fixture_log_sha256": log_hash,
        "fixture_log_tail": trace,
    }


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or not Path("/proc/self/stat").is_file():
        raise SystemExit("Linux /proc is required for this optional observer")
    result = run(arguments())
    print(json.dumps(result, indent=2, ensure_ascii=False))
    raise SystemExit(bool(result["problems"]))
