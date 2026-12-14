use super::*;
use crate::{
    music::recommendations::{Mode, Ranking, hybrid::Basis},
    playback::{SoundSource, SoundStarted},
    playlist::Media,
};

#[test]
fn local_baseline_uses_only_listens_and_skips_observed_by_the_cutoff() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let now = 1_800_000_000;
    let entries = ["first", "second", "third"].map(|name| {
        let path = PathBuf::from(format!("{name}.flac"));
        QueueEntry {
            playlist: PlaylistKey::Local(1),
            playlist_revision: None,
            index: 0,
            recommendations: vec![],
            track: PlaylistTrack {
                id: path.to_str().unwrap().into(),
                title: name.into(),
                artist: name.into(),
                artists: vec![],
                artist_credits: vec![],
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: Some(60),
                media: Some(Media::File(path)),
            },
        }
    });
    let listen = |entry: &QueueEntry, at| {
        store
            .record_sound(&SoundStarted {
                generation: 1,
                started_at: chrono::DateTime::from_timestamp(at, 0).unwrap(),
                entry: entry.clone(),
                source: SoundSource::LocalFile,
                details: Default::default(),
            })
            .unwrap();
    };
    let rank = |cutoff| {
        Ranking::load_scoped(&store, Mode::Discoveries, Some(Scope::Local), cutoff)
            .unwrap()
            .picks(&entries, &[], entries.len(), 73, &HashMap::new())
            .into_iter()
            .map(|pick| (pick.entry.track.title, pick.reasons))
            .collect::<Vec<_>>()
    };
    listen(&entries[0], now);
    let baseline = rank(now);
    let reasons = |rows: &[(String, Vec<Basis>)], name: &str, reason| {
        rows.iter()
            .any(|(title, reasons)| title == name && reasons.contains(&reason))
    };
    assert!(reasons(&baseline, "first", Basis::History(1)));
    assert!(reasons(&baseline, "second", Basis::NotInRecentHistory));
    assert!(reasons(&baseline, "third", Basis::NotInRecentHistory));
    listen(&entries[1], now + 1);
    LOCAL_LISTENS.lock().unwrap().push_back(LocalListen {
        key: LocalListenKey::new(&entries[0].playlist, &entries[0].track, now).unwrap(),
        directory: dir.path().into(),
        measurements: (30_000, 60_000),
        observed_at: now + 30,
    });
    let skip = Skip {
        directory: dir.path().into(),
        identity: LikeIdentity::from_track(&entries[2].playlist, &entries[2].track).unwrap(),
        artist: entries[2].track.artist.clone(),
        artists: vec![],
        at: now + 1,
    };
    SKIPS.lock().unwrap().push_back(skip);
    let before = rank(now);
    let after = rank(now + 1);
    let after_completion = rank(now + 30);
    LOCAL_LISTENS
        .lock()
        .unwrap()
        .retain(|s| s.directory != dir.path());
    SKIPS.lock().unwrap().retain(|s| s.directory != dir.path());
    assert_eq!(before, baseline);
    let repeat = Basis::Taste(super::super::taste::Reason::Repeat(1));
    assert!(!reasons(&after, "first", repeat.clone()));
    assert!(reasons(&after_completion, "first", repeat));
    assert!(reasons(&after, "second", Basis::History(1)));
    assert!(!reasons(&after, "third", Basis::NotInRecentHistory));
}

#[test]
fn cached_provider_membership_is_display_only_but_own_actions_still_rank() {
    use crate::{
        music::region,
        providers::{ProviderId, collections::Collection},
    };
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let db = rusqlite::Connection::open(dir.path().join("mediadeka.sqlite3")).unwrap();
    let bindings = [
        (ProviderId::YandexMusic, "A"),
        (ProviderId::SoundCloud, "B"),
    ];
    let track = |id: &str, artist: &str, media| PlaylistTrack {
        id: id.into(),
        title: id.into(),
        artist: artist.into(),
        artists: vec![artist.into()],
        artist_credits: vec![],
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: Some(60),
        media: Some(media),
    };
    let entry = |playlist, track| QueueEntry {
        playlist,
        playlist_revision: None,
        index: 0,
        track,
        recommendations: vec![],
    };
    let local = |path: &str, artist: &str| {
        entry(
            PlaylistKey::Local(1),
            track(path, artist, Media::File(path.into())),
        )
    };
    let provider_track = |provider, profile: &str, id: &str, artist: &str| {
        entry(
            PlaylistKey::Source {
                provider,
                profile: Some(profile.into()),
                id: "list".into(),
            },
            track(
                id,
                artist,
                Media::Provider {
                    provider,
                    id: id.into(),
                },
            ),
        )
    };
    let now = 1_800_000_000;
    let market = region();
    let cancelled = AtomicBool::new(false);
    let entries = [
        local("own.flac", "Local tags"),
        local("similar-a.flac", "Remote A"),
        local("similar-b.flac", "Remote B"),
        provider_track(ProviderId::YandexMusic, "A", "100:200", "Remote A"),
        provider_track(ProviderId::SoundCloud, "B", "123", "Remote B"),
    ];
    for (provider, id) in bindings {
        db.execute(
            "INSERT INTO account(provider, profile_id, display_name, capabilities, credential_ref)
             VALUES (?1, ?2, 'Fixture', '{\"home\":true,\"profile_selection\":false,\"device_code\":false}', 'fixture-reference')",
            [provider.as_str(), id],
        ).unwrap();
        db.execute(
            "INSERT INTO account_source(provider,profile_id) VALUES (?1,?2)",
            [provider.as_str(), id],
        )
        .unwrap();
    }
    for (index, source) in [
        (0, SoundSource::LocalFile),
        (4, SoundSource::Stream(ProviderId::SoundCloud)),
    ] {
        store
            .record_sound(&SoundStarted {
                generation: 1,
                started_at: chrono::DateTime::from_timestamp(now, 0).unwrap(),
                entry: entries[index].clone(),
                source,
                details: Default::default(),
            })
            .unwrap();
    }
    for index in [0, 4] {
        let own = &entries[index];
        store
            .set_local_like(
                &LikeIdentity::from_track(&own.playlist, &own.track).unwrap(),
                &own.track,
                true,
                &cancelled,
            )
            .unwrap();
    }
    let snapshot = || Snapshot::load(&store, None, now).unwrap();
    let ranks = || {
        Ranking::load_scoped(&store, Mode::Familiar, None, now)
            .unwrap()
            .picks(&entries, &[], entries.len(), 73, &HashMap::new())
            .into_iter()
            .map(|pick| (pick.entry.track.id, pick.reasons))
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    let baseline = ranks();
    for ((provider, id), candidate) in bindings.into_iter().zip(&entries[3..]) {
        let account = store.account(provider, id).unwrap().unwrap();
        let data = Collection::Liked(vec![candidate.track.clone()]);
        assert!(
            store
                .save_music_snapshot(provider, Some(&account), &market, "liked", &data)
                .unwrap()
        );
        assert_eq!(
            store
                .music_snapshot::<Collection>(provider, Some(&account), &market, "liked")
                .unwrap(),
            Some(data)
        );
    }
    let after = snapshot();
    assert_eq!(after.profile, before.profile);
    assert_eq!(ranks(), baseline);
    assert_eq!(
        after
            .profile
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>(),
        ["Local tags"]
    );
    assert!(after.profile.genres.is_empty());
    assert_eq!(after.recent_artists.len(), 1);
    let reasons = |id: &str| {
        baseline
            .iter()
            .find(|(candidate, _)| candidate == id)
            .map(|(_, reasons)| reasons)
            .unwrap()
    };
    let liked = Basis::Taste(super::super::taste::Reason::LikedRecording);
    assert!(reasons("own.flac").contains(&liked));
    assert!(reasons("123").contains(&liked));
    assert!(reasons("123").contains(&Basis::History(1)));
    assert!(!reasons("100:200").contains(&liked));

    let binding_a = store
        .account(ProviderId::YandexMusic, "A")
        .unwrap()
        .unwrap();
    assert!(store.forget_music_account(&binding_a).unwrap());
    assert!(
        !store
            .save_music_snapshot(
                ProviderId::YandexMusic,
                Some(&binding_a),
                &market,
                "liked",
                &Collection::Liked(vec![entries[3].track.clone()]),
            )
            .unwrap()
    );
    assert!(
        store
            .music_snapshot::<Collection>(
                ProviderId::SoundCloud,
                store.account(ProviderId::SoundCloud, "B").unwrap().as_ref(),
                &market,
                "liked",
            )
            .unwrap()
            .is_some()
    );
    assert_eq!(snapshot().profile, before.profile);
    assert_eq!(ranks(), baseline);
}
