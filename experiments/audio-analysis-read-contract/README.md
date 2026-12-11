# Local audio analysis read contract (TIM-56)

This standalone Rust probe exercises the proposed right-panel projection with
synthetic result receipts. It neither performs analysis nor accesses media,
profiles, SQLite, networks, or a provider API. It is not linked into Mediadeka.

From the repository root, using the existing Rust toolchain:

```sh
rustc --edition 2024 --test -D warnings experiments/audio-analysis-read-contract/probe.rs -o /tmp/audio-analysis-read-contract
/tmp/audio-analysis-read-contract
```

The fixture checks that old profile/view replies and stale file or analyzer
versions cannot expose data. It also checks real observable worker states,
partial result validation, and omission of whole-track LUFS for excerpt-only
analysis. It does not measure DSP quality or acceptance performance.

See the [read contract](../../v2-docs/media/audio-analysis.md#read-модель-tim-89)
and [ADR-016](../../v2-docs/decisions/ADR-016-audio-analysis.md).

## Local decoder check (TIM-74)

The app tests below exercise the same `Mpv::open_pcm_decode` and PCM-frame
validation used for acquired originals. They do not open an audio output
device or contact a service. `libmpv` client API 2.3+ is required for the
second command. On Unix, use the installed `libmpv` or set
`MEDIADEKA_LIBMPV_PATH` to an absolute library path.

```sh
cargo test --manifest-path app2/Cargo.toml --offline --lib decoded_pcm_observation_requires_complete_frames_and_respects_cancellation
cargo test --manifest-path app2/Cargo.toml --offline --lib pcm_validation_reads_fixture_formats_without_altering_inputs_or_leaving_pcm -- --ignored --nocapture
```

The second test generates its own WAV and uses the repository's existing
`two.flac` sine fixture. To exercise MP3 too, generate an original fixture
with a development installation of FFmpeg, then pass the absolute path in
`MEDIADEKA_AUDIO_TEST_MP3` when running the second command:

```sh
fixture_dir="$(mktemp -d)"
ffmpeg -v error -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=4' -codec:a libmp3lame "$fixture_dir/tone.mp3"
MEDIADEKA_AUDIO_TEST_MP3="$fixture_dir/tone.mp3" cargo test --manifest-path app2/Cargo.toml --offline --lib pcm_validation_reads_fixture_formats_without_altering_inputs_or_leaving_pcm -- --ignored --nocapture
```

FFmpeg here makes a test file; the app decodes all three formats through its
existing libmpv. These tests are not a BPM/LUFS benchmark or a native GUI run.
