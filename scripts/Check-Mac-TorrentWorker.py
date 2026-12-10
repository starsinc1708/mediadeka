from pathlib import Path
import select
import socket
import subprocess
import sys


def owner_loss(worker, sandbox):
    owner, inherited = socket.socketpair()
    with owner, inherited:
        child = subprocess.Popen(
            [worker, "--owner-fd", str(inherited.fileno())],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            pass_fds=(inherited.fileno(),), cwd=sandbox, env={},
        )
        with child:
            inherited.close()
            try:
                assert select.select([child.stdout], [], [], 3)[0], "worker did not bind liveness"
                assert child.stdout.readline(4) == b"W\n", "worker rejected the initial owner binding"
                owner.close()
                assert child.wait(timeout=3) == 23, "helper did not stop after parent liveness vanished"
                assert not child.stdout.read(1024), "helper announced a result after parent loss"
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()


def main():
    if len(sys.argv) != 2 or sys.platform != "darwin":
        raise SystemExit("Run this candidate smoke check on macOS with the exact signed helper.")
    from tempfile import TemporaryDirectory
    worker = Path(sys.argv[1]).resolve(strict=True)
    with TemporaryDirectory() as sandbox:
        owner_loss(worker, sandbox)
        assert not list(Path(sandbox).iterdir())
        failed = subprocess.run([worker], input=b"", capture_output=True, timeout=3, cwd=sandbox, env={})
        assert failed.returncode == 2 and not failed.stdout, "helper accepted a request without owner binding"


if __name__ == "__main__":
    main()
