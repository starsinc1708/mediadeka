use std::{fs, io::ErrorKind, net::TcpListener, path::Path};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::acquisition::{
    DeclaredReleaseQuality, ReleaseSelection, TorrentSearchHit, TorrentSearchQuery,
    accept_search_hit, install_catalog,
    preferences::QualityPreference,
    preflight_search_hit, preview,
    quality::selection::{KnownVersion, VersionPolicy},
    revoke_catalog, search_authorized_torrents,
};

use super::catalog;

const ALBUM: &str = "Authorized Studio Tones";

fn fixture(profile: &Path, track: Option<&str>) -> (TcpListener, TorrentSearchHit) {
    let source = tempfile::tempdir().unwrap();
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    peer.set_nonblocking(true).unwrap();
    let (manifest, _) = catalog(source.path(), &peer);
    let mut document: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let entry = &mut document["entries"][0];
    entry["album"] = json!(ALBUM);
    entry["year"] = json!(2024);
    entry["edition"] = json!("Studio original");
    entry["files"][0]["audio_format"] = json!("flac");
    entry["files"][0]["version"] = json!("clean");
    entry["files"][1]["audio_format"] = json!("aac");
    entry["files"][1]["version"] = json!("unknown");
    let bytes = serde_json::to_vec(&document).unwrap();
    fs::write(&manifest, &bytes).unwrap();
    let pin = format!("{:x}", Sha256::digest(&bytes));
    install_catalog(profile, &preview(&manifest).unwrap(), &pin).unwrap();
    let mut hits = search_authorized_torrents(
        profile,
        &TorrentSearchQuery {
            album: Some(ALBUM.into()),
            artist: Some("Mediadeka fixture".into()),
            track: track.map(str::to_owned),
            year: Some(2024),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    (peer, hits.pop().unwrap())
}

fn assert_no_transfer(profile: &Path, peer: &TcpListener) {
    assert!(!profile.join("torrent-acquisition/journal.sqlite3").exists());
    assert_eq!(peer.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn automatic_preflight_preserves_album_and_does_not_enqueue() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (peer, hit) = fixture(path, None);
    let preflight = |quality, version| {
        preflight_search_hit(path, &hit, ReleaseSelection::WholeRelease, version, quality).unwrap()
    };
    let choice = preflight(QualityPreference::Maximum, VersionPolicy::Any);
    let files = &choice.picker.preview.sources[0].files;
    assert_eq!(files.len(), 2);
    let recommended = choice.recommendation.unwrap();
    assert_eq!(recommended.file_indices, [0, 1]);
    assert_eq!(
        recommended.estimated_bytes,
        files.iter().map(|file| file.bytes).sum::<u64>()
    );
    assert_eq!(
        recommended.quality_evidence,
        DeclaredReleaseQuality::IncludesDeclaredLossy
    );
    assert!(!recommended.version_fallback);
    for (quality, version) in [
        (QualityPreference::Ask, VersionPolicy::Any),
        (QualityPreference::Lossless, VersionPolicy::Any),
        (
            QualityPreference::Maximum,
            VersionPolicy::Require(KnownVersion::Explicit),
        ),
    ] {
        assert!(preflight(quality, version).recommendation.is_none());
    }
    assert!(
        preflight(
            QualityPreference::Maximum,
            VersionPolicy::Prefer(KnownVersion::Explicit)
        )
        .recommendation
        .unwrap()
        .version_fallback
    );
    assert!(accept_search_hit(path, &hit, &recommended.file_indices, false).is_err());
    assert_no_transfer(path, &peer);

    revoke_catalog(path, &hit.catalog_pin).unwrap();
    assert!(
        preflight_search_hit(
            path,
            &hit,
            ReleaseSelection::WholeRelease,
            VersionPolicy::Any,
            QualityPreference::Maximum
        )
        .is_err()
    );
    assert!(accept_search_hit(path, &hit, &recommended.file_indices, true).is_err());
    assert_no_transfer(path, &peer);
}

#[test]
fn automatic_track_preflight_keeps_the_search_scope() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (peer, hit) = fixture(path, Some("Fixture two"));
    let preflight = preflight_search_hit(
        path,
        &hit,
        ReleaseSelection::Track,
        VersionPolicy::Any,
        QualityPreference::SpaceSaver,
    )
    .unwrap();
    let recommended = preflight.recommendation.unwrap();
    assert_eq!(recommended.file_indices, [1]);
    let [file] = preflight.picker.preview.sources[0].files.as_slice() else {
        panic!("track match must not widen to the album");
    };
    assert_eq!(file.index, 1);
    assert_eq!(file.version.as_deref(), Some("unknown"));
    assert_eq!(recommended.estimated_bytes, file.bytes);
    assert!(
        preflight_search_hit(
            path,
            &hit,
            ReleaseSelection::WholeRelease,
            VersionPolicy::Any,
            QualityPreference::Maximum
        )
        .unwrap()
        .recommendation
        .is_none()
    );
    assert!(accept_search_hit(path, &hit, &[0], true).is_err());
    assert!(accept_search_hit(path, &hit, &recommended.file_indices, false).is_err());
    assert_no_transfer(path, &peer);
}

#[cfg(not(any(
    all(target_os = "linux", feature = "bundled-torrent-worker"),
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
)))]
#[test]
#[ignore = "requires bundled libmpv for the authored FLAC; turn on only in an isolated legacy-peer stand"]
fn acquired_audio_reports_measured_codec_not_the_declared_format() {
    use super::{JobState, SECOND, playable, seed, snapshot, wait};

    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (peer, hit) = fixture(path, Some("Fixture two"));
    let preflight = preflight_search_hit(
        path,
        &hit,
        ReleaseSelection::Track,
        VersionPolicy::Any,
        QualityPreference::Maximum,
    )
    .unwrap();
    let recommended = preflight.recommendation.unwrap();
    let offered = &preflight.picker.preview.sources[0].files[0];
    assert_eq!(offered.index, 1);
    assert_eq!(offered.declared_format.unwrap().label(), "AAC");
    assert_eq!(offered.version.as_deref(), Some("unknown"));
    assert_no_transfer(path, &peer);

    let ids = accept_search_hit(path, &hit, &recommended.file_indices, true).unwrap();
    let [id] = ids.as_slice() else {
        panic!("one explicit selection should enqueue one file");
    };
    let queued = snapshot(path).unwrap();
    assert_eq!(queued.len(), 1);
    assert!(matches!(
        queued[0].state,
        JobState::Queued | JobState::Downloading
    ));
    assert!(queued[0].quality.is_none());
    let seed = seed(peer, false);
    wait(path, *id, JobState::Imported);
    seed.join().unwrap();

    let rows = snapshot(path).unwrap();
    assert_eq!(rows.len(), 1);
    let measured = rows[0].quality.as_ref().unwrap();
    assert_eq!(measured.codec, "flac");
    assert_eq!(measured.sample_rate_hz, 44_100);
    assert_eq!(measured.bit_depth, Some(16));
    assert_eq!(measured.version.as_deref(), Some("unknown"));
    assert_eq!(
        fs::read(playable(path, *id).unwrap().library_file().unwrap()).unwrap(),
        SECOND
    );
}
