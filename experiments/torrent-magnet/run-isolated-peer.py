import os
from pathlib import Path
import shutil
import sys

TEST = "tests::one_owned_non_loopback_peer_resolves_bounded_metadata_without_download_or_fallback"
SCOPE = "rfc5737-v1"
NAMESPACE_FLAG = "--inside-isolated-peer"


def namespace_id():
    return os.readlink("/proc/self/ns/net")


def bootstrap(command):
    if not sys.platform.startswith("linux") or shutil.which("unshare") is None:
        raise SystemExit("This fixture needs Linux and util-linux unshare.")
    os.execvp("unshare", (
        "unshare", "-Urn", "--", sys.executable, __file__,
        NAMESPACE_FLAG, namespace_id(), *command,
    ))


def run_owned_fixture(original, command):
    import fcntl
    import socket
    import struct

    if namespace_id() == original:
        raise SystemExit("The fixture must never configure the host network.")
    interfaces = Path("/proc/net/dev").read_text().splitlines()[2:]
    if {line.split(":", 1)[0].strip() for line in interfaces} != {"lo"}:
        raise SystemExit("The fixture namespace has an interface other than loopback.")
    routes = Path("/proc/net/route").read_text().splitlines()[1:]
    if any(line.split()[0] != "lo" for line in routes if line.strip()):
        raise SystemExit("The fixture namespace has another IPv4 route.")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as control:
        ipv4 = socket.AF_INET
        name = b"lo"
        flags = fcntl.ioctl(control, 0x8913, struct.pack("16sH22x", name, 0))
        fcntl.ioctl(control, 0x8914, struct.pack("16sH22x", name, struct.unpack_from("H", flags, 16)[0] | 1))
        for index, address in enumerate(("192.0.2.21", "192.0.2.22"), start=1):
            alias = f"lo:mdfixture{index}".encode()
            fcntl.ioctl(control, 0x8916, struct.pack("16sH2x4s16x", alias, ipv4, socket.inet_aton(address)))
    environment = dict(os.environ, MEDIADEKA_OWNED_METADATA_NAMESPACE=SCOPE)
    os.execvpe(command[0], (
        *command, "--ignored", "--exact", TEST, "--test-threads=1",
    ), environment)


def main():
    args = sys.argv[1:]
    if args[:1] == [NAMESPACE_FLAG] and len(args) == 3:
        run_owned_fixture(args[1], args[2:])
    elif len(args) == 1:
        bootstrap([str(Path(args[0]).resolve(strict=True))])
    else:
        raise SystemExit("Usage: run-isolated-peer.py <rust test executable>")


if __name__ == "__main__":
    main()
