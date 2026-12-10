use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, TcpListener},
};

use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};

pub(super) const AUDIO: &[u8] =
    include_bytes!("../../../../app2/tests/torrent_acquisition_chain/one.flac");
pub(super) const SOURCE: &str = "fixture-tone";
const PIECE_SIZE: usize = 16_384;

pub(super) struct Fixture {
    pub peer: TcpListener,
    pub alternative: TcpListener,
    pub metainfo: Vec<u8>,
    pub info_hash: [u8; 20],
    pub magnet: String,
}

impl Fixture {
    pub fn new() -> Self {
        let peer = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let alternative = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let (metainfo, info_hash) = metainfo(None);
        let magnet = format!("magnet:?xt=urn:btih:{}", hex(&info_hash));
        Self {
            peer,
            alternative,
            metainfo,
            info_hash,
            magnet,
        }
    }

    pub fn peer_addr(&self) -> SocketAddr {
        self.peer.local_addr().unwrap()
    }

    pub fn manifest(&self, bytes: &[u8], magnet: Option<&str>) -> Value {
        json!({
            "schema": 1,
            "catalog_id": "owned-v2-test-fixture",
            "entries": [{
                "source_id": SOURCE,
                "title": "Fixture one",
                "artist": "Generated tones",
                "info_hash": hex(&self.info_hash),
                "metainfo_sha256": format!("{:x}", Sha256::digest(bytes)),
                "metainfo_file": "tone.torrent",
                "magnet": magnet,
                "peer": self.peer_addr().to_string(),
                "rights": {
                    "holder": "Mediadeka fixture author",
                    "reference": "owner:generated-sine-fixtures",
                    "download": true,
                    "redistribution": true,
                    "whole_torrent": true
                },
                "files": [{
                    "index": 0,
                    "bytes": AUDIO.len(),
                    "sha256": format!("{:x}", Sha256::digest(AUDIO)),
                    "version": "unknown"
                }]
            }]
        })
    }

    pub fn assert_no_peer_connections(&self) {
        listener_is_quiet(&self.peer);
        listener_is_quiet(&self.alternative);
    }
}

pub(super) fn receipt(manifest: &Value) -> (Vec<u8>, String) {
    let manifest = serde_json::to_vec(manifest).unwrap();
    let pin = format!("{:x}", Sha256::digest(&manifest));
    (manifest, pin)
}

pub(super) fn listener_is_quiet(listener: &TcpListener) {
    listener.set_nonblocking(true).unwrap();
    let error = listener
        .accept()
        .expect_err("unexpected loopback connection");
    assert_eq!(error.kind(), ErrorKind::WouldBlock);
}

pub(super) fn metainfo(announce: Option<&str>) -> (Vec<u8>, [u8; 20]) {
    let mut info = format!(
        "d6:lengthi{}e4:name9:tone.flac12:piece lengthi{PIECE_SIZE}e6:pieces{}:",
        AUDIO.len(),
        AUDIO.len().div_ceil(PIECE_SIZE) * 20
    )
    .into_bytes();
    for piece in AUDIO.chunks(PIECE_SIZE) {
        info.extend(Sha1::digest(piece));
    }
    info.extend_from_slice(b"7:privatei1ee");
    let identity = Sha1::digest(&info).into();
    let mut envelope = vec![b'd'];
    if let Some(url) = announce {
        envelope.extend_from_slice(format!("8:announce{}:{url}", url.len()).as_bytes());
    }
    envelope.extend_from_slice(b"4:info");
    envelope.extend(info);
    envelope.push(b'e');
    (envelope, identity)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
