use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use super::{ReviewedMagnet, resolve};
use librqbit_bencode::{BencodeValue, ByteBuf};
use librqbit_core::Id20;
use librqbit_peer_protocol::{
    Handshake, MY_EXTENDED_UT_METADATA, Message,
    extended::{
        ExtendedMessage, PeerExtendedMessageIds,
        ut_metadata::{UtMetadata, UtMetadataData},
    },
};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};

const AUDIO: &[u8] = include_bytes!("../../../app2/tests/torrent_acquisition_chain/one.flac");
const CHUNK: usize = 16_384;

struct Owned {
    metainfo: Vec<u8>,
    info: Vec<u8>,
    hash: Id20,
    magnet: String,
    catalog: Value,
    peer: SocketAddr,
}

impl Owned {
    fn new(peer: SocketAddr) -> Self {
        let mut info = format!(
            "d6:lengthi{}e4:name9:tone.flac12:piece lengthi{CHUNK}e6:pieces20:",
            AUDIO.len()
        )
        .into_bytes();
        info.extend(Sha1::digest(AUDIO));
        info.extend_from_slice(b"7:privatei1e6:source16384:");
        info.extend(std::iter::repeat_n(b't', CHUNK));
        info.push(b'e');
        let hash = Id20::new(Sha1::digest(&info).into());
        let magnet = format!("magnet:?xt=urn:btih:{}", hash.as_string());
        let metainfo = [b"d4:info".as_slice(), &info, b"e"].concat();
        let catalog = json!({
            "schema": 1,
            "catalog_id": "magnet-pilot-owned-audio",
            "entries": [{
                "source_id": "tones",
                "artist": "Synthetic audio",
                "title": "Authored test tone",
                "info_hash": hash.as_string(),
                "metainfo_sha256": format!("{:x}", Sha256::digest(&metainfo)),
                "metainfo_file": "tone.torrent",
                "magnet": magnet,
                "peer": peer.to_string(),
                "rights": {"holder":"Fixture author", "reference":"owner:generated-sine-fixtures", "download":true, "redistribution":true, "whole_torrent":true},
                "files": [{"index":0,"bytes":AUDIO.len(),"sha256":format!("{:x}",Sha256::digest(AUDIO))}]
            }]
        });
        Self {
            metainfo,
            info,
            hash,
            magnet,
            catalog,
            peer,
        }
    }

    fn receipt(&self) -> (Vec<u8>, String) {
        let bytes = serde_json::to_vec(&self.catalog).unwrap();
        let pin = format!("{:x}", Sha256::digest(&bytes));
        (bytes, pin)
    }

    fn request<'a>(&'a self, catalog: &'a [u8], trusted_pin: &'a str) -> ReviewedMagnet<'a> {
        ReviewedMagnet {
            catalog,
            trusted_pin,
            source_id: "tones",
            magnet: &self.magnet,
            files: &[0],
            peer: self.peer,
            consent: true,
        }
    }
}

fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").unwrap()
}

fn empty(listener: &TcpListener) {
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn next_frame(socket: &mut TcpStream) -> Vec<u8> {
    let mut prefix = [0; 4];
    socket.read_exact(&mut prefix).unwrap();
    let length = u32::from_be_bytes(prefix) as usize;
    assert!(length <= 512);
    let mut frame = prefix.to_vec();
    frame.resize(length + 4, 0);
    socket.read_exact(&mut frame[4..]).unwrap();
    frame
}

fn write_message(socket: &mut TcpStream, message: Message<'_>, negotiated: PeerExtendedMessageIds) {
    let mut frame = vec![0; CHUNK + 512];
    let size = message.serialize(&mut frame, &|| negotiated).unwrap();
    socket.write_all(&frame[..size]).unwrap();
}

fn serve(
    listener: TcpListener,
    hash: Id20,
    info: Vec<u8>,
    announced: Option<u32>,
) -> thread::JoinHandle<()> {
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let limit = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < limit => {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("expected one owned test peer: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut hello = [0; 68];
        socket.read_exact(&mut hello).unwrap();
        let (request, _) = Handshake::deserialize(&hello).unwrap();
        assert_eq!(request.info_hash, hash);
        assert!(request.supports_extended());
        let encoded = Handshake::new(hash, Id20::new([2; 20])).serialize_unchecked_len(&mut hello);
        socket.write_all(&hello[..encoded]).unwrap();
        let first = next_frame(&mut socket);
        let (Message::Extended(ExtendedMessage::Handshake(handshake)), _) =
            Message::deserialize(&first, &[]).unwrap()
        else {
            panic!("expected metadata-only hello")
        };
        assert_eq!(handshake.m.ut_metadata, Some(MY_EXTENDED_UT_METADATA));
        assert_eq!(handshake.m.ut_pex, None);
        assert!(handshake.p.is_none() && handshake.metadata_size.is_none());
        let testing = PeerExtendedMessageIds {
            ut_metadata: Some(MY_EXTENDED_UT_METADATA),
            ut_pex: None,
        };
        let extensions = BencodeValue::Dict(
            [(
                ByteBuf(b"ut_metadata"),
                BencodeValue::Integer(i64::from(MY_EXTENDED_UT_METADATA)),
            )]
            .into(),
        );
        let metadata_size =
            BencodeValue::Integer(i64::from(announced.unwrap_or(info.len() as u32)));
        let hello = BencodeValue::Dict(
            [
                (ByteBuf(b"m"), extensions),
                (ByteBuf(b"metadata_size"), metadata_size),
            ]
            .into(),
        );
        write_message(
            &mut socket,
            Message::Extended(ExtendedMessage::Dyn(0, hello)),
            testing,
        );
        if announced.is_none() {
            for (piece, payload) in info.chunks(CHUNK).enumerate() {
                let request = next_frame(&mut socket);
                assert!(matches!(
                    Message::deserialize(&request, &[]).unwrap().0,
                    Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Request(index)))
                    if index as usize == piece
                ));
                write_message(
                    &mut socket,
                    Message::Extended(ExtendedMessage::UtMetadata(UtMetadata::Data(
                        UtMetadataData::from_bytes(piece as u32, info.len() as u32, payload.into()),
                    ))),
                    handshake.m,
                );
            }
        }
        let mut unexpected = [0; 1];
        assert_eq!(
            socket.read(&mut unexpected).unwrap(),
            0,
            "metadata-only client must close without an audio payload request"
        );
        empty(&listener);
    })
}

#[test]
fn one_owned_peer_resolves_bounded_metadata_without_downloading_audio() {
    let peer = listener();
    let alternative = listener();
    let source = Owned::new(peer.local_addr().unwrap());
    assert!(source.info.len() > CHUNK);
    let (catalog, pin) = source.receipt();
    let seed = serve(peer, source.hash, source.info.clone(), None);
    let result = resolve(&source.request(&catalog, &pin), || true).unwrap();
    assert_eq!(result.envelope, source.metainfo);
    assert_eq!(result.plan.peer, source.peer);
    assert_eq!(
        (result.plan.files[0].index, result.plan.files[0].bytes),
        (0, AUDIO.len() as u64)
    );
    seed.join().unwrap();
    empty(&alternative);
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "requires the isolated RFC 5737 lab prepared by run-isolated-peer.py"]
fn one_owned_non_loopback_peer_resolves_bounded_metadata_without_download_or_fallback() {
    use std::{fs, net::Ipv4Addr};

    use super::{
        authorization::{PeerScope, authorize},
        resolve_one_peer,
    };

    assert_eq!(
        std::env::var("MEDIADEKA_OWNED_METADATA_NAMESPACE").as_deref(),
        Ok("rfc5737-v1")
    );
    let routes = fs::read_to_string("/proc/net/route").unwrap();
    assert!(routes.lines().skip(1).all(|row| {
        row.split_whitespace()
            .next()
            .is_none_or(|iface| iface == "lo")
    }));
    let peer = TcpListener::bind((Ipv4Addr::new(192, 0, 2, 21), 0)).unwrap();
    let endpoint = peer.local_addr().unwrap();
    let alternate_port = TcpListener::bind((Ipv4Addr::new(192, 0, 2, 21), 0)).unwrap();
    let alternate_ip = TcpListener::bind((Ipv4Addr::new(192, 0, 2, 22), endpoint.port())).unwrap();
    let source = Owned::new(endpoint);
    let (catalog, pin) = source.receipt();

    let mut request = source.request(&catalog, &pin);
    request.consent = false;
    assert!(authorize(&request, PeerScope::IsolatedFixture, &|| true).is_err());
    request.consent = true;
    request.peer = alternate_port.local_addr().unwrap();
    assert!(authorize(&request, PeerScope::IsolatedFixture, &|| true).is_err());
    request.peer = alternate_ip.local_addr().unwrap();
    assert!(authorize(&request, PeerScope::IsolatedFixture, &|| true).is_err());
    request.peer = endpoint;
    assert!(authorize(&request, PeerScope::External, &|| true).is_err());
    assert!(resolve(&request, || true).is_err());
    empty(&peer);
    empty(&alternate_port);
    empty(&alternate_ip);

    let authorization = authorize(&request, PeerScope::IsolatedFixture, &|| true).unwrap();
    let seed = serve(peer, source.hash, source.info.clone(), None);
    let resolved = resolve_one_peer(authorization, || true).unwrap();
    assert_eq!(resolved.envelope, source.metainfo);
    assert_eq!(resolved.plan.peer, endpoint);
    assert_eq!(
        (resolved.plan.files[0].index, resolved.plan.files[0].bytes),
        (0, AUDIO.len() as u64)
    );
    seed.join().unwrap();
    empty(&alternate_port);
    empty(&alternate_ip);
}

#[test]
fn external_authorization_is_exact_and_offline() {
    use super::authorize_external;

    let endpoint: SocketAddr = "1.1.1.1:49152".parse().unwrap();
    let mut source = Owned::new(endpoint);
    let (catalog, pin) = source.receipt();
    let mut request = source.request(&catalog, &pin);
    let token = authorize_external(&request, || true).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(SocketAddr::V4(token.endpoint()), endpoint);
    assert_eq!(token.info_hash(), source.hash.as_string());
    assert_eq!(
        token.envelope_sha256(),
        format!("{:x}", Sha256::digest(&source.metainfo))
    );
    assert_eq!(token.files(), [0]);
    assert!(token.check_current(|| false).is_err());
    assert!(resolve(&request, || true).is_err());

    request.peer.set_port(endpoint.port() + 1);
    assert!(authorize_external(&request, || true).is_err());
    request.peer = endpoint;
    request.consent = false;
    assert!(authorize_external(&request, || true).is_err());
    request.consent = true;
    request.trusted_pin = "wrong";
    assert!(authorize_external(&request, || true).is_err());
    request.trusted_pin = &pin;
    let dynamic = format!("{}&tr=https://fixture.invalid/announce", source.magnet);
    request.magnet = &dynamic;
    assert!(authorize_external(&request, || true).is_err());
    request.magnet = &source.magnet;
    request.files = &[0, 0];
    assert!(authorize_external(&request, || true).is_err());
    request.files = &[0];
    assert!(authorize_external(&request, || false).is_err());

    source.catalog["entries"][0]["rights"]["expires_unix"] = json!(1);
    let (expired, expired_pin) = source.receipt();
    assert!(authorize_external(&source.request(&expired, &expired_pin), || true).is_err());

    for addr in [
        "1.1.1.1:0",
        "1.1.1.1:443",
        "127.0.0.1:6881",
        "10.0.0.1:6881",
        "100.64.0.1:6881",
        "169.254.169.254:6881",
        "192.0.2.21:6881",
        "192.31.196.1:6881",
        "198.18.0.1:6881",
        "198.51.100.1:6881",
        "224.1.1.1:6881",
        "[::ffff:1.1.1.1]:6881",
    ] {
        let source = Owned::new(addr.parse().unwrap());
        let (catalog, pin) = source.receipt();
        assert!(
            authorize_external(&source.request(&catalog, &pin), || true).is_err(),
            "{addr}"
        );
    }
}

#[test]
fn incomplete_or_mismatched_admission_never_connects() {
    let peer = listener();
    let alternative = listener();
    let other = alternative.local_addr().unwrap();
    let mut source = Owned::new(peer.local_addr().unwrap());
    let (catalog, pin) = source.receipt();
    let mut request = source.request(&catalog, &pin);
    request.consent = false;
    assert!(resolve(&request, || true).is_err());
    request.consent = true;
    request.peer = other;
    assert!(resolve(&request, || true).is_err());
    request.peer = source.peer;
    request.trusted_pin = "wrong";
    assert!(resolve(&request, || true).is_err());
    request.trusted_pin = &pin;
    request.magnet = "magnet:?xt=urn:btih:0000000000000000000000000000000000000000";
    assert!(resolve(&request, || true).is_err());
    request.magnet = &source.magnet;
    request.files = &[1];
    assert!(resolve(&request, || true).is_err());
    request.files = &[0];
    assert!(resolve(&request, || false).is_err());
    source.catalog["entries"][0]["rights"]["expires_unix"] = json!(1);
    let (expired, expired_pin) = source.receipt();
    assert!(resolve(&source.request(&expired, &expired_pin), || true).is_err());
    empty(&peer);
    empty(&alternative);
}

#[test]
fn same_infohash_with_different_outer_pin_fails_without_fallback() {
    let peer = listener();
    let alternative = listener();
    let mut source = Owned::new(peer.local_addr().unwrap());
    source.catalog["entries"][0]["metainfo_sha256"] = json!("0".repeat(64));
    let (catalog, pin) = source.receipt();
    let seed = serve(peer, source.hash, source.info.clone(), None);
    let error = resolve(&source.request(&catalog, &pin), || true).unwrap_err();
    assert!(error.contains("metainfo bytes do not match"), "{error}");
    seed.join().unwrap();
    empty(&alternative);
}

#[test]
fn matching_envelope_sha256_does_not_replace_pinned_v1_infohash() {
    let peer = listener();
    let mut source = Owned::new(peer.local_addr().unwrap());
    let other_hash = Id20::new([0xab; 20]);
    source.magnet = format!("magnet:?xt=urn:btih:{}", other_hash.as_string());
    source.catalog["entries"][0]["magnet"] = json!(source.magnet);
    source.catalog["entries"][0]["info_hash"] = json!(other_hash.as_string());
    let (catalog, pin) = source.receipt();
    let seed = serve(peer, other_hash, source.info.clone(), None);
    let error = resolve(&source.request(&catalog, &pin), || true).unwrap_err();
    assert!(error.contains("infohash"), "{error}");
    seed.join().unwrap();
}

#[test]
fn oversized_metadata_offer_never_requests_a_block() {
    let peer = listener();
    let source = Owned::new(peer.local_addr().unwrap());
    let (catalog, pin) = source.receipt();
    let seed = serve(peer, source.hash, Vec::new(), Some(256 * 1024 + 1));
    let error = resolve(&source.request(&catalog, &pin), || true).unwrap_err();
    assert!(error.contains("announced metadata size"), "{error}");
    seed.join().unwrap();
}

#[test]
fn revocation_and_deadline_close_an_active_metadata_exchange() {
    for revoke in [true, false] {
        let peer = listener();
        let source = Owned::new(peer.local_addr().unwrap());
        let (catalog, pin) = source.receipt();
        let revoked = Arc::new(AtomicBool::new(false));
        let remote_revoked = Arc::clone(&revoked);
        let seed = thread::spawn(move || {
            let (mut socket, _) = peer.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut hello = [0; 68];
            socket.read_exact(&mut hello).unwrap();
            if revoke {
                remote_revoked.store(true, Ordering::Release);
            }
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        });
        let start = Instant::now();
        let error = resolve(&source.request(&catalog, &pin), || {
            !revoked.load(Ordering::Acquire)
        })
        .unwrap_err();
        assert!(
            error.contains(if revoke {
                "cancelled or revoked"
            } else {
                "deadline elapsed"
            }),
            "{error}"
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        seed.join().unwrap();
    }
}
