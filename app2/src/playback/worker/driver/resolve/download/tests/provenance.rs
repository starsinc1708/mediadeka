use crate::{
    playback::{ListeningCheckpoint, soloist::Preparation, tests::entry},
    playlist::{Media, PlaylistKey},
    storage::ListeningStatsPeriod,
};

use super::{
    super::super::{Decision, cached_selection},
    *,
};

#[test]
fn alternate_original_keeps_playback_and_checks_both_owners_on_cached_replay() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let connection = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    connection
        .execute_batch(
            "INSERT INTO account VALUES
                ('jellyfin', 'audio-owner', 'Audio fixture',
                    '{\"home\":false,\"profile_selection\":false,\"device_code\":false}',
                    hex(randomblob(16))),
                ('soundcloud', 'playlist-owner', 'Metadata fixture',
                    '{\"home\":false,\"profile_selection\":false,\"device_code\":false}',
                    hex(randomblob(16)));
             INSERT INTO account_source VALUES ('jellyfin', 'audio-owner'),
                                               ('soundcloud', 'playlist-owner');",
        )
        .unwrap();
    let audio_owner = store
        .account(ProviderId::Jellyfin, "audio-owner")
        .unwrap()
        .unwrap();
    let playlist_owner = store
        .account(ProviderId::SoundCloud, "playlist-owner")
        .unwrap()
        .unwrap();
    let input = |id: &str| {
        let mut entry = entry(
            0,
            Some(Media::Provider {
                provider: ProviderId::SoundCloud,
                id: id.into(),
            }),
        );
        entry.playlist = PlaylistKey::Source {
            provider: ProviderId::SoundCloud,
            profile: Some("playlist-owner".into()),
            id: "playlist".into(),
        };
        entry
    };
    let track = input("101");
    let mut verified = result(profile.path(), "mp3", 128_000);
    std::fs::write(verified.path.path(), b"fixture audio").unwrap();
    assert!(verified.publish(&store, &track).unwrap());

    let cancelled = AtomicBool::new(false);
    let replay = |entry| {
        let mut decision = Decision::new(&cancelled, &[], false, Preparation::Playback);
        let source = cached_selection(&store, entry, &mut decision).unwrap();
        let Input::Mpv { url, headers } = &source.input else {
            panic!("expected cache file for playback");
        };
        assert!(headers.is_empty());
        assert_eq!(std::fs::read(url).unwrap(), b"fixture audio");
        assert_eq!(source.source, SoundSource::Cached);
        source
    };
    let legacy_source = replay(&track);
    assert!(legacy_source.account.is_none());
    assert!(!legacy_source.statistics_eligible);

    verified.account = Some(audio_owner.clone());
    verified.quality = AudioQuality::new("flac".into(), Some(768_000), 48_000);
    assert!(verified.publish(&store, &track).unwrap());
    let active = replay(&track);
    assert_eq!(active.account.as_ref(), Some(&audio_owner));
    assert_eq!(active.metadata_account.as_ref(), Some(&playlist_owner));
    assert!(active.statistics_eligible);
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
    let checkpoint = |id: &str, source: Resolved| ListeningCheckpoint {
        play_id: id.into(),
        day,
        listened_ms: 800,
        playlist: track.playlist.clone(),
        track: track.track.clone(),
        account: source.account,
        metadata_account: source.metadata_account,
    };
    let report = || {
        store
            .listening_stats(ListeningStatsPeriod::Four, day)
            .unwrap()
    };
    let assert_hidden = || {
        let report = report();
        assert!(report.coverage_start.is_none());
        assert!(report.tracks.is_empty());
        assert!(report.artists.is_empty());
        assert!(report.weeks.iter().all(|week| week.listened_ms == 0));
    };
    let started = checkpoint("active-replay", active);
    store
        .write_listening_stats(std::slice::from_ref(&started))
        .unwrap();
    assert_eq!(report().tracks[0].title, track.track.title);

    assert!(store.forget_music_account(&playlist_owner).unwrap());
    let without_playlist_owner = replay(&track);
    assert!(without_playlist_owner.metadata_account.is_none());
    store
        .write_listening_stats(&[checkpoint(
            "revoked-playlist-replay",
            without_playlist_owner,
        )])
        .unwrap();
    assert_hidden();
    connection
        .execute(
            "UPDATE account SET credential_ref = hex(randomblob(16))
             WHERE provider = 'soundcloud'",
            [],
        )
        .unwrap();
    assert_eq!(report().tracks[0].plays, 1);

    assert!(store.forget_music_account(&audio_owner).unwrap());
    assert_hidden();
    let revoked = replay(&track);
    assert!(revoked.account.is_none());
    assert!(!revoked.statistics_eligible);
    assert!(!verified.publish(&store, &input("103")).unwrap());

    assert!(
        store
            .disconnect_account(ProviderId::Jellyfin, "audio-owner", || Some(()))
            .unwrap()
            .is_some()
    );
    assert!(!replay(&track).statistics_eligible);
    store.write_listening_stats(&[started]).unwrap();
    assert_hidden();
    assert!(!verified.publish(&store, &input("104")).unwrap());
}
