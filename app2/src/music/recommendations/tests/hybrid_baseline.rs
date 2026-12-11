use std::{collections::HashMap, path::PathBuf};

use crate::{
    music::{
        likes::LikeIdentity,
        matching::MatchLinks,
        recommendations::{Ranking, hybrid},
    },
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
};

#[derive(Clone, Copy)]
struct FixtureScore {
    candidate: usize,
    raw: f32,
    confirmed_version: bool,
    playable: bool,
}

fn entry(path: &str, artist: &str, media: bool) -> QueueEntry {
    QueueEntry {
        playlist: PlaylistKey::Local(1),
        playlist_revision: None,
        index: 0,
        track: PlaylistTrack {
            id: path.into(),
            title: "Same displayed title".into(),
            artist: artist.into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: None,
            album_ref: None,
            artwork: None,
            added: None,
            duration: None,
            media: media.then(|| Media::File(PathBuf::from(path))),
        },
        recommendations: Vec::new(),
    }
}

fn approved_scores(
    candidates: &[QueueEntry],
    rows: &[FixtureScore],
    allowed: bool,
) -> HashMap<LikeIdentity, hybrid::Evidence> {
    if !allowed {
        return HashMap::new();
    }
    let mut scores = HashMap::<LikeIdentity, f32>::new();
    for row in rows
        .iter()
        .filter(|row| row.confirmed_version && row.playable && row.raw.is_finite())
    {
        let candidate = &candidates[row.candidate];
        if candidate.is_playable()
            && let Some(identity) = LikeIdentity::from_track(&candidate.playlist, &candidate.track)
        {
            scores
                .entry(identity)
                .and_modify(|previous| *previous = previous.max(row.raw))
                .or_insert(row.raw);
        }
    }

    let mut sorted: Vec<_> = scores.into_iter().collect();
    sorted.sort_unstable_by(|(_, a), (_, b)| a.total_cmp(b));
    let n = sorted.len();
    if n < 2 || sorted[0].1 == sorted[n - 1].1 {
        return HashMap::new();
    }
    let mut evidence = HashMap::new();
    let mut start = 0;
    while start < n {
        let end = start + sorted[start..].partition_point(|(_, s)| *s == sorted[start].1);
        let percentile = (start + end - 1) as f32 / (2 * (n - 1)) as f32;
        for (identity, _) in &sorted[start..end] {
            evidence.insert(
                identity.clone(),
                hybrid::Evidence {
                    listenbrainz: Some(percentile),
                    ..Default::default()
                },
            );
        }
        start = end;
    }
    evidence
}

#[test]
fn isolated_hybrid_fixture_preserves_local_fallback_and_exact_version_evidence() {
    use hybrid::Basis;
    let candidates = [
        entry("a.wav", "A", true),
        entry("b.wav", "B", true),
        entry("alternate-b.wav", "B", true),
        entry("c.wav", "C", true),
        entry("d.wav", "D", true),
        entry("missing-transport.wav", "E", false),
        entry("b.wav", "B", true),
    ];
    let rank = Ranking::without_signals(MatchLinks::default());
    let pick = |entries: &[QueueEntry], evidence: &HashMap<LikeIdentity, hybrid::Evidence>| {
        rank.picks(entries, &[], 3, 73, evidence)
    };
    let id = |candidate: usize| {
        let entry = &candidates[candidate];
        LikeIdentity::from_track(&entry.playlist, &entry.track).unwrap()
    };
    let score = |candidate, raw| FixtureScore {
        candidate,
        raw,
        confirmed_version: true,
        playable: true,
    };
    let rows = [
        score(0, 1.0),
        score(1, 9.345),
        score(6, 9.345),
        FixtureScore {
            confirmed_version: false,
            ..score(2, 99.0)
        },
        score(3, 9.345),
        score(4, f32::NAN),
        FixtureScore {
            playable: false,
            ..score(5, 500.0)
        },
    ];
    let strong = approved_scores(&candidates, &rows, true);
    for location in [1, 3] {
        assert_eq!(strong[&id(location)].listenbrainz, Some(0.75));
    }
    assert_eq!(strong[&id(0)].listenbrainz, Some(0.0));
    for location in [2, 4, 5] {
        assert!(!strong.contains_key(&id(location)));
    }
    for flat in [&rows[1..2], &rows[1..3], &rows[1..4]] {
        assert!(approved_scores(&candidates, flat, true).is_empty());
    }
    assert!(approved_scores(&candidates, &[rows[1], rows[5]], true).is_empty());

    let local = pick(&candidates, &HashMap::new());
    let signed_out = pick(&candidates, &approved_scores(&candidates, &rows, false));
    let signature = |rows: &[hybrid::Pick]| {
        rows.iter()
            .map(|row| (row.entry.track.id.clone(), row.reasons.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(signature(&local), signature(&signed_out));

    let external_pool: Vec<_> = candidates
        .iter()
        .filter(|entry| {
            LikeIdentity::from_track(&entry.playlist, &entry.track)
                .is_some_and(|identity| strong.contains_key(&identity))
        })
        .cloned()
        .collect();
    let external = pick(&external_pool, &strong);
    let combined = pick(&candidates, &strong);
    let truth = ["b.wav", "c.wav"];
    let hits = |rows: &[hybrid::Pick]| {
        rows.iter()
            .filter(|row| truth.contains(&row.entry.track.id.as_str()))
            .count()
    };
    let unique_artists = |rows: &[hybrid::Pick]| {
        rows.iter()
            .map(|row| row.entry.track.artist.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };

    for result in [&local, &external, &combined] {
        assert!(
            result
                .iter()
                .all(|row| row.entry.track.id != "missing-transport.wav")
        );
        let unique: std::collections::BTreeSet<_> =
            result.iter().map(|row| &row.entry.track.id).collect();
        assert_eq!(unique.len(), result.len());
    }
    for result in [&external, &combined] {
        assert_eq!(hits(result), 2);
        for row in result {
            assert_eq!(
                row.reasons.contains(&Basis::ListenBrainz),
                truth.contains(&row.entry.track.id.as_str())
            );
        }
    }
    assert!(
        local
            .iter()
            .all(|row| !row.reasons.contains(&Basis::ListenBrainz))
    );
    println!(
        "Synthetic Recall@3 (hits/2), distinct artists: local={}/2, {}; external={}/2, {}; hybrid={}/2, {}",
        hits(&local),
        unique_artists(&local),
        hits(&external),
        unique_artists(&external),
        hits(&combined),
        unique_artists(&combined)
    );
}

#[test]
fn acoustic_similarity_does_not_make_two_recordings_one_and_no_model_stays_local() {
    use hybrid::Basis;

    let original = entry("studio.wav", "Artist", true);
    let alternate = entry("live.wav", "Artist", true);
    let distinct = [&original, &alternate]
        .map(|entry| LikeIdentity::from_track(&entry.playlist, &entry.track).unwrap());
    assert_ne!(distinct[0], distinct[1]);
    let candidates = [original.clone(), alternate, original];
    let rank = Ranking::without_signals(MatchLinks::default());
    let picks = |evidence: &HashMap<LikeIdentity, hybrid::Evidence>| {
        rank.picks(&candidates, &[], candidates.len(), 73, evidence)
    };
    let signature = |rows: &[hybrid::Pick]| {
        rows.iter()
            .map(|row| (row.entry.track.id.clone(), row.reasons.clone()))
            .collect::<Vec<_>>()
    };
    let local = picks(&HashMap::new());
    assert_eq!(local.len(), 2);
    assert!(local.iter().all(|row| {
        row.reasons.contains(&Basis::LocalLibrary)
            && !row.reasons.contains(&Basis::AcousticSimilarity)
    }));
    let acoustic = |score| {
        picks(&HashMap::from([(
            distinct[1].clone(),
            hybrid::Evidence {
                acoustic: Some(score),
                ..Default::default()
            },
        )]))
    };
    for score in [0.0, f32::NAN, 1.01] {
        assert_eq!(signature(&acoustic(score)), signature(&local));
    }

    let similar = acoustic(1.0);
    assert_eq!(similar.len(), 2);
    for (expected, path) in [(false, "studio.wav"), (true, "live.wav")] {
        let row = similar
            .iter()
            .find(|row| row.entry.track.id == path)
            .unwrap();
        assert_eq!(row.reasons.contains(&Basis::AcousticSimilarity), expected);
    }
}
