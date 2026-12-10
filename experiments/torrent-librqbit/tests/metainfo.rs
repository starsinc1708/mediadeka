use mediadeka_rqbit_offline_pilot::{OfflinePlan, PlannedFile, review};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;

const ONE: &[u8] = include_bytes!("../../../app2/tests/torrent_acquisition_chain/one.flac");
const TWO: &[u8] = include_bytes!("../../../app2/tests/torrent_acquisition_chain/two.flac");
const FIXTURE: &[u8] =
    include_bytes!("../../../app2/tests/torrent_acquisition_chain/tones.torrent");
const HASH: &str = "d72db533f818e9c6a6e689f69430d453344342d0";

fn manifest(outer: &[u8], peer: SocketAddr) -> (Vec<u8>, String) {
    let tracks: Vec<_> = [ONE, TWO]
        .into_iter()
        .enumerate()
        .map(|(index, bytes)| {
            json!({
                "index": index,
                "bytes": bytes.len(),
                "sha256": format!("{:x}", Sha256::digest(bytes)),
                "version": "unknown"
            })
        })
        .collect();
    let catalog = serde_json::to_vec(&json!({
        "schema": 1,
        "catalog_id": "tones",
        "entries": [{
            "source_id": "album",
            "title": "Original generated tones",
            "artist": "Mediadeka fixture",
            "info_hash": HASH,
            "metainfo_sha256": format!("{:x}", Sha256::digest(outer)),
            "metainfo_file": "tones.torrent",
            "magnet": format!("magnet:?xt=urn:btih:{HASH}"),
            "peer": peer,
            "rights": {"holder": "Fixture author", "reference": "owner:generated-sine-fixtures",
                "download": true, "redistribution": true, "whole_torrent": true},
            "files": tracks
        }]
    }))
    .unwrap();
    let trust = format!("{:x}", Sha256::digest(&catalog));
    (catalog, trust)
}

#[test]
fn pinned_librqbit_preserves_owned_album_and_selection() {
    let peer = "127.0.0.1:49160".parse().unwrap();
    let (catalog, trust) = manifest(FIXTURE, peer);
    let picker = |files: &[usize]| review(&catalog, FIXTURE, &trust, "album", files, peer, true);
    let first = PlannedFile {
        index: 0,
        bytes: ONE.len() as u64,
    };
    let second = PlannedFile {
        index: 1,
        bytes: TWO.len() as u64,
    };
    assert_eq!(
        picker(&[1, 0]).unwrap(),
        OfflinePlan {
            peer,
            files: vec![second, first]
        }
    );
    assert_eq!(picker(&[1]).unwrap().files[0].bytes, TWO.len() as u64);
    assert!(picker(&[]).is_err());
    assert!(picker(&[1, 1]).is_err());
    assert!(picker(&[2]).is_err());
}

#[test]
fn pilot_refuses_even_approved_extra_metainfo_fields() {
    let peer = "127.0.0.1:49160".parse().unwrap();
    let extra = [b"d7:comment7:fixture", &FIXTURE[1..]].concat();
    let (catalog, trust) = manifest(&extra, peer);
    assert!(
        review(&catalog, &extra, &trust, "album", &[0], peer, true)
            .unwrap_err()
            .contains("info-only metainfo envelope")
    );
}
