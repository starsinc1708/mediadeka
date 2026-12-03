use crate::{
    playback::SoundSource,
    playlist::{ArtistCredit, PlaylistKey},
};

use super::*;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn checkpoint(play_id: &str, day: NaiveDate, title: &str, listened_ms: u64) -> ListeningCheckpoint {
    ListeningCheckpoint {
        play_id: play_id.to_owned(),
        day,
        listened_ms,
        playlist: PlaylistKey::Local(1),
        track: PlaylistTrack {
            id: title.to_owned(),
            title: title.to_owned(),
            artist: "Example".to_owned(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: None,
            album_ref: None,
            artwork: None,
            added: None,
            duration: Some(200),
            media: Some(Media::File(format!("{title}.flac").into())),
        },
        account: None,
        metadata_account: None,
    }
}

#[test]
fn listening_stats_deduplicate_checkpoints_and_plays_across_weeks() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let sunday = date(2026, 11, 29);
    let monday = date(2026, 11, 30);
    let today = date(2026, 12, 3);
    let mut cross_week = checkpoint("once", sunday, "Across midnight", 900);
    store
        .record_history(
            &cross_week.playlist,
            &cross_week.track,
            SoundSource::LocalFile,
        )
        .unwrap();
    let empty = store
        .listening_stats(ListeningStatsPeriod::Four, today)
        .unwrap();
    assert!(empty.coverage_start.is_none());
    assert!(empty.tracks.is_empty());
    assert_eq!(empty.weeks.len(), 4);
    assert!(empty.weeks.iter().all(|week| week.listened_ms == 0));
    let mut newer = cross_week.clone();
    newer.listened_ms = 1_000;
    store
        .write_listening_stats(&[newer, cross_week.clone()])
        .unwrap();
    cross_week.day = monday;
    cross_week.listened_ms = 100;
    let before_range = checkpoint("old", date(2026, 11, 1), "Old", 50);
    let after_range = checkpoint("future", date(2026, 12, 4), "Future", 80);
    let zero = checkpoint("zero", today, "Zero", 0);
    store
        .write_listening_stats(&[cross_week, before_range, after_range, zero])
        .unwrap();
    let reopened = Store::open(profile.path()).unwrap();
    let report = reopened
        .listening_stats(ListeningStatsPeriod::Four, today)
        .unwrap();
    assert_eq!(report.coverage_start, Some(date(2026, 11, 1)));
    assert_eq!(report.today, today);
    assert_eq!(
        report
            .weeks
            .iter()
            .map(|week| (week.start, week.listened_ms))
            .collect::<Vec<_>>(),
        [
            (date(2026, 11, 9), 0),
            (date(2026, 11, 16), 0),
            (date(2026, 11, 23), 1_000),
            (monday, 100),
        ]
    );
    assert_eq!(report.tracks.len(), 1);
    assert_eq!(report.tracks[0].plays, 1);
    assert_eq!(report.tracks[0].listened_ms, 1_100);
    assert_eq!(report.artists.len(), 1);
    assert_eq!(report.artists[0].plays, 1);
    assert_eq!(report.artists[0].listened_ms, 1_100);
    let longer = reopened
        .listening_stats(ListeningStatsPeriod::Twelve, today)
        .unwrap();
    assert_eq!(longer.weeks.len(), 12);
    assert_eq!(longer.tracks.len(), 2);
    let annual = reopened
        .listening_stats(ListeningStatsPeriod::FiftyTwo, today)
        .unwrap();
    assert_eq!(annual.weeks.len(), 52);
    assert_eq!(annual.tracks, longer.tracks);
    assert_eq!(reopened.listening_history().unwrap().len(), 1);
}

#[test]
fn listening_stats_rank_distinct_plays_and_deduplicate_artist_credits() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let day = date(2026, 12, 3);
    let spotify = ProviderId::Spotify;
    let mut first = checkpoint("one", day, "Frequent song", 10);
    first.track.media = Some(Media::Provider {
        provider: spotify,
        id: "4cOdK2wGLETKBW3PvgPWqT".into(),
    });
    first.track.artist_credits = vec![
        ArtistCredit::from_catalog(
            "Main Artist".into(),
            spotify,
            Some("6eUKZXaKkcviH0Ku9w2n3V".into()),
        ),
        ArtistCredit::from_catalog("MAIN ARTIST".into(), spotify, None),
        ArtistCredit::from_catalog("Guest Artist".into(), spotify, None),
        ArtistCredit::from_catalog("guest   artist".into(), spotify, None),
    ];
    let mut second = first.clone();
    second.play_id = "two".into();
    let mut long = checkpoint("three", day, "Long song", 1_000);
    long.track.artists = vec!["Main Artist".into(), "main artist".into(), " ".into()];
    let short = checkpoint("four", day, "Short song", 200);
    let spotify_copy = {
        let mut copy = first.clone();
        copy.play_id = "five".into();
        copy.track.title = "Same title on another source".into();
        copy.track.media = Some(Media::Provider {
            provider: ProviderId::YouTubeMusic,
            id: "dQw4w9WgXcQ".into(),
        });
        copy
    };
    store
        .write_listening_stats(&[first, second, long, short, spotify_copy])
        .unwrap();
    let report = store
        .listening_stats(ListeningStatsPeriod::Four, day)
        .unwrap();
    assert_eq!(
        report
            .tracks
            .iter()
            .map(|track| (track.title.as_str(), track.plays))
            .collect::<Vec<_>>(),
        [
            ("Frequent song", 2),
            ("Long song", 1),
            ("Short song", 1),
            ("Same title on another source", 1),
        ]
    );
    assert_eq!(report.artists.len(), 6);
    assert_eq!(
        report
            .artists
            .iter()
            .filter(|artist| artist.plays == 2)
            .count(),
        2
    );
    assert!(
        report
            .artists
            .iter()
            .filter(|artist| artist.plays == 2)
            .all(|artist| artist.listened_ms == 20)
    );
}

#[test]
fn listening_stats_scope_disconnect_and_reject_revoked_or_replaced_bindings() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let mut connection = store.connect().unwrap();
    connection
        .execute_batch(
            "INSERT INTO account VALUES ('jellyfin', 'one', 'Fixture',
             '{\"home\":false,\"profile_selection\":false,\"device_code\":false}', 'binding-one');
         INSERT INTO account_source VALUES ('jellyfin', 'one');",
        )
        .unwrap();
    let today = date(2026, 12, 3);
    let provider = ProviderId::Jellyfin;
    let mut remote = checkpoint("remote", today, "Remote", 100);
    remote.track.media = Some(Media::Provider {
        provider,
        id: "abc".into(),
    });
    remote.account = store.account(provider, "one").unwrap();
    let local = checkpoint("local", today, "Local", 100);
    store
        .write_listening_stats(&[remote.clone(), local])
        .unwrap();
    assert_eq!(
        store
            .listening_stats(ListeningStatsPeriod::Four, today)
            .unwrap()
            .tracks
            .len(),
        2
    );
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    delete_account_listening_stats(&transaction, &provider, "one").unwrap();
    transaction
        .execute("DELETE FROM account_source WHERE provider = 'jellyfin'", [])
        .unwrap();
    transaction.commit().unwrap();
    remote.listened_ms = 500;
    store.write_listening_stats(&[remote.clone()]).unwrap();
    connection
        .execute_batch(
            "UPDATE account SET credential_ref = 'binding-two' WHERE provider = 'jellyfin';
         INSERT INTO account_source VALUES ('jellyfin', 'one');",
        )
        .unwrap();
    store.write_listening_stats(&[remote.clone()]).unwrap();
    remote.account = store.account(provider, "one").unwrap();
    connection
        .execute(
            "INSERT INTO music_revoked VALUES ('jellyfin', 'one', 'binding-two')",
            [],
        )
        .unwrap();
    store.write_listening_stats(&[remote]).unwrap();
    let report = store
        .listening_stats(ListeningStatsPeriod::Four, today)
        .unwrap();
    assert_eq!(report.tracks.len(), 1);
    assert_eq!(report.tracks[0].title, "Local");
    assert_eq!(report.weeks[3].listened_ms, 100);
    assert_eq!(report.artists[0].listened_ms, 100);
}

#[test]
fn listening_stats_only_report_current_unrevoked_account_plays() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let connection = store.connect().unwrap();
    for (profile, binding) in [("one", "binding-one"), ("two", "binding-two")] {
        connection
            .execute(
                "INSERT INTO account VALUES ('jellyfin', ?1, 'Fixture', ?2, ?3)",
                params![
                    profile,
                    r#"{"home":false,"profile_selection":false,"device_code":false}"#,
                    binding
                ],
            )
            .unwrap();
    }
    let activate = |profile| {
        connection
            .execute(
                "INSERT INTO account_source VALUES ('jellyfin', ?1)
                 ON CONFLICT (provider) DO UPDATE SET profile_id = excluded.profile_id",
                [profile],
            )
            .unwrap();
    };
    let account_play = |profile, day, title| {
        let provider = ProviderId::Jellyfin;
        let mut play = checkpoint(profile, day, title, 700);
        play.track.artist = title.to_owned();
        play.track.media = Some(Media::Provider {
            provider,
            id: "shared-id".into(),
        });
        play.account = store.account(provider, profile).unwrap();
        assert!(play.account.is_some());
        play
    };
    let monday = date(2026, 11, 30);
    let today = date(2026, 12, 3);
    let guest = {
        let mut play = checkpoint("guest", today, "Guest", 200);
        play.track.artist = "Guest".into();
        play.track.media = Some(Media::Provider {
            provider: ProviderId::YouTubeMusic,
            id: "dQw4w9WgXcQ".into(),
        });
        play
    };
    let mut local = checkpoint("local", today, "Local", 100);
    local.track.artist = "Local".into();
    let assert_report = |names: &[&str], coverage_start, measured| {
        let report = store
            .listening_stats(ListeningStatsPeriod::Four, today)
            .unwrap();
        assert_eq!(report.coverage_start, Some(coverage_start));
        assert_eq!(
            report
                .tracks
                .iter()
                .map(|track| track.title.as_str())
                .collect::<Vec<_>>(),
            names
        );
        assert_eq!(
            report
                .artists
                .iter()
                .map(|artist| artist.name.as_str())
                .collect::<Vec<_>>(),
            names
        );
        assert_eq!(report.weeks[3].listened_ms, measured);
    };
    activate("one");
    let one = account_play("one", monday, "Account one");
    store
        .write_listening_stats(&[local, guest, one.clone()])
        .unwrap();
    assert_report(&["Account one", "Guest", "Local"], monday, 1_000);

    assert!(
        store
            .forget_music_account(one.account.as_ref().unwrap())
            .unwrap()
    );
    assert_report(&["Guest", "Local"], today, 300);
    activate("two");
    store
        .write_listening_stats(&[account_play("two", today, "Account two")])
        .unwrap();
    assert_report(&["Account two", "Guest", "Local"], today, 1_000);

    connection
        .execute(
            "UPDATE account SET credential_ref = 'new-binding-one'
         WHERE provider = 'jellyfin' AND profile_id = 'one'",
            [],
        )
        .unwrap();
    assert_report(&["Account two", "Guest", "Local"], today, 1_000);
    activate("one");
    assert_report(&["Account one", "Guest", "Local"], monday, 1_000);
}

#[test]
fn listening_stats_require_both_metadata_and_transport_accounts() {
    let today = date(2026, 12, 3);
    for (transport, disconnect) in [
        (ProviderId::Spotify, ProviderId::Jellyfin),
        (ProviderId::SoundCloud, ProviderId::SoundCloud),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let mut connection = store.connect().unwrap();
        let accounts = [
            (ProviderId::Jellyfin, "one", "metadata-binding"),
            (ProviderId::Jellyfin, "two", "other-metadata-binding"),
            (transport, "stream", "transport-binding"),
        ];
        for (provider, profile, binding) in accounts {
            connection
                .execute(
                    "INSERT INTO account VALUES (?1, ?2, 'Fixture', ?3, ?4)",
                    params![
                        provider.as_str(),
                        profile,
                        r#"{"home":false,"profile_selection":false,"device_code":false}"#,
                        binding
                    ],
                )
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO account_source VALUES ('jellyfin', 'one'), (?1, 'stream')",
                [transport.as_str()],
            )
            .unwrap();

        let mut play = checkpoint("one", today, "Private metadata", 10_000);
        play.track.media = Some(if transport == ProviderId::Spotify {
            Media::File("shared-relative-path.flac".into())
        } else {
            Media::Provider {
                provider: ProviderId::Jellyfin,
                id: "shared-recording-id".into(),
            }
        });
        let assign_owner = |play: &mut ListeningCheckpoint, profile: &str| {
            if transport == ProviderId::Spotify {
                play.playlist = PlaylistKey::Source {
                    provider: ProviderId::Jellyfin,
                    profile: Some(profile.into()),
                    id: "shared-playlist-id".into(),
                };
            } else {
                let identity = LikeIdentity {
                    provider: Some(ProviderId::Jellyfin),
                    profile: Some(profile.into()),
                    id: "shared-recording-id".into(),
                };
                play.track.id = format!("liked:{}", serde_json::to_string(&identity).unwrap());
            }
        };
        assign_owner(&mut play, "one");
        play.account = store.account(transport, "stream").unwrap();
        let report = || {
            store
                .listening_stats(ListeningStatsPeriod::Four, today)
                .unwrap()
        };
        store.write_listening_stats(&[play.clone()]).unwrap();
        assert!(report().coverage_start.is_none());

        play.metadata_account = store.account(ProviderId::Jellyfin, "one").unwrap();
        store.write_listening_stats(&[play.clone()]).unwrap();
        assert_eq!(report().tracks[0].title, "Private metadata");
        assert_eq!(report().artists[0].listened_ms, 10_000);

        let revoked = if disconnect == ProviderId::Jellyfin {
            play.metadata_account.as_ref().unwrap()
        } else {
            play.account.as_ref().unwrap()
        };
        assert!(store.forget_music_account(revoked).unwrap());
        assert!(report().tracks.is_empty());
        assert!(report().artists.is_empty());
        assert_eq!(report().weeks[3].listened_ms, 0);
        assert!(report().coverage_start.is_none());
        let mut late = play.clone();
        late.listened_ms = 22_000;
        store.write_listening_stats(&[late.clone()]).unwrap();

        connection.execute(
            "UPDATE account SET credential_ref = 'new-binding' WHERE provider = ?1 AND profile_id = ?2",
            params![disconnect.as_str(), revoked.profile.id],
        ).unwrap();
        store.write_listening_stats(&[late]).unwrap();
        assert_eq!(report().weeks[3].listened_ms, 10_000);
        connection
            .execute(
                "UPDATE account_source SET profile_id = 'two' WHERE provider = 'jellyfin'",
                [],
            )
            .unwrap();
        let mut other = play.clone();
        assign_owner(&mut other, "two");
        other.play_id = "two".into();
        other.track.title = "Other profile".into();
        other.account = store.account(transport, "stream").unwrap();
        other.metadata_account = store.account(ProviderId::Jellyfin, "two").unwrap();
        store.write_listening_stats(&[other]).unwrap();
        assert_eq!(report().tracks[0].title, "Other profile");
        let distinct: i64 = connection
            .query_row(
                "SELECT COUNT(DISTINCT recording) FROM listening_stats_play",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(distinct, 2);

        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        delete_account_listening_stats(&transaction, &disconnect, &revoked.profile.id).unwrap();
        transaction.commit().unwrap();
        let remaining: i64 = connection
            .query_row("SELECT COUNT(*) FROM listening_stats_day", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(remaining, i64::from(disconnect == ProviderId::Jellyfin));
    }
}

#[test]
fn listening_stats_saturate_out_of_range_sql_integer_totals() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let today = date(2026, 12, 3);
    let large_exact = (1_u64 << 53) + 1;
    store
        .write_listening_stats(&[
            checkpoint("one", today, "Example", u64::MAX),
            checkpoint("two", today, "Example", 1),
            checkpoint("three", date(2026, 11, 29), "Example", large_exact),
        ])
        .unwrap();
    let report = store
        .listening_stats(ListeningStatsPeriod::Four, today)
        .unwrap();
    assert_eq!(report.tracks[0].plays, 3);
    assert_eq!(report.tracks[0].listened_ms, i64::MAX as u64);
    assert_eq!(report.weeks[2].listened_ms, large_exact);
    assert_eq!(report.weeks[3].listened_ms, i64::MAX as u64);
}
