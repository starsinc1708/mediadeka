use super::*;

const ORIG: &str = "00000000-0000-0000-0000-000000000001";
const REMASTER: &str = "00000000-0000-0000-0000-000000000002";
const LIVE: &str = "00000000-0000-0000-0000-000000000003";
const EXPLICIT: &str = "00000000-0000-0000-0000-000000000004";
const RECORDING: &str = "00000000-0000-0000-0000-000000000010";
const SLOT: &str = "00000000-0000-0000-0000-000000000020";
const OTHER: &str = "00000000-0000-0000-0000-000000000030";

fn edition(release: &str, track: &str) -> EditionEvidence {
    EditionEvidence {
        title: "Studio album".into(),
        artist: "Ensemble".into(),
        release_mbid: release.into(),
        slots: vec![EditionSlot {
            title: "Song".into(),
            disc_number: 1,
            track_number: 1,
            release_track_mbid: Some(track.into()),
            recording_mbid: Some(RECORDING.into()),
        }],
    }
}

#[test]
fn shared_recording_or_isrc_never_lends_files_to_other_editions() {
    let original = edition(ORIG, SLOT);
    let known = NativeTrackMetadata {
        release_mbid: Some(ORIG.into()),
        recording_mbid: Some(RECORDING.into()),
        ..Default::default()
    };
    let orphan = NativeTrackMetadata {
        recording_mbid: Some(RECORDING.into()),
        ..Default::default()
    };
    let weak = NativeTrackMetadata {
        isrc: Some("USABC2600001".into()),
        artist: Some("Identical artist".into()),
        ..Default::default()
    };
    let weak_group = NativeTrackMetadata {
        release_group_mbid: Some(ORIG.into()),
        ..weak.clone()
    };
    let files = vec![
        (1, known.clone()),
        (2, orphan),
        (3, weak),
        (4, weak_group),
        (1, known),
    ];
    assert_eq!(
        match_edition(&original, &files),
        EditionMatch {
            confirmed: vec![(0, 1)],
            ambiguous: vec![2]
        }
    );
    for release in [REMASTER, LIVE, EXPLICIT] {
        assert_eq!(
            match_edition(&edition(release, OTHER), &files),
            EditionMatch {
                confirmed: vec![],
                ambiguous: vec![2]
            }
        );
    }
}

#[test]
fn entire_tracklist_respects_positions_repeated_recordings_and_alternate_encodings() {
    let mut double = edition(ORIG, SLOT);
    double.slots.push(EditionSlot {
        title: "Song".into(),
        disc_number: 2,
        track_number: 1,
        release_track_mbid: Some(OTHER.into()),
        recording_mbid: Some(RECORDING.into()),
    });
    let file = NativeTrackMetadata {
        release_mbid: Some(ORIG.into()),
        recording_mbid: Some(RECORDING.into()),
        track_number: Some(1),
        ..Default::default()
    };
    let exact = NativeTrackMetadata {
        release_track_mbid: Some(OTHER.into()),
        ..Default::default()
    };
    let wrong = NativeTrackMetadata {
        disc_number: Some(1),
        ..exact.clone()
    };
    let files = vec![
        (10, file.clone()),
        (
            11,
            NativeTrackMetadata {
                disc_number: Some(2),
                ..file
            },
        ),
        (12, exact),
        (13, wrong),
    ];
    assert_eq!(
        match_edition(&double, &files),
        EditionMatch {
            confirmed: vec![(1, 11), (1, 12)],
            ambiguous: vec![10, 13]
        }
    );
    let mut disagree = files.clone();
    disagree.push((
        11,
        NativeTrackMetadata {
            release_track_mbid: Some(SLOT.into()),
            ..Default::default()
        },
    ));
    assert_eq!(
        match_edition(&double, &disagree).ambiguous,
        vec![10, 11, 13]
    );
}

#[test]
fn corrupted_catalog_or_conflicting_tags_cannot_confirm_a_file() {
    let mut release = edition(ORIG, SLOT);
    let tagged = NativeTrackMetadata {
        release_track_mbid: Some(SLOT.into()),
        release_mbid: Some(ORIG.into()),
        ..Default::default()
    };
    let other = NativeTrackMetadata {
        recording_mbid: Some(OTHER.into()),
        ..tagged.clone()
    };
    let conflicted = NativeTrackMetadata {
        identity_conflict: true,
        ..tagged.clone()
    };
    assert_eq!(
        match_edition(&release, &[(5, other), (6, conflicted)]).ambiguous,
        vec![5, 6]
    );
    release.slots.push(release.slots[0].clone());
    assert_eq!(match_edition(&release, &[(7, tagged)]).ambiguous, vec![7]);
}

#[test]
fn corroborating_a_whole_untagged_tracklist_suggests_but_never_confirms_an_edition() {
    let mut album = edition(ORIG, SLOT);
    album.slots.push(EditionSlot {
        title: "Finale".into(),
        disc_number: 1,
        track_number: 2,
        recording_mbid: None,
        release_track_mbid: None,
    });
    let first = NativeTrackMetadata {
        album: Some("Studio ALBUM".into()),
        album_artist: Some("Ensemble".into()),
        track_number: Some(1),
        title: Some("Song".into()),
        ..Default::default()
    };
    let second = NativeTrackMetadata {
        track_number: Some(2),
        title: Some("Finale".into()),
        ..first.clone()
    };
    assert_eq!(
        match_edition(&album, &[(10, first.clone())]),
        EditionMatch::default()
    );
    assert_eq!(
        match_edition(&album, &[(10, first.clone()), (11, second.clone())]),
        EditionMatch {
            confirmed: vec![],
            ambiguous: vec![10, 11]
        }
    );
    let mut wrong = second;
    wrong.title = Some("Finale (live)".into());
    assert_eq!(
        match_edition(&album, &[(10, first), (11, wrong)]),
        EditionMatch::default()
    );
}
