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
                started_at: at,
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
