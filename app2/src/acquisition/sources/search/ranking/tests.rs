use super::super::DeclaredAudioFormat::{Aiff, Flac, Mp3, Wav};
use super::*;

fn hit(pin: &str, id: &str, selections: &[u32]) -> TorrentSearchHit {
    TorrentSearchHit {
        direct_recording: None,
        catalog_pin: pin.into(),
        source_id: id.into(),
        title: "Test audio source".into(),
        artist: "Björk".into(),
        authority: "Same visible licensing statement".into(),
        album: Some("Vespertine".into()),
        track: Some("Hidden Place".into()),
        edition: Some("Studio original".into()),
        year: Some(2001),
        file_indices: selections.to_vec(),
        size_bytes: 4096,
        declared_formats: vec![None],
    }
}

fn query() -> TorrentSearchQuery {
    TorrentSearchQuery {
        artist: Some("bjork".into()),
        album: Some("Vespertine".into()),
        track: Some("Hidden place".into()),
        edition: Some("studio original".into()),
        year: Some(2001),
    }
}

fn order(hits: &[TorrentSearchHit]) -> Vec<(&str, &str, &[u32])> {
    hits.iter()
        .map(|hit| {
            (
                hit.catalog_pin.as_str(),
                hit.source_id.as_str(),
                hit.file_indices.as_slice(),
            )
        })
        .collect()
}

#[test]
fn exact_metadata_outranks_prefix_and_substring_without_guessing_from_source_title() {
    let exact = hit("approved", "zz-exact", &[0]);
    let mut extended = hit("approved", "aa-prefix", &[0]);
    extended.track = Some("Hidden Place live".into());
    let mut infix = hit("approved", "ab-substring", &[0]);
    infix.track = Some("Unhidden Place".into());
    let mut unknown_track = hit("approved", "ac-no-track", &[0]);
    unknown_track.track = None;
    unknown_track.title = "Hidden Place".into();
    let mut other_year = hit("approved", "ab-year", &[0]);
    other_year.year = Some(2011);
    let mut other_album = hit("approved", "ac-album", &[0]);
    other_album.album = Some("Vespertine disc 2".into());
    let mut other_artist = hit("approved", "ad-artist", &[0]);
    other_artist.artist = "Björk Tribute".into();
    let mut other_edition = hit("approved", "ae-edition", &[0]);
    other_edition.edition = Some("Studio original reissue".into());

    let ranked = rank_candidates(
        vec![
            unknown_track,
            other_edition,
            other_artist,
            infix,
            other_year,
            other_album,
            extended,
            exact,
        ],
        &query(),
    );
    assert_eq!(
        ranked
            .iter()
            .map(|r| r.source_id.as_str())
            .collect::<Vec<_>>(),
        [
            "zz-exact",
            "ab-year",
            "ae-edition",
            "ad-artist",
            "ac-album",
            "aa-prefix",
            "ab-substring",
            "ac-no-track"
        ]
    );
}

#[test]
fn dedup_collapses_only_identical_authorized_choices_and_keeps_stable_order() {
    let same = hit("pin-one", "same-source", &[1, 0]);
    let another_grant = hit("pin-two", "same-source", &[1, 0]);
    let another_source = hit("pin-one", "another-source", &[1, 0]);
    let reordered_files = hit("pin-one", "same-source", &[0, 1]);
    let mut remaster = hit("pin-one", "same-source", &[1, 0]);
    remaster.edition = Some("Remaster".into());
    let mut changed_evidence = hit("pin-one", "same-source", &[1, 0]);
    changed_evidence.authority = "Another holder".into();
    let items = [
        same.clone(),
        reordered_files,
        another_grant,
        changed_evidence,
        remaster,
        another_source,
        same,
    ];
    let ordered = rank_candidates(items.to_vec(), &query());
    let reversed = rank_candidates(items.into_iter().rev().collect(), &query());
    assert_eq!(ordered.len(), 6);
    assert_eq!(order(&ordered), order(&reversed));
    assert_eq!(
        ordered
            .iter()
            .map(|r| (&r.authority, &r.edition))
            .collect::<Vec<_>>(),
        reversed
            .iter()
            .map(|r| (&r.authority, &r.edition))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        ordered
            .iter()
            .filter(|r| r.catalog_pin == "pin-two")
            .count(),
        1
    );
    assert_eq!(
        ordered
            .iter()
            .filter(|r| r.edition.as_deref() == Some("Remaster"))
            .count(),
        1
    );
    assert_eq!(
        ordered
            .iter()
            .filter(|r| r.authority == "Another holder")
            .count(),
        1
    );
}

#[test]
fn format_hint_sorts_ties_after_relevance_and_never_promotes_a_mixed_album() {
    let candidate = |id, formats| TorrentSearchHit {
        declared_formats: formats,
        ..hit("approved", id, &[0, 1])
    };
    let mut less_relevant = candidate("low-relevance-flac", vec![Some(Flac)]);
    less_relevant.track = Some("Hidden Place remix".into());
    let ranked = rank_candidates(
        vec![
            candidate("b-mp3", vec![Some(Mp3)]),
            candidate("z-wav", vec![Some(Wav)]),
            candidate("y-flac-aiff", vec![Some(Flac), Some(Aiff)]),
            candidate("u-unknown", vec![None]),
            candidate("m-mixed-unreported", vec![None, Some(Flac)]),
            candidate("a-mixed-lossy", vec![Some(Flac), Some(Mp3)]),
            less_relevant,
        ],
        &query(),
    );
    assert_eq!(
        ranked
            .iter()
            .map(|hit| hit.source_id.as_str())
            .collect::<Vec<_>>(),
        [
            "y-flac-aiff",
            "z-wav",
            "m-mixed-unreported",
            "u-unknown",
            "a-mixed-lossy",
            "b-mp3",
            "low-relevance-flac"
        ]
    );
}
