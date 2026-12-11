# Isolated Magnet Metadata Pilot (TIM-186)

This unpublished Rust crate is not in the application's workspace. The supplied
tests use committed, authored sine-wave FLAC bytes and ephemeral listeners inside
the cloud runner. They use no metadata or audio from third parties.

From the repository root:

```sh
cargo test --locked --offline --manifest-path experiments/torrent-magnet/Cargo.toml
cargo clippy --locked --offline --manifest-path experiments/torrent-magnet/Cargo.toml --all-targets -- -D warnings
```

Dependencies must first be present in the Cargo cache. The test only resolves
metadata. It never writes, uploads, downloads, or plays audio; it does not open
another peer, run discovery, or initialize an rqbit `Session`.

For the non-loopback numeric-address test, build the test executable with
`cargo test --no-run` and the same manifest and cache options. On Linux, pass
the resulting `mediadeka_magnet_metadata_pilot-…` executable to
`python3 experiments/torrent-magnet/run-isolated-peer.py PATH`. The harness
makes a fresh user/network namespace without internet routing; it only binds
documentation addresses to its private loopback device and runs one exact test.
A kernel without unprivileged namespaces does not yield a passing result.
Wrong IP/port, missing authorization, and an unavailable public gate do not
connect to either fixture decoy. The approved connection requests exactly the
two BEP 9 metadata blocks and closes without requesting an audio piece.

The independently pinned one-release public IPv4 authorization function is
offline. It cannot open a socket. The public `resolve` entry remains loopback
only. Public peer operation and bare magnet retrieval are not enabled in the
application or in this pilot API.

See the [Torrent Acquisition specification](../../v2-docs/media/torrent-acquisition.md)
for production prerequisites and the limits of the proof.
