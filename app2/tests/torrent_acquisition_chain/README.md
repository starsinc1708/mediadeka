# Local acquisition fixture

Both FLACs are original generated sine waves, not third-party music. The fixture author permits their download and redistribution for this demonstration, including all cross-file BitTorrent pieces. The two tracks deliberately meet inside a 16 KiB piece. Do not reuse the example grant for other recordings.

1. Run `python3 app2/tests/torrent_acquisition_chain/fixture.py <empty-fixture-directory> --delay 0.4`. The process binds only to 127.0.0.1 and prints the actual catalog path and trusted SHA-256. The catalog changes when an ephemeral port changes. A fixed `--port` allows restarting the same seed. No tracker or Internet connection is used.
2. Start Mediadeka with an empty disposable `MEDIADEKA_PROFILE_DIR`. Open **Settings → Library → Offline storage → Audio from authorized torrents**. Choose the printed catalog. Type the independently supplied digest from the generator terminal. Select just the second track, approve connecting to the loopback peer and start. No upload is performed.
3. After the row says **In library**, stop the seed and use **Play from disk**. The second track should be playable offline; the first should not be imported. Confirm the title in the local library and that selecting the same item again does not duplicate it. Hearing audio in a real window is a separate manual acceptance step.
4. Repeat with a fresh disposable profile and `--delay 2` to exercise pause/restart, explicit resume and cancel. Check the original profile's existing files stay untouched. Keep the seed alive while the application restarts.
5. The Rust `acquisition::acceptance` tests use a private loopback peer on an ephemeral port and isolated temp profiles. The negative chain covers consent, wrong digest, invalid selection, corrupt transfer and cancel. The positive chain requires bundled libmpv beside the test executable: `cargo test --locked --lib acquisition::acceptance::authorized_torrent_imports -- --ignored` from `app2`. It validates offline queue resolution, decoded audio and import deduplication; it does not assert that physical speakers emitted sound. A separate native-output test, `acquisition::acceptance::authorized_torrent_native_playback_advances_with_seed_offline`, feeds the actual Playback queue and requires the transport clock to advance while the seed is offline. Run this explicitly with `MEDIADEKA_ACCEPT_NATIVE_AUDIO=1` and `-- --ignored` on a machine with an isolated, configured audio output. The test sets the application volume to zero and requires the reported source to be the local file.

Reproduce the two sources with FFmpeg using the same installed version:

```sh
ffmpeg -v error -f lavfi -i "sine=frequency=220:sample_rate=44100:duration=0.39" -c:a flac -fflags +bitexact -flags:a +bitexact -metadata title="Fixture one" -metadata album="Mediadeka loopback" -metadata artist="Generated tones" one.flac
ffmpeg -v error -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=2.8" -c:a flac -fflags +bitexact -flags:a +bitexact -metadata title="Fixture two" -metadata album="Mediadeka loopback" -metadata artist="Generated tones" two.flac
```

The acceptance test uses the committed FLACs and matching metainfo; the generator computes a fresh grant from those actual bytes. It never accepts a source path or peer address from a remote client.

The synthetic discography in `acceptance/discography.rs` adds a studio release
with two disc directories and two versions of the same track, plus a separate
live release. It uses only these generated FLACs (the encore changes a title
tag without re-encoding). The headless picker test never connects to either
seed. With libmpv, the explicit legacy-transport test imports one selected
file first, then the remaining tracks in the studio release. It asserts no
duplicate job or library row and exact local bytes after closing the seed.
These checks do not imply disc grouping in the GUI or bulk downloading all
releases in a discography.
