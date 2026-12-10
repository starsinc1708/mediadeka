# TIM-186 V5: cloud fixture verification

This runbook is for the checked-in authored FLAC, the owned loopback seed,
and the project TLS fixture only. Do not put an existing music profile,
real music, public trackers or unrelated endpoints into these runs. Use an
isolated Linux build host. A Linux pass is not Windows/Linux/macOS release CI,
signed-bundle provenance, or native GUI acceptance.

## Run the observer

1. Build the acceptance binary once with the relevant features from a clean
   checkout of the exact candidate. Keep the Cargo command, target,
   features, Rust version, full commit, binary path and SHA-256. Collect
   acceptance and packaged worker checks with the *same* executable builds.
   Put the production worker beside the test executable only under the
   bundling contract; never redirect an installed application to a third-party
   binary.
2. Run the exact test that queues, obtains and indexes the selected original
   from the project's TLS catalog and owned seed, without parallel test
   processes. Use the required pinned libmpv for the decoder; use an isolated
   null sink if separately running native playback. Do not compare tests that
   execute different paths or run alongside compilation.

From repository root, for the established TLS chain:

```sh
python3 -B scripts/Measure-TorrentFixture.py \
  --source "$(git rev-parse HEAD)" --label https-approved-original \
  --executable "$TEST_BIN" --serialized-fixture --require-test-pass \
  -- "$TEST_BIN" --exact \
  acquisition::acceptance::network_acceptance::network_selection_reuses_separate_approval_picker_download_and_import \
  --ignored --nocapture > metrics.json
```

For the V5 C++ fixture, use the checked-in worker test from
`native/torrent-worker` as the command after `--` and add a separate
`--executable "$WORKER"`, so both binary hashes are retained. The fixture
should assert the selected path, checksum and bytes; the separate app-native
test should show it actually selected and ran the bundled worker. Use
`--require-descendant` for a test expected to spawn the worker; use a
repeatable fixture and an appropriate sample interval. The old Rust
transport passing is not proof of the V5 worker running.

The observer creates a fresh temporary profile, clears its temporary XDG
locations, groups the command in a dedicated Linux process group and kills
it on timeout. It reports elapsed time, reaped CPU, sampled summed RSS
(which can double-count shared pages), file descriptors, threads, and logical
and allocated bytes in its temporary-file directory. The last scan checks
the entire disposable tree for leftover `.part`, `.parts`, `.pcm`, or
worker-owned `native-transfer` directories. The peak disk
counter depends on the fixture respecting TMPDIR. Short-lived processes or
allocations between samples may be missed; tests must still assert clean
shutdown. CPU is only for reaped subprocesses accounted by the OS. An
observer that reports an unknown metric is not a recorded zero. These are
fixture resource measurements, not general performance guarantees, and
useful budgets must be derived separately for each platform and release
profile. Raw JSON includes the command, kernel, machine architecture,
binary/log hashes and the recent fixture log. On failure it returns nonzero.
Do not place tokens or private paths in the fixture command.

## Defensive gate

| Property | Evidence expected |
|---|---|
| Catalog is not a transport grant | Saved exact HTTPS endpoint and the selected current snapshot; search does not stage audio, dial a peer or enqueue by itself. Independent local peer confirmation before download. |
| One peer / download-only | Fixture counts only the approved IP **and port**; discovery, listening, DHT/PEX, tracker and upload remain disabled. Worker build and native chain logs are distinct proofs. |
| Bounds before work | Enforced catalog, metainfo, selected indices, piece and staging budgets before allocating or decoding; scanner failure denies publication rather than continuing. |
| Durable controls | A paused job can reopen without starting; explicit resume continues from a verified checkpoint; cancellation and revoked rights stop work with no new import. Replay leaves already imported data intact. |
| Stage ownership | Fail closed on unsafe directories/files, verify selected bytes before publishing, clean only test-owned files, and no active child or scratch left after normal cancellation. |
| Scope | The tests use a cooperative gate or owned endpoint, not any third-party target. Do not infer this validates a public swarm, offline seed availability, claims about mastering, or native GUI behavior. |

The suite already contains the headless tests
`paused_job_stays_paused_on_reopen_until_cancelled`,
`checkpointed_flac_resumes_in_a_fresh_process_and_cancels_without_import`,
`revoked_saved_catalog_blocks_replay_before_indexing_and_keeps_imported_originals`,
`active_catalog_request_cancels_without_returning_hits_or_registering`, and
`abrupt_exit_releases_runner_and_reclaims_only_owned_pcm`. Keep reports tied
to the exact binary tested. Do not count skipped tests as evidence.

## Recorded fixture runs

Linux x86_64, kernel 6.18.64, isolated profiles, synthetic original files.
The old app chain and a direct helper exercise have different entry points;
their numbers are **not** a performance comparison.

| Entry point | Exact source / SHA-256 | Observations |
|---|---|---|
| Inherited V4 app: enrolled TLS fixture → selected FLAC | `87f5cd9c1d46a6e415b3cf4ccf222667ea567dc3`; test binary `a3f3d30cefb744274c051026e41b69d31af8bd360b6aa9987fa00dbd8f2af8c0` | 866 ms wall, 887 ms reaped CPU, 126,836,736 B sampled RSS, 950,272 B allocated TMP. |
| Inherited V4 app: pause, cancel, restart, revoke and crash recovery | Same test binary | Five additional exact cases passed. Peak sampled RSS among these cases 153,808,896 B; peak sampled allocated TMP 2,134,016 B on cross-process restart/cancel. |
| Direct V5 helper: selected FLAC | `9983314969e7e71c514ae35dad6ec17e166c111a`; helper `5f9d2941ecab6329381c2991e0926ee1a9bee6bc8c0ce68ccb576c322cf78e6f`; sibling libtorrent `86d56f29381bd968cea88aef78910a33c291cc4aec90f6a5d33e524cf57ef2d8` | Three runs: 640–719 ms wall, 131–167 ms reaped CPU, 24,084,480–24,211,456 B sampled RSS, 61,440 B sampled allocated TMP. Each matched exactly 41,991 authored bytes and observed no audio upload or secondary peer. |
| Direct V5 helper: cancel during owned fixture transfer | Same V5 binary and library | Three runs: 725–825 ms whole fixture elapsed (not cancel latency); no completion frame or published payload. Fixture observed only the single expected TCP session at cancellation. |

All observer runs reported no surviving process or residual `.part`/`.pcm`
in their disposable scopes after fixture exit. For the direct helper this does
not prove production scratch cleanup by the Rust process: the fixture itself
owns its temporary directory. The old Rust checkpoint test is **not** proof
that the native worker continues from the same byte offset.
