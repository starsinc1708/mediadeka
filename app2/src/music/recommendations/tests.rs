use crate::{
    music::{ObjectKind, ObjectRef, likes::LikeIdentity, matching::MatchLinks},
    playback::{Playback, SoundSource},
    playlist::{Media, PlaylistTrack},
};

use super::*;

fn build_entries(playlists: &[(usize, LoadedPlaylist)], links: MatchLinks) -> Vec<QueueEntry> {
    Ranking::without_signals(links).entries(&build_candidates(playlists), &[])
}

fn confirm_yandex_alias(store: &Store, provider: ProviderId, id: &str) {
    let region = region();
    let reference = ObjectRef {
        provider,
        kind: ObjectKind::Track,
        id: id.into(),
    };
    assert!(
        store
            .claim_music_match(&region, &reference, 100, 150)
            .unwrap()
    );
    store
        .save_music_match(
            &region,
            &[reference],
            150,
            999,
            &serde_json::json!({
                "links": [{
                    "platform": "yandex-music",
                    "id": "100:201",
                    "url": "https://music.yandex.ru/album/201/track/100",
                    "evidence": "ISRC",
                    "checked_at": 100
                }]
            }),
        )
        .unwrap();
}

fn connect_fixture_accounts(profile: &std::path::Path, providers: &[ProviderId]) {
    let mut connection = rusqlite::Connection::open(profile.join("mediadeka.sqlite3")).unwrap();
    let transaction = connection.transaction().unwrap();
    for provider in providers {
        transaction
            .execute(
                r#"INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
                 VALUES (?1, 'profile', 'Fixture',
                         '{"home":true,"profile_selection":false,"device_code":false}', 'fixture-reference')"#,
                [provider.as_str()],
            )
            .unwrap();
        transaction
            .execute(
                "INSERT INTO account_source (provider, profile_id) VALUES (?1, 'profile')",
                [provider.as_str()],
            )
            .unwrap();
    }
    transaction.commit().unwrap();
}

fn list(provider: ProviderId, id: &str, title: &str, ids: &[(&str, &str)]) -> LoadedPlaylist {
    LoadedPlaylist {
        key: PlaylistKey::Source {
            provider,
            profile: Some("profile".into()),
            id: id.into(),
        },
        origin: RecommendationOrigin {
            provider,
            playlist: title.into(),
            playlist_id: id.into(),
        },
        data: Playlist {
            name: title.into(),
            owner: None,
            artwork: None,
            link: None,
            source_revision: None,
            tracks: ids
                .iter()
                .map(|&(id, title)| PlaylistTrack {
                    id: id.into(),
                    title: title.into(),
                    artist: "Artist".into(),
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album_ref: None,
                    album: None,
                    artwork: None,
                    added: None,
                    duration: Some(180),
                    media: Some(Media::Provider {
                        provider,
                        id: id.into(),
                    }),
                })
                .collect(),
        },
    }
}

#[path = "tests/hybrid_baseline.rs"]
mod hybrid_baseline;

#[test]
fn offline_local_pool_checks_a_bounded_fallback_when_sampled_files_are_missing() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let mut database =
        rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    crate::storage::register_functions(&database).unwrap();
    database
        .execute(
            "INSERT INTO local_playlist (id, name) VALUES (1, 'Local')",
            [],
        )
        .unwrap();
    let older = profile.path().join("older.wav");
    let newer = profile.path().join("newer.wav");
    let transaction = database.transaction().unwrap();
    for index in 0..600 {
        let path = match index {
            0 => older.clone(),
            599 => newer.clone(),
            _ => profile.path().join(format!("unmounted/{index}.wav")),
        };
        transaction
            .execute(
                "INSERT INTO local_playlist_track
                 (playlist_id, ordinal, path, title, artist, added)
                 VALUES (1, ?1, ?2, 'Offline fixture', 'Local artist', '2026-01-01')",
                rusqlite::params![index, path.to_str().unwrap()],
            )
            .unwrap();
    }
    transaction.commit().unwrap();
    let wav = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0\0\0\x01\0";
    std::fs::write(&older, wav).unwrap();

    let now = 0;
    let cancelled = AtomicBool::new(false);
    let load = |cancelled: &AtomicBool| local_candidates(&store, now, cancelled).unwrap();
    let picks = load(&cancelled);
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].library_file(), older.to_str());
    assert!(picks[0].recommendations.is_empty());
    let ranking = Ranking::load_scoped(
        &store,
        Mode::Discoveries,
        Some(crate::music::library::Scope::Local),
        now,
    )
    .unwrap();
    let ranked = ranking.picks_for_day(&picks, &[], 1);
    assert_eq!(ranked.len(), 1);
    assert!(ranked[0].reasons.contains(&hybrid::Basis::LocalLibrary));

    std::fs::write(&newer, wav).unwrap();
    let picks = load(&cancelled);
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].library_file(), newer.to_str());

    std::fs::remove_file(newer).unwrap();
    std::fs::remove_file(older).unwrap();
    assert!(load(&cancelled).is_empty());
    assert!(load(&AtomicBool::new(true)).is_empty());
}

#[test]
fn confirmed_duplicates_keep_origins_and_different_recordings_stay_separate() {
    use ProviderId::{SoundCloud, Spotify, YandexMusic};

    let spotify = "12AbCdEfgHiJkL0mNOpQRs";
    let different_version = "34AbCdEfgHiJkL0mNOpQRs";
    let lists = [
        (
            0,
            list(
                Spotify,
                "daily",
                "Daily Mix",
                &[(spotify, "Song"), (different_version, "Song (Live)")],
            ),
        ),
        (
            0,
            list(
                YandexMusic,
                "weekly",
                "Дежавю",
                &[("100:200", "Song"), ("101:200", "Song")],
            ),
        ),
        (
            0,
            list(SoundCloud, "discovery", "Weekly", &[("123", "Song")]),
        ),
        (
            1,
            list(YandexMusic, "daily", "Плейлист дня", &[("100:201", "Song")]),
        ),
    ];
    let reference = |provider, id: &str| ObjectRef {
        provider,
        kind: ObjectKind::Track,
        id: id.into(),
    };
    let links = MatchLinks {
        native: vec![
            (
                reference(Spotify, spotify),
                reference(YandexMusic, "100:999"),
            ),
            (
                reference(Spotify, different_version),
                reference(YandexMusic, "100:999"),
            ),
        ],
        ..Default::default()
    };
    let entries = build_entries(&lists, links);
    assert_eq!(
        entries
            .iter()
            .map(|entry| &*entry.track.id)
            .collect::<Vec<_>>(),
        [spotify, "123", different_version, "101:200"]
    );
    assert_eq!(
        entries[0].recommendations,
        [&lists[0], &lists[1], &lists[3]].map(|(_, list)| list.origin.clone())
    );
    assert!(
        entries[1..]
            .iter()
            .all(|entry| entry.recommendations.len() == 1)
    );
}

#[test]
fn first_twenty_distinct_recordings_keep_origins_seen_after_the_cutoff() {
    use ProviderId::SoundCloud;
    let titles = (1..=21).map(|index| index.to_string()).collect::<Vec<_>>();
    let tracks = titles
        .iter()
        .map(|id| (id.as_str(), id.as_str()))
        .collect::<Vec<_>>();
    let mut rotated = tracks.clone();
    rotated.rotate_left(1);
    let other = list(SoundCloud, "weekly", "Weekly", &rotated);
    let first = list(SoundCloud, "daily", "Mix 1", &tracks);
    let entries = build_entries(&[(0, first), (1, other)], MatchLinks::default());
    assert_eq!(entries.len(), 20);
    assert_eq!(entries[0].track.id, "1");
    assert_eq!(entries[0].recommendations.len(), 2);
    assert_eq!(entries.last().unwrap().track.id, "20");
}

#[test]
fn modes_use_history_and_likes_and_reactions_survive_reopening() {
    use ProviderId::{SoundCloud, Spotify, YandexMusic};

    let first = "12AbCdEfgHiJkL0mNOpQRs";
    let familiar = "34AbCdEfgHiJkL0mNOpQRs";
    let promoted = "56AbCdEfgHiJkL0mNOpQRs";
    let names = &[(first, "First"), (familiar, "Heard"), (promoted, "More")];
    let candidates = build_candidates(&[
        (0, list(Spotify, "daily", "Daily Mix", names)),
        (
            0,
            list(YandexMusic, "daily", "Дежавю", &[("100:200", "Heard")]),
        ),
        (0, list(SoundCloud, "weekly", "Weekly", &[("123", "Liked")])),
    ]);
    let played_alias = candidates
        .iter()
        .find(|entry| entry.track.id == "100:200")
        .unwrap();
    let liked = candidates
        .iter()
        .find(|entry| entry.track.id == "123")
        .unwrap();
    let promoted_entry = candidates
        .iter()
        .find(|entry| entry.track.id == promoted)
        .unwrap();
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    connect_fixture_accounts(profile.path(), &[Spotify, YandexMusic, SoundCloud]);
    confirm_yandex_alias(&store, Spotify, familiar);
    store
        .record_history(
            &played_alias.playlist,
            &played_alias.track,
            SoundSource::Stream(YandexMusic),
        )
        .unwrap();
    let liked_identity = LikeIdentity::from_track(&liked.playlist, &liked.track).unwrap();
    store
        .set_local_like(&liked_identity, &liked.track, true, &AtomicBool::new(false))
        .unwrap();
    let ranked = |store: &Store, mode| {
        Ranking::load(store, mode)
            .unwrap()
            .entries(&candidates, &[])
    };
    let ids = |entries: Vec<QueueEntry>| {
        entries
            .into_iter()
            .map(|entry| entry.track.id)
            .collect::<Vec<_>>()
    };
    let familiar_entries = ranked(&store, Mode::Familiar);
    assert_eq!(familiar_entries[0].recommendations.len(), 2);
    assert_eq!(ids(familiar_entries), ["100:200", "123", first, promoted]);
    assert_eq!(
        ids(ranked(&store, Mode::Discoveries)),
        [first, promoted, "123", "100:200"]
    );
    set_reaction(&store, promoted_entry, Reaction::MoreLikeThis).unwrap();
    set_reaction(&store, played_alias, Reaction::Hide).unwrap();
    drop(store);

    let reopened = Store::open(profile.path()).unwrap();
    assert_eq!(
        ids(ranked(&reopened, Mode::Familiar)),
        ["123", promoted, first]
    );
    assert_eq!(
        ids(ranked(&reopened, Mode::Discoveries)),
        [promoted, first, "123"]
    );
    let spotify_alias = candidates
        .iter()
        .find(|entry| entry.track.id == familiar)
        .unwrap();
    set_reaction(&reopened, spotify_alias, Reaction::MoreLikeThis).unwrap();
    assert_eq!(
        ids(ranked(&reopened, Mode::Familiar)),
        ["100:200", "123", promoted, first]
    );
}

#[test]
fn provider_reaction_is_exact_without_promoting_other_recordings_by_artist() {
    use ProviderId::{SoundCloud, YandexMusic};

    let mut playlist = list(
        SoundCloud,
        "daily",
        "Weekly",
        &[
            ("1", "Queued"),
            ("2", "Other"),
            ("3", "Same artist"),
            ("4", "Collaboration"),
            ("5", "Exact reaction"),
        ],
    );
    for (track, artist) in playlist.data.tracks.iter_mut().zip([
        "АККОРД!",
        "Artist",
        " АкКорд ",
        "Аккорд, Duo",
        "Solo",
    ]) {
        track.artist = artist.into();
    }
    let candidates = build_candidates(&[(0, playlist)]);
    let queued_alias = build_candidates(&[(
        0,
        list(YandexMusic, "daily", "Микс", &[("100:200", "Queued")]),
    )]);
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    connect_fixture_accounts(profile.path(), &[YandexMusic, SoundCloud]);
    confirm_yandex_alias(&store, SoundCloud, "1");
    set_reaction(&store, &candidates[0], Reaction::MoreLikeThis).unwrap();
    set_reaction(&store, &candidates[4], Reaction::MoreLikeThis).unwrap();
    drop(store);

    let rank = |store: &Store, excluded: &[QueueEntry]| {
        Ranking::load(store, Mode::Discoveries).unwrap().picks(
            &candidates,
            excluded,
            candidates.len(),
            73,
            &HashMap::new(),
        )
    };
    let reopened = Store::open(profile.path()).unwrap();
    let picks = rank(&reopened, &queued_alias);
    assert!(!picks.iter().any(|pick| pick.entry.track.id == "1"));
    assert!(picks.iter().any(|pick| pick.entry.track.id == "5"
        && pick.reasons.contains(&super::hybrid::Basis::Requested)));
    assert!(picks.iter().all(|pick| {
        !pick
            .reasons
            .contains(&super::hybrid::Basis::PreferredArtist)
    }));

    set_reaction(&reopened, &queued_alias[0], Reaction::Hide).unwrap();
    drop(reopened);

    let reopened = Store::open(profile.path()).unwrap();
    assert!(
        !rank(&reopened, &[])
            .iter()
            .any(|pick| pick.entry.track.id == "1")
    );
}

#[test]
fn confirmed_exclusions_cross_an_alias_absent_from_the_queue_and_batch() {
    use ProviderId::{SoundCloud, Spotify, YandexMusic};

    let spotify_id = "12AbCdEfgHiJkL0mNOpQRs";
    let batch = build_candidates(&[(
        0,
        list(Spotify, "daily", "Daily Mix", &[(spotify_id, "Same")]),
    )]);
    let current =
        build_candidates(&[(0, list(SoundCloud, "weekly", "Weekly", &[("123", "Same")]))]);
    let identity =
        |entry: &QueueEntry| LikeIdentity::from_track(&entry.playlist, &entry.track).unwrap();
    let absent = LikeIdentity {
        provider: Some(YandexMusic),
        profile: Some("profile".into()),
        id: "100:200".into(),
    };
    let links = MatchLinks {
        choices: vec![
            (identity(&batch[0]), absent.clone()),
            (absent, identity(&current[0])),
        ],
        ..Default::default()
    };
    let ranking = Ranking::without_signals(links);
    assert_eq!(ranking.entries(&batch, &[]).len(), 1);
    assert!(ranking.entries(&batch, &current).is_empty());
}

#[test]
fn saved_mix_and_wave_refills_filter_automatic_entries_and_preserve_manual_tracks() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    connect_fixture_accounts(profile.path(), &[ProviderId::YandexMusic]);
    let provider = ProviderId::YandexMusic;
    let list_id = "fixture-owner:101";
    let confirmed = "940021701";
    let confirmed_first_album = "940021701:1";
    let confirmed_second_album = "940021701:2";
    let ordinary = "940021702";
    let unknown = "940021703";
    let list = list(
        provider,
        list_id,
        "Cached mix",
        &[
            (confirmed_first_album, "Marked"),
            (confirmed_second_album, "Marked"),
            (ordinary, "No mark"),
            (unknown, "Unknown"),
        ],
    );
    let account = store.account(provider, "profile").unwrap().unwrap();
    let scope =
        PlaylistScope::for_source(&store, provider, Some(account), list_id, &region()).unwrap();
    assert!(scope.save(&list.data).unwrap());
    antislop::remember_fixture(confirmed, true);
    antislop::remember_fixture(ordinary, false);

    let selection = Selection {
        provider,
        profile: "profile".into(),
        id: list_id.into(),
        title: list.data.name.clone(),
    };
    let cancelled = AtomicBool::new(false);
    let load_mix = || {
        home_mix(
            &store,
            vec![selection.clone()],
            Mode::Discoveries,
            wave::Access::Saved,
            &cancelled,
        )
        .unwrap()
        .entries
    };
    let ids = |entries: Vec<QueueEntry>| {
        entries
            .into_iter()
            .map(|entry| entry.track.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(load_mix()), [confirmed_first_album, ordinary, unknown]);

    store.set_antislop_enabled(true).unwrap();
    assert_eq!(ids(load_mix()), [ordinary, unknown]);
    let batch = wave::start(
        &store,
        vec![selection.clone()],
        Vec::new(),
        Mode::Discoveries,
        wave::Access::Saved,
        &[],
        &cancelled,
    )
    .unwrap();
    let wave_entries = batch.entries(&[]);
    assert_eq!(ids(wave_entries.clone()), [ordinary, unknown]);
    assert_eq!(store.antislop_exclusions().unwrap().len(), 1);

    let mut playback = Playback::new();
    assert_eq!(scope.cached().unwrap().unwrap(), list.data);
    let manual = build_candidates(&[(0, list)]).remove(0);
    playback.append(vec![manual.clone()]);
    assert!(playback.entries().eq([&manual]));

    assert!(store.restore_antislop_track(confirmed).unwrap());
    let batch = batch
        .feed
        .refill(&store, &wave_entries, &cancelled)
        .unwrap();
    assert_eq!(ids(batch.entries(&wave_entries)), [confirmed_first_album]);
    assert!(store.antislop_exclusions().unwrap().is_empty());
}
