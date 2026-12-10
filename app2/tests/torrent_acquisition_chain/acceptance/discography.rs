use std::io::ErrorKind;

use serde_json::Value;
use sha1::{Digest, Sha1};

use super::{FIRST, PIECE, SECOND, fs, json};
use crate::acquisition::{
    ReleaseAvailability, TorrentSearchQuery, accept_search_hit, install_catalog, preview,
    release_picker, search_authorized_torrents, snapshot,
};

struct ReleaseFile<'a> {
    path: &'a [&'a str],
    title: &'a str,
    bytes: &'a [u8],
    version: &'a str,
}

fn tagged(bytes: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    assert_eq!(old.len(), new.len());
    let mut audio = bytes.to_vec();
    let at = audio
        .windows(old.len())
        .position(|part| part == old)
        .unwrap();
    audio[at..at + new.len()].copy_from_slice(new);
    audio
}

fn bencoded_text(raw: &mut Vec<u8>, value: &str) {
    raw.extend_from_slice(format!("{}:", value.len()).as_bytes());
    raw.extend_from_slice(value.as_bytes());
}

struct Release<'a> {
    id: &'a str,
    title: &'a str,
    edition: &'a str,
    year: u16,
    files: &'a [ReleaseFile<'a>],
}

impl Release<'_> {
    fn catalog_entry(&self, dir: &std::path::Path, peer: &super::TcpListener) -> (Value, String) {
        let mut payload = Vec::new();
        let mut info = b"d5:filesl".to_vec();
        let mut evidence = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            info.extend_from_slice(format!("d6:lengthi{}e4:pathl", file.bytes.len()).as_bytes());
            for part in file.path {
                bencoded_text(&mut info, part);
            }
            info.extend_from_slice(b"ee");
            payload.extend_from_slice(file.bytes);
            evidence.push(json!({
                "index": index,
                "title": file.title,
                "bytes": file.bytes.len(),
                "sha256": format!("{:x}", super::Sha256::digest(file.bytes)),
                "version": file.version,
                "audio_format": "flac",
            }));
        }
        info.extend_from_slice(b"e4:name");
        bencoded_text(&mut info, self.id);
        let pieces = payload.len().div_ceil(PIECE) * 20;
        info.extend_from_slice(format!("12:piece lengthi{PIECE}e6:pieces{pieces}:").as_bytes());
        for piece in payload.chunks(PIECE) {
            info.extend_from_slice(&Sha1::digest(piece));
        }
        info.extend_from_slice(b"7:privatei1ee");
        let hash = format!("{:x}", Sha1::digest(&info));
        let raw = [b"d4:info", info.as_slice(), b"e"].concat();
        let metainfo = format!("{}.torrent", self.id);
        fs::write(dir.join(&metainfo), &raw).unwrap();
        evidence.reverse();
        (
            json!({
                "source_id": self.id,
                "title": self.title,
                "artist": "Mediadeka fixture",
                "album": self.title,
                "year": self.year,
                "edition": self.edition,
                "info_hash": hash,
                "metainfo_sha256": format!("{:x}", super::Sha256::digest(&raw)),
                "metainfo_file": metainfo,
                "peer": peer.local_addr().unwrap(),
                "rights": {"holder":"Fixture author","reference":"owner:generated-sine-fixtures",
                    "download":true,"redistribution":true,"whole_torrent":true},
                "files": evidence,
            }),
            hash,
        )
    }
}

struct Discography {
    profile: tempfile::TempDir,
    studio_peer: super::TcpListener,
    live_peer: super::TcpListener,
    studio_hash: String,
    encore: Vec<u8>,
}

impl Discography {
    fn new() -> Self {
        let profile = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();
        let studio_peer = super::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_peer = super::TcpListener::bind("127.0.0.1:0").unwrap();
        studio_peer.set_nonblocking(true).unwrap();
        live_peer.set_nonblocking(true).unwrap();
        let encore = tagged(SECOND, b"Fixture two", b"Fixture alt");
        let (studio, studio_hash) = Release {
            id: "studio-disc-set",
            title: "Synthetic Disc Set",
            edition: "Studio original",
            year: 2024,
            files: &[
                ReleaseFile {
                    path: &["Disc 1", "01 Theme.flac"],
                    title: "Same Theme",
                    bytes: FIRST,
                    version: "clean",
                },
                ReleaseFile {
                    path: &["Disc 2", "01 Theme.flac"],
                    title: "Same Theme",
                    bytes: SECOND,
                    version: "explicit",
                },
                ReleaseFile {
                    path: &["Disc 2", "02 Encore.flac"],
                    title: "Encore",
                    bytes: &encore,
                    version: "unknown",
                },
            ],
        }
        .catalog_entry(package.path(), &studio_peer);
        let (live, _) = Release {
            id: "live-single",
            title: "Synthetic Live Set",
            edition: "Live session",
            year: 2025,
            files: &[ReleaseFile {
                path: &["01 Theme live.flac"],
                title: "Same Theme",
                bytes: FIRST,
                version: "unknown",
            }],
        }
        .catalog_entry(package.path(), &live_peer);
        let bytes = serde_json::to_vec(&json!({
            "schema": 1,
            "catalog_id": "fixture-discography",
            "entries": [live, studio],
        }))
        .unwrap();
        let path = package.path().join("catalog.json");
        fs::write(&path, &bytes).unwrap();
        let pin = format!("{:x}", super::Sha256::digest(&bytes));
        install_catalog(profile.path(), &preview(&path).unwrap(), &pin).unwrap();
        Self {
            profile,
            studio_peer,
            live_peer,
            studio_hash,
            encore,
        }
    }

    fn studio(&self, track: Option<&str>) -> crate::acquisition::TorrentSearchHit {
        let hits = search_authorized_torrents(
            self.profile.path(),
            &TorrentSearchQuery {
                artist: Some("Mediadeka fixture".into()),
                album: Some("Synthetic Disc Set".into()),
                edition: Some("Studio original".into()),
                year: Some(2024),
                track: track.map(str::to_owned),
            },
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        hits.into_iter().next().unwrap()
    }
}

#[test]
fn discography_keeps_versions_on_separate_discs_and_releases() {
    let stand = Discography::new();
    let profile = stand.profile.path();
    assert_eq!(stand.studio_hash.len(), 40);
    assert_ne!(stand.encore, SECOND);
    let hits = search_authorized_torrents(
        profile,
        &TorrentSearchQuery {
            artist: Some("Mediadeka fixture".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .any(|hit| hit.source_id == "live-single" && hit.file_indices == [0])
    );
    let album = stand.studio(None);
    let picker = release_picker(profile, &album).unwrap();
    assert_eq!(picker.availability, ReleaseAvailability::NotChecked);
    assert_eq!(picker.edition.as_deref(), Some("Studio original"));
    let files = &picker.preview.sources[0].files;
    assert_eq!(
        files.iter().map(|file| file.index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(files[0].name, files[1].name);
    assert_eq!(files[0].version.as_deref(), Some("clean"));
    assert_eq!(files[1].version.as_deref(), Some("explicit"));
    assert_eq!(files[2].name, "Encore");
    assert!(files.iter().all(|file| {
        file.declared_format
            .is_some_and(|format| format.label() == "FLAC")
    }));

    let track = stand.studio(Some("Same Theme"));
    let picker = release_picker(profile, &track).unwrap();
    assert_eq!(
        picker.preview.sources[0]
            .files
            .iter()
            .map(|file| file.index)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    assert!(accept_search_hit(profile, &track, &[2], true).is_err());
    assert!(accept_search_hit(profile, &track, &[1], false).is_err());
    assert!(snapshot(profile).unwrap().is_empty());
    assert_eq!(
        stand.studio_peer.accept().unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    assert_eq!(
        stand.live_peer.accept().unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
}

#[cfg(not(all(target_os = "linux", feature = "bundled-torrent-worker")))]
#[test]
#[ignore = "requires libmpv for native audio verification; this peer fixture is scoped to the legacy transport"]
fn discography_imports_selected_disc_track_then_album_without_duplication() {
    use super::{JobState, connection, playable, serve, thread, wait};

    let stand = Discography::new();
    let track = stand.studio(Some("Same Theme"));
    let album = stand.studio(None);
    let profile = stand.profile.path();
    let studio_peer = stand.studio_peer.try_clone().unwrap();
    let studio_hash = stand.studio_hash.clone();
    let encore = &stand.encore;
    let live_peer = &stand.live_peer;
    let payload = [FIRST, SECOND, encore.as_slice()].concat();
    let seed = thread::spawn(move || {
        for _ in 0..3 {
            serve(
                connection(&studio_peer),
                &payload,
                &studio_hash,
                false,
                |_, _| true,
            )
            .unwrap();
        }
    });
    let selected = accept_search_hit(profile, &track, &[1], true).unwrap();
    assert_eq!(selected.len(), 1);
    wait(profile, selected[0], JobState::Imported);
    assert_eq!(snapshot(profile).unwrap().len(), 1);
    assert_eq!(
        fs::read(
            playable(profile, selected[0])
                .unwrap()
                .library_file()
                .unwrap()
        )
        .unwrap(),
        SECOND
    );
    let album_jobs = accept_search_hit(profile, &album, &[0, 1, 2], true).unwrap();
    assert_eq!(album_jobs.len(), 3);
    assert_eq!(album_jobs[1], selected[0]);
    for &id in &album_jobs {
        wait(profile, id, JobState::Imported);
    }
    seed.join().unwrap();
    assert_eq!(
        live_peer.accept().unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    drop(stand.studio_peer);
    drop(stand.live_peer);
    let rows = snapshot(profile).unwrap();
    assert_eq!(rows.len(), 3);
    let database = crate::storage::Store::open(profile).unwrap();
    assert_eq!(database.local_library_tracks().unwrap().len(), 3);
    for ((id, bytes), version) in album_jobs
        .iter()
        .zip([FIRST, SECOND, encore.as_slice()])
        .zip(["clean", "explicit", "unknown"])
    {
        let row = rows.iter().find(|row| row.id == *id).unwrap();
        assert_eq!(row.received, bytes.len() as u64);
        let quality = row.quality.as_ref().unwrap();
        assert_eq!(quality.codec, "flac");
        assert_eq!(quality.version.as_deref(), Some(version));
        assert_eq!(
            fs::read(playable(profile, *id).unwrap().library_file().unwrap()).unwrap(),
            bytes
        );
    }
}
