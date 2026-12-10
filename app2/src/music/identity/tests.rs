use std::collections::BTreeSet;

use serde::Deserialize;

use super::*;
use crate::{
    model::{ArtistDetails, ReleaseDetails},
    music::{MusicPage, ObjectKind},
    playlist::PlaylistTrack,
    providers::ProviderId,
};

const SUBJECT: &str = "00112233445566778899aabbccddeeff";
const ARTIST_MBID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const RECORDING_MBID: &str = "11111111-1111-4111-8111-111111111111";
const SECOND_RECORDING_MBID: &str = "22222222-2222-4222-8222-222222222222";
const RELEASE_MBID: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const RELEASE_TRACK_MBID: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
const SECOND_RELEASE_TRACK_MBID: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const RELEASE_GROUP_MBID: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const SECOND_RELEASE_GROUP_MBID: &str = "99999999-9999-4999-8999-999999999999";

#[derive(Deserialize)]
struct FixturePair {
    name: String,
    left: IdentitySubject,
    right: IdentitySubject,
    expected: Expectation,
}

#[derive(Deserialize)]
struct Expectation {
    #[serde(default)]
    artist: Option<String>,
    recording: String,
    release: String,
    release_group: String,
    link: String,
    state: String,
}

fn subject_id() -> CatalogId {
    CatalogId::parse(SUBJECT).unwrap()
}

#[test]
fn fixture_pairs_cover_recording_release_and_profile_boundaries() {
    let pairs: Vec<FixturePair> =
        serde_json::from_str(include_str!("fixtures/pairs.json")).unwrap();
    assert_eq!(pairs.len(), 31);
    for pair in pairs {
        let assessment = assess(&pair.left, &pair.right);
        assert_eq!(assessment, assess(&pair.right, &pair.left), "{}", pair.name);
        assert_eq!(
            assessment.recording.as_str(),
            pair.expected.recording,
            "{} recording",
            pair.name
        );
        assert_eq!(
            assessment.release.as_str(),
            pair.expected.release,
            "{} release",
            pair.name
        );
        assert_eq!(
            assessment.release_group.as_str(),
            pair.expected.release_group,
            "{} release group",
            pair.name
        );
        if let Some(expected) = pair.expected.artist {
            assert_eq!(assessment.artist.as_str(), expected, "{} artist", pair.name);
        }
        assert_eq!(
            assessment.link_created,
            pair.expected.link == "created",
            "{} link",
            pair.name
        );
        assert_eq!(
            assessment.state.as_str(),
            pair.expected.state,
            "{} state",
            pair.name
        );
    }
}

#[test]
fn normalization_reuses_the_existing_mbid_isrc_and_upc_rules() {
    assert_eq!(
        normalize_mbid("AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA").as_deref(),
        Some(ARTIST_MBID)
    );
    assert_eq!(normalize_mbid("00000000-0000-0000-0000-000000000000"), None);
    assert_eq!(normalize_mbid("not-an-mbid"), None);
    assert_eq!(
        normalize_isrc("us-abc-24-00123").as_deref(),
        Some("USABC2400123")
    );
    assert_eq!(normalize_isrc("USABC24001"), None);
    assert_eq!(
        normalize_upc("00886443927087").as_deref(),
        Some("886443927087")
    );
    assert_eq!(normalize_upc("123"), None);
}

#[test]
fn version_markers_cover_required_tokens_and_russian_synonyms() {
    assert_eq!(
        version_markers("Song (Deluxe) [Live]"),
        BTreeSet::from([VersionMarker::Deluxe, VersionMarker::Live])
    );
    assert!(version_markers("Ремастер 2011").contains(&VersionMarker::Remaster));
    assert!(version_markers("Radio Edit").contains(&VersionMarker::RadioEdit));
    assert!(version_markers("Расширенная версия").contains(&VersionMarker::Expanded));
    assert!(version_markers("Instrumental Mix").contains(&VersionMarker::Instrumental));
    assert!(version_markers("Plain Song").is_empty());
}

#[test]
fn identity_claim_validates_source_profile_and_value() {
    let claim = IdentityClaim::new(
        subject_id(),
        IdentityScheme::Isrc,
        "us-abc-24-00123",
        "spotify",
        IdentityProvenance::ProviderField,
        IdentityConfidence::Strong,
        IdentityState::Candidate,
        Some("profile-a".into()),
        1_000,
    )
    .unwrap();
    assert_eq!(claim.normalized, "USABC2400123");
    assert_eq!(claim.scheme.as_str(), "isrc");
    assert!(
        IdentityClaim::new(
            subject_id(),
            IdentityScheme::RecordingMbid,
            RECORDING_MBID,
            "",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .is_none()
    );
    assert!(
        IdentityClaim::new(
            subject_id(),
            IdentityScheme::RecordingMbid,
            "not-an-mbid",
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .is_none()
    );
    assert!(
        IdentityClaim::new(
            subject_id(),
            IdentityScheme::Isrc,
            "USABC2400123",
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            Some("bad\nscope".into()),
            1_000,
        )
        .is_none()
    );
    assert!(
        IdentityClaim::new(
            subject_id(),
            IdentityScheme::Isrc,
            "USABC2400123",
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            None,
            u64::MAX,
        )
        .is_none()
    );
}

#[test]
fn claims_from_page_read_the_existing_catalog_fields() {
    let reference = crate::model::ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Album,
        "0OdUWJ0sBjDrqHygGUXeCF".into(),
    )
    .unwrap();
    let mut album = MusicPage::new(reference, "Album".into());
    album.barcode = Some("00886443927087".into());
    album.release_details = Some(ReleaseDetails {
        musicbrainz_release_id: Some(RELEASE_MBID.into()),
        track_count: Some(2),
        ..ReleaseDetails::default()
    });
    let claims = claims_from_page(&album, &subject_id(), "spotify", Some("profile-a"), 1_000);
    assert_eq!(claims.len(), 2);
    assert!(claims.iter().all(|claim| claim.profile_scope.is_none()));
    assert!(claims.iter().any(|claim| {
        claim.scheme == IdentityScheme::Upc && claim.normalized == "886443927087"
    }));
    assert!(claims.iter().any(|claim| {
        claim.scheme == IdentityScheme::ReleaseMbid
            && claim.normalized == RELEASE_MBID
            && claim.confidence == IdentityConfidence::Decisive
    }));

    let reference = crate::model::ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Artist,
        "0OdUWJ0sBjDrqHygGUXeCF".into(),
    )
    .unwrap();
    let mut artist = MusicPage::new(reference, "Artist".into());
    artist.artist_details = Some(ArtistDetails {
        identity_ids: vec![ARTIST_MBID.into()],
        ..ArtistDetails::default()
    });
    let claims = claims_from_page(&artist, &subject_id(), "spotify", None, 1_000);
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].scheme, IdentityScheme::ArtistMbid);
    assert_eq!(claims[0].normalized, ARTIST_MBID);
}

#[test]
fn page_subjects_convert_durations_to_seconds_and_keep_claims() {
    let reference = crate::model::ObjectRef::native(
        ProviderId::Spotify,
        ObjectKind::Track,
        "0OdUWJ0sBjDrqHygGUXeCF".into(),
    )
    .unwrap();
    let mut page = MusicPage::new(reference, "Song".into());
    page.artists = vec!["Artist".into()];
    page.duration = Some(182_300);
    page.isrc = Some("US-ABC-24-00123".into());
    let subject = IdentitySubject::from_page(&page, None).unwrap();
    assert_eq!(subject.kind, IdentitySubjectKind::Track);
    assert_eq!(subject.duration, Some(182));
    assert_eq!(subject.isrc.as_deref(), Some("US-ABC-24-00123"));
    assert_eq!(subject.artist_set(), ["artist"]);
}

#[test]
fn playlist_track_subject_uses_existing_track_fields() {
    let track = PlaylistTrack {
        id: RELEASE_TRACK_MBID.into(),
        title: "Song".into(),
        artist: "Artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: None,
        album_ref: None,
        artwork: None,
        added: None,
        duration: Some(182),
        media: None,
    };
    let subject = IdentitySubject::from_track(&track, Some("profile-a"));
    assert_eq!(subject.kind, IdentitySubjectKind::Track);
    assert_eq!(subject.artists, ["Artist"]);
    assert_eq!(subject.duration, Some(182));
    assert_eq!(
        subject.release_track_mbid.as_deref(),
        Some(RELEASE_TRACK_MBID)
    );
    assert_eq!(subject.profile_scope.as_deref(), Some("profile-a"));
    assert!(subject.claims.iter().any(|claim| {
        claim.scheme == IdentityScheme::ReleaseTrackMbid
            && claim.value == RELEASE_TRACK_MBID
            && claim.state == IdentityState::Candidate
    }));
    assert_eq!(IdentityScheme::Isrc.as_str(), "isrc");
    assert!(IdentityScheme::RecordingMbid.is_mbid());
    assert_eq!(IdentitySubjectKind::Track.as_str(), "track");
    assert_eq!(IdentityProvenance::ProviderField.as_str(), "provider_field");
    assert_eq!(IdentityConfidence::Strong.as_str(), "strong");
}

#[test]
fn profile_scoped_pages_require_and_keep_profile_scope() {
    let jellyfin = crate::model::ObjectRef {
        provider: ProviderId::Jellyfin,
        kind: ObjectKind::Album,
        id: "0123456789abcdef0123456789abcdef".into(),
    };
    let mut album = MusicPage::new(jellyfin, "Album".into());
    album.release_details = Some(ReleaseDetails {
        musicbrainz_release_id: Some(RELEASE_MBID.into()),
        ..ReleaseDetails::default()
    });
    assert!(claims_from_page(&album, &subject_id(), "jellyfin", None, 1_000).is_empty());
    let profile_a = claims_from_page(
        &album,
        &subject_id(),
        "jellyfin",
        Some("server#user-a"),
        1_000,
    );
    assert!(
        profile_a
            .iter()
            .all(|claim| claim.profile_scope.as_deref() == Some("server#user-a"))
    );
    let left = IdentitySubject::from_page(&album, Some("server#user-a")).unwrap();
    let right = IdentitySubject::from_page(&album, Some("server#user-b")).unwrap();
    let assessment = assess(&left, &right);
    assert_eq!(assessment.release, IdentityMatch::Same);
    assert!(!assessment.link_created);
    assert_eq!(assessment.state, IdentityState::Confirmed);

    let opensubsonic = crate::model::ObjectRef {
        provider: ProviderId::OpenSubsonic,
        kind: ObjectKind::Track,
        id: "song-42".into(),
    };
    let mut track = MusicPage::new(opensubsonic, "Song".into());
    track.isrc = Some("US-ABC-24-00123".into());
    assert!(claims_from_page(&track, &subject_id(), "opensubsonic", None, 1_000).is_empty());
    let claims = claims_from_page(
        &track,
        &subject_id(),
        "opensubsonic",
        Some("server#user-a"),
        1_000,
    );
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].profile_scope.as_deref(), Some("server#user-a"));
}

#[test]
fn multiple_release_track_claims_do_not_make_recording_ambiguous() {
    let subject = subject_id();
    let claims = vec![
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::ReleaseTrackMbid,
            RELEASE_TRACK_MBID,
            "musicbrainz",
            IdentityProvenance::MusicBrainz,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::ReleaseTrackMbid,
            SECOND_RELEASE_TRACK_MBID,
            "musicbrainz",
            IdentityProvenance::MusicBrainz,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::ReleaseGroupMbid,
            RELEASE_GROUP_MBID,
            "musicbrainz",
            IdentityProvenance::MusicBrainz,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject,
            IdentityScheme::ReleaseGroupMbid,
            SECOND_RELEASE_GROUP_MBID,
            "musicbrainz",
            IdentityProvenance::MusicBrainz,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
    ];
    let recording = recording_identity(&claims);
    assert!(!recording.ambiguous);
    assert_eq!(recording.release_track_mbid, None);
    let release = release_identity(&claims);
    assert!(release.ambiguous);
    assert_eq!(release.release_group_mbid, None);
}

#[test]
fn release_identity_takes_profile_from_the_release_claim() {
    let subject = subject_id();
    let claims = vec![
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::Isrc,
            "USABC2400123",
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            Some("profile-a".into()),
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject,
            IdentityScheme::ReleaseMbid,
            RELEASE_MBID,
            "jellyfin",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            Some("profile-b".into()),
            1_000,
        )
        .unwrap(),
    ];
    let release = release_identity(&claims);
    assert_eq!(release.profile_scope.as_deref(), Some("profile-b"));
}

#[test]
fn recording_and_release_identity_surface_ambiguity() {
    let subject = subject_id();
    let claims = vec![
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::RecordingMbid,
            RECORDING_MBID,
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::RecordingMbid,
            SECOND_RECORDING_MBID,
            "yandex-music",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::Isrc,
            "USABC2400123",
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::Isrc,
            "US-ABC-24-00123",
            "yandex-music",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Strong,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
    ];
    let recording = recording_identity(&claims);
    assert!(recording.ambiguous);
    assert_eq!(recording.recording_mbid, None);
    assert_eq!(recording.isrc, vec!["USABC2400123".to_owned()]);

    let release_claims = vec![
        IdentityClaim::new(
            subject.clone(),
            IdentityScheme::ReleaseMbid,
            RELEASE_MBID,
            "spotify",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            Some("profile-a".into()),
            1_000,
        )
        .unwrap(),
        IdentityClaim::new(
            subject,
            IdentityScheme::ReleaseMbid,
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "yandex-music",
            IdentityProvenance::ProviderField,
            IdentityConfidence::Decisive,
            IdentityState::Candidate,
            None,
            1_000,
        )
        .unwrap(),
    ];
    let release = release_identity(&release_claims);
    assert!(release.ambiguous);
    assert_eq!(release.release_mbid, None);
    assert_eq!(release.profile_scope.as_deref(), Some("profile-a"));
}
