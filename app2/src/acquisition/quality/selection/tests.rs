use super::*;

fn file(track: u8, index: u32, version: ContentVersion, audio: AudioEvidence) -> SelectionFile<u8> {
    SelectionFile {
        track,
        index,
        version,
        audio,
    }
}

fn source<'a>(id: &'a str, files: &'a [SelectionFile<u8>]) -> SelectionSource<'a, u8> {
    SelectionSource { id, files }
}

#[test]
fn discovery_never_turns_a_container_or_spectral_estimate_into_proof_of_origin() {
    assert_eq!(Encoding::from_decode("track.flac"), Encoding::Unknown);
    assert_eq!(Encoding::from_decode("pcm_mulaw"), Encoding::Lossy);
    assert_eq!(Encoding::from_decode("pcm_s24le"), Encoding::Lossless);
    assert_eq!(Encoding::from_decode("pcm_future"), Encoding::Unknown);
    let lossless = AudioEvidence::from_decode("flac", false);
    assert_eq!(lossless.format, FormatEvidence::Decoded(Encoding::Lossless));
    assert_eq!(lossless.origin, OriginClaim::Unverified);
    assert!(lossless.lossless_candidate());
    let suspected = AudioEvidence {
        origin: OriginClaim::HolderAttested,
        ..AudioEvidence::from_decode("flac", true)
    };
    assert_eq!(suspected.format.encoding(), Encoding::Lossless);
    assert_eq!(suspected.origin, OriginClaim::HolderAttested);
    assert!(suspected.suspected_lossy_source);
    assert!(!suspected.lossless_candidate());
    assert_eq!(
        ContentVersion::from_manifest(Some("explicit")),
        ContentVersion::Explicit
    );
    assert_eq!(
        ContentVersion::from_manifest(Some("clean")),
        ContentVersion::Clean
    );
    assert_eq!(ContentVersion::from_manifest(None), ContentVersion::Unknown);
    assert_eq!(
        ContentVersion::from_manifest(Some("Explicit.flac")),
        ContentVersion::Unknown
    );
}

#[test]
fn explicit_preference_precedes_quality_and_fallback_stays_visible() {
    let clean_flac = [file(
        1,
        0,
        ContentVersion::Clean,
        AudioEvidence::from_decode("flac", false),
    )];
    let unknown = [file(
        1,
        0,
        ContentVersion::Unknown,
        AudioEvidence::default(),
    )];
    let explicit_mp3 = [file(
        1,
        0,
        ContentVersion::Explicit,
        AudioEvidence::from_decode("mp3", false),
    )];
    let options = [
        source("clean", &clean_flac),
        source("unknown", &unknown),
        source("explicit", &explicit_mp3),
    ];
    let choices = rank_options(
        &options,
        SelectionTarget::Track(1),
        VersionPolicy::Prefer(KnownVersion::Explicit),
        QualityPolicy::PreferLossless,
    );
    assert_eq!(
        choices
            .iter()
            .map(|r| (r.source_id, r.version_fallback, r.quality_fallback))
            .collect::<Vec<_>>(),
        [
            ("explicit", false, true),
            ("unknown", true, true),
            ("clean", true, false)
        ]
    );
    assert!(
        rank_options(
            &options,
            SelectionTarget::Track(1),
            VersionPolicy::Require(KnownVersion::Explicit),
            QualityPolicy::RequireLossless
        )
        .is_empty()
    );
    let clean_only = rank_options(
        &options,
        SelectionTarget::Track(1),
        VersionPolicy::Require(KnownVersion::Clean),
        QualityPolicy::RequireLossless,
    );
    assert_eq!(clean_only.len(), 1);
    assert_eq!(clean_only[0].source_id, "clean");
}

#[test]
fn lossless_policy_prefers_positive_evidence_and_does_not_count_suspected_transcode() {
    let decoded = [file(
        49,
        7,
        ContentVersion::Unknown,
        AudioEvidence::from_decode("flac", false),
    )];
    let catalog = [file(
        49,
        3,
        ContentVersion::Unknown,
        AudioEvidence {
            format: FormatEvidence::ApprovedCatalog(Encoding::Lossless),
            origin: OriginClaim::HolderAttested,
            suspected_lossy_source: false,
        },
    )];
    let suspected = [file(
        49,
        0,
        ContentVersion::Unknown,
        AudioEvidence::from_decode("flac", true),
    )];
    let options = [
        source("decoded", &decoded),
        source("suspicious", &suspected),
        source("catalog", &catalog),
    ];
    let choices = rank_options(
        &options,
        SelectionTarget::Track(49),
        VersionPolicy::Any,
        QualityPolicy::RequireLossless,
    );
    assert_eq!(
        choices
            .iter()
            .map(|r| (r.source_id, r.file_indices.as_slice()))
            .collect::<Vec<_>>(),
        [("catalog", &[3][..]), ("decoded", &[7][..])]
    );
}

#[test]
fn album_requires_one_complete_source_preserves_requested_order_and_breaks_ties_stably() {
    let unknown = AudioEvidence::default();
    let lossless = AudioEvidence::from_decode("flac", false);
    let first_only = [file(1, 0, ContentVersion::Explicit, lossless)];
    let second_only = [file(2, 0, ContentVersion::Explicit, lossless)];
    let false_complete = [
        file(1, 0, ContentVersion::Explicit, lossless),
        file(2, 0, ContentVersion::Explicit, lossless),
    ];
    let mixed = [
        file(1, 7, ContentVersion::Explicit, lossless),
        file(2, 8, ContentVersion::Unknown, unknown),
        file(1, 3, ContentVersion::Explicit, lossless),
    ];
    let options = [
        source("first", &first_only),
        source("second", &second_only),
        source("impossible", &false_complete),
        source("zz", &mixed),
        source("aa", &mixed),
    ];
    let choices = rank_options(
        &options,
        SelectionTarget::Album(&[2, 1]),
        VersionPolicy::Prefer(KnownVersion::Explicit),
        QualityPolicy::PreferLossless,
    );
    assert_eq!(
        choices.iter().map(|r| r.source_id).collect::<Vec<_>>(),
        ["aa", "zz"]
    );
    assert_eq!(choices[0].file_indices, [8, 3]);
    assert!(choices[0].version_fallback && choices[0].quality_fallback);
    assert!(
        rank_options(
            &options,
            SelectionTarget::Album(&[2, 1]),
            VersionPolicy::Require(KnownVersion::Explicit),
            QualityPolicy::RequireLossless
        )
        .is_empty()
    );
    assert!(
        rank_options(
            &options,
            SelectionTarget::Album(&[1, 1]),
            VersionPolicy::Any,
            QualityPolicy::PreferLossless
        )
        .is_empty()
    );
}
