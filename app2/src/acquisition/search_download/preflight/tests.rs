use super::*;
use crate::acquisition::{
    quality::selection::KnownVersion,
    sources::DeclaredAudioFormat::{Flac, Mp3},
};

fn reviewed_release() -> PreviewSource {
    PreviewSource {
        id: "authorized-fixture".into(),
        label: "Fixture".into(),
        artist: "Example artist".into(),
        album: Some("Fixture".into()),
        edition: None,
        year: None,
        authority: "Source evidence".into(),
        allows_participation: true,
        files: vec![
            PreviewFile {
                index: 3,
                name: "Fixture track".into(),
                bytes: 42,
                version: Some("explicit".into()),
                declared_format: Some(Flac),
            },
            PreviewFile {
                index: 1,
                name: "Fixture track".into(),
                bytes: 13,
                version: Some("clean".into()),
                declared_format: Some(Mp3),
            },
        ],
    }
}

#[test]
fn track_policy_chooses_metadata_only_version_and_quality_or_waits_for_the_user() {
    use DeclaredReleaseQuality::*;
    use KnownVersion::*;
    use QualityPreference::*;
    use VersionPolicy::*;
    let mut source = reviewed_release();
    assert!(recommend_release(&source, ReleaseSelection::Track, Any, Maximum).is_none());
    source.files.truncate(1);
    let recommend =
        |version, quality| recommend_release(&source, ReleaseSelection::Track, version, quality);
    assert_eq!(recommend(Any, Ask), None);
    assert_eq!(
        recommend(Any, Maximum),
        Some(ReleaseRecommendation {
            file_indices: vec![3],
            estimated_bytes: 42,
            version_fallback: false,
            quality_evidence: AllDeclaredLossless
        })
    );
    assert_eq!(recommend(Require(Clean), Lossless), None);
    assert!(recommend(Prefer(Clean), Lossless).unwrap().version_fallback);
    assert_eq!(
        recommend(Prefer(Explicit), SpaceSaver)
            .unwrap()
            .file_indices,
        [3]
    );
}

#[test]
fn whole_release_uses_all_offered_files_or_none_and_does_not_infer_missing_format() {
    use DeclaredReleaseQuality::*;
    use KnownVersion::*;
    use QualityPreference::*;
    use VersionPolicy::*;
    let mut source = reviewed_release();
    source.files[1].name = "Second track".into();
    assert!(recommend_release(&source, ReleaseSelection::Track, Any, Maximum).is_none());
    source.files[1].declared_format = None;
    let recommend = |version, quality| {
        recommend_release(&source, ReleaseSelection::WholeRelease, version, quality)
    };
    assert_eq!(recommend(Any, Lossless), None);
    assert_eq!(recommend(Require(Explicit), Maximum), None);
    assert_eq!(
        recommend(Prefer(Explicit), SpaceSaver),
        Some(ReleaseRecommendation {
            file_indices: vec![1, 3],
            estimated_bytes: 55,
            version_fallback: true,
            quality_evidence: FormatUnreported
        })
    );
    source.files[1].index = 3;
    assert!(recommend_release(&source, ReleaseSelection::WholeRelease, Any, Maximum).is_none());
    source.allows_participation = false;
    assert!(recommend_release(&source, ReleaseSelection::WholeRelease, Any, Maximum).is_none());
}
