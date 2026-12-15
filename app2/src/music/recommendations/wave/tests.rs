use crate::playlist::{Media, PlaylistKey, PlaylistTrack};

use super::*;

#[test]
fn saved_radio_filters_station_candidates_again_after_restoration() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let cancelled = AtomicBool::new(false);
    let provider = ProviderId::YandexMusic;
    let confirmed = "940021711";
    let ordinary = "940021712";
    let unknown = "940021713";
    let key = PlaylistKey::Station {
        provider,
        profile: Some("fixture".into()),
        id: "track:940021719".into(),
    };
    let entries: Vec<_> = [confirmed, ordinary, unknown]
        .into_iter()
        .enumerate()
        .map(|(index, id)| QueueEntry {
            playlist: key.clone(),
            playlist_revision: None,
            index,
            track: PlaylistTrack {
                id: id.into(),
                title: format!("Fixture {id}"),
                artist: "Fixture Artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: Some(180),
                media: Some(Media::Provider {
                    provider,
                    id: id.into(),
                }),
            },
            recommendations: Vec::new(),
        })
        .collect();
    let feed = Feed {
        personal: Arc::new(Mix::default()),
        stations: vec![StationSource {
            key,
            title: "Offline radio fixture".into(),
        }]
        .into(),
        sessions: StationSessions::default(),
        policy: RankPolicy::Mode(Mode::Discoveries),
        access: Access::Saved,
        local_track: None,
    };
    let prepare = |feed: Feed, queued: &[QueueEntry]| {
        feed.finish_batch(
            &store,
            StationCandidates {
                entries: entries.clone(),
                unavailable: Vec::new(),
                sessions: StationSessions::default(),
            },
            queued,
            &cancelled,
        )
        .unwrap()
    };
    let ids = |batch: Vec<QueueEntry>| {
        batch
            .into_iter()
            .map(|entry| entry.track.id)
            .collect::<BTreeSet<_>>()
    };
    let id_set = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
    antislop::remember_fixture(confirmed, true);
    antislop::remember_fixture(ordinary, false);

    let mut initial = prepare(feed, &[]);
    assert_eq!(
        ids(initial.take_initial_entries()),
        id_set(&[confirmed, ordinary, unknown])
    );
    assert!(store.antislop_exclusions().unwrap().is_empty());

    store.set_antislop_enabled(true).unwrap();
    let mut filtered = prepare(initial.feed, &[]);
    let next = filtered.take_initial_entries();
    assert_eq!(ids(next.clone()), id_set(&[ordinary, unknown]));
    assert_eq!(
        ids(filtered.entries(std::slice::from_ref(&entries[2]))),
        id_set(&[ordinary])
    );
    let exclusions = store.antislop_exclusions().unwrap();
    assert_eq!(exclusions.len(), 1);
    assert_eq!(exclusions[0].id, confirmed);

    assert!(store.restore_antislop_track(confirmed).unwrap());
    let mut restored = prepare(filtered.feed, &next);
    assert_eq!(ids(restored.take_initial_entries()), id_set(&[confirmed]));
    assert!(store.antislop_exclusions().unwrap().is_empty());
}
