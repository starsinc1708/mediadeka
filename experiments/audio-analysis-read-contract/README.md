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
