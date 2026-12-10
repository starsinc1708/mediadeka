# Isolated Magnet Metadata Pilot (TIM-186)

This unpublished Rust crate is not in the application's workspace. The supplied
integration tests only use committed, authored sine-wave FLAC bytes and ephemeral
IPv4 loopback listeners. They use no metadata or audio from third parties.

From the repository root:

```sh
cargo test --locked --offline --manifest-path experiments/torrent-magnet/Cargo.toml
cargo clippy --locked --offline --manifest-path experiments/torrent-magnet/Cargo.toml --all-targets -- -D warnings
```

Dependencies must first be present in the Cargo cache. The test only resolves
metadata. It never writes, uploads, downloads, or plays audio; it does not open
another peer, run discovery, or initialize an rqbit `Session`. It tests two
metadata pieces, denial prior to connect, exact peer endpoint, both digest
mismatches, bounded metadata size, and closure on permission loss or deadline.

See the [Torrent Acquisition specification](../../v2-docs/media/torrent-acquisition.md)
for the proposed production admission and the limits of the proof.
