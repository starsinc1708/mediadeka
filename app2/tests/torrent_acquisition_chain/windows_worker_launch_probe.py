import argparse
import ctypes
from ctypes import wintypes
import hashlib
import importlib.util
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import threading
from contextlib import ExitStack


def load_fixture():
    path = Path(__file__).resolve().parents[3] / "native/torrent-worker/verify_worker.py"
    spec = importlib.util.spec_from_file_location("owned_flac", path)
    fixture = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fixture)
    return fixture


def hold_pins(stack, directory, binary):
    dll = ctypes.WinDLL("kernel32", use_last_error=True)
    file = dll.CreateFileW
    file.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                     wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    file.restype = wintypes.HANDLE
    close = dll.CloseHandle
    close.argtypes = [wintypes.HANDLE]
    close.restype = wintypes.BOOL
    for name in [directory, *directory.parents, binary]:
        is_directory = name != binary
        access = 0x20081 if is_directory else 0x80000000
        flags = 0x02200000 if is_directory else 0x00200000
        share = 3 if is_directory else 1
        handle = file(str(name), access, share, None, 3, flags, None)
        if handle == ctypes.c_void_p(-1).value:
            raise ctypes.WinError(ctypes.get_last_error())
        stack.callback(close, handle)


def attempt(fixture, name, binary, stage, *, env=None, cwd=None, extended=False, pins=False):
    with ExitStack() as stack:
        if pins:
            hold_pins(stack, stage, binary)
        target = stack.enter_context(fixture.listener("127.0.0.1"))
        connected = threading.Event()
        requested = threading.Event()
        peer_error = []

        class Observed:
            def accept(self):
                pair = target.accept()
                connected.set()
                return pair

        def serve():
            try:
                fixture.seed(Observed(), requested, False)
            except (OSError, EOFError, AssertionError) as error:
                peer_error.append(type(error).__name__)

        seed = threading.Thread(target=serve, daemon=True)
        seed.start()
        request = fixture.request(target.getsockname()[1], stage)
        if extended:
            path_length = struct.unpack_from("!H", request, 114)[0]
            raw = (chr(92) * 2 + "?" + chr(92) + str(stage)).encode("utf-8")
            request = request[:114] + struct.pack("!H", len(raw)) + raw + request[116 + path_length:]
        code, phase, complete = None, "launch", False
        try:
            completed = subprocess.run([str(binary)], input=request, capture_output=True,
                                       timeout=15, cwd=cwd, env=env)
            code = completed.returncode
            phase = next((p for p in ("startup", "request", "transfer", "verification")
                          if f"({p})".encode() in completed.stderr), "unreported")
            payload = stage / "payload.part"
            complete = (code == 0 and completed.stdout.splitlines() == [b"P 41991", b"D"]
                        and payload.is_file() and payload.read_bytes() == fixture.TRACKS[1].read_bytes())
        except OSError as error:
            code = f"winerror={error.winerror}"
        except subprocess.TimeoutExpired:
            phase = "timeout"
        finally:
            target.close()
            seed.join(9)
        print(f"{name}: result={code} phase={phase} tcp={connected.is_set()} "
              f"piece={requested.is_set()} verified={complete} peer_error={peer_error}", flush=True)
        return complete


def main():
    parser = argparse.ArgumentParser(description="Owned FLAC Windows worker launch A/B")
    parser.add_argument("binary", type=lambda p: Path(p).resolve(strict=True))
    parser.add_argument("expected_sha256")
    args = parser.parse_args()
    if os.name != "nt" or args.binary.name != "mediadeka-torrent-worker.exe":
        raise RuntimeError("Run only against the reviewed Windows worker.")
    if hashlib.sha256(args.binary.read_bytes()).hexdigest() != args.expected_sha256.lower():
        raise RuntimeError("Packaged worker digest differs from the supplied build manifest.")
    fixture = load_fixture()
    root = os.environ["SystemRoot"]
    with tempfile.TemporaryDirectory(prefix="mediadeka-owned-launch-") as directory:
        stage = Path(directory).resolve(strict=True) / ("native-checkpoint-v1-1-" + "0" * 40 + "-1-" + "0" * 64)
        cases = [
            ("baseline", None, None, False, False),
            ("cwd", None, str(stage), False, False),
            ("extended-frame", None, str(stage), True, False),
            ("extended-cwd", None, chr(92) * 2 + "?" + chr(92) + str(stage), True, False),
            ("pins", None, chr(92) * 2 + "?" + chr(92) + str(stage), True, True),
            ("empty-env", {}, chr(92) * 2 + "?" + chr(92) + str(stage), True, True),
            ("systemroot-only", {"SystemRoot": root}, chr(92) * 2 + "?" + chr(92) + str(stage), True, True),
        ]
        for name, env, cwd, extended, pins in cases:
            stage.mkdir()
            try:
                success = attempt(fixture, name, args.binary, stage, env=env, cwd=cwd,
                                  extended=extended, pins=pins)
                if name == "baseline" and not success:
                    raise RuntimeError("Baseline failed; A/B comparisons would be inconclusive.")
            finally:
                for leaf in stage.iterdir():
                    if leaf.is_symlink() or not leaf.is_file():
                        raise RuntimeError("Unexpected output in isolated probe directory.")
                    leaf.unlink()
                stage.rmdir()


if __name__ == "__main__":
    main()
