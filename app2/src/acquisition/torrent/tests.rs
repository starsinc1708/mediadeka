use super::*;
use crate::acquisition::sources::SourceCatalog;
use serde_json::json;
use std::net::TcpListener;
use std::thread;

const PIECE: usize = 16384;

fn setup() -> (Vec<u8>, Vec<u8>, Vec<u8>, TcpListener, SourceCatalog) {
    let a = vec![3; PIECE / 2];
    let b: Vec<_> = (0..PIECE * 3).map(|i| (i % 251) as u8).collect();
    let mut payload = a.clone();
    payload.extend_from_slice(&b);
    let mut info = format!("d5:filesld6:lengthi{}e4:pathl6:a.flaceed6:lengthi{}e4:pathl6:b.flaceee4:name5:Album12:piece lengthi{PIECE}e6:pieces80:", a.len(), b.len()).into_bytes();
    for piece in payload.chunks(PIECE) {
        info.extend_from_slice(&Sha1::digest(piece));
    }
    info.extend_from_slice(b"7:privatei1ee");
    let hash = format!("{:x}", Sha1::digest(&info));
    let mut raw = b"d4:info".to_vec();
    raw.extend_from_slice(&info);
    raw.push(b'e');
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let doc = json!({"schema":1,"catalog_id":"fixture","entries":[{
        "source_id":"audio","title":"Generated audio","artist":"Test","info_hash":hash,
        "metainfo_sha256":format!("{:x}",Sha256::digest(&raw)),"metainfo_file":"audio.torrent",
        "peer":listener.local_addr().unwrap(),"rights":{"holder":"Test","reference":"test:owner",
            "download":true,"redistribution":true,"whole_torrent":true},
        "files":[{"index":1,"bytes":b.len(),"sha256":format!("{:x}",Sha256::digest(&b))}]
    }]});
    (
        raw,
        payload,
        b,
        listener,
        SourceCatalog::parse(&serde_json::to_vec(&doc).unwrap()).unwrap(),
    )
}

fn seed(listener: TcpListener, bytes: Vec<u8>, corrupt: bool) -> thread::JoinHandle<Vec<u32>> {
    thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut hello = [0; 68];
        peer.read_exact(&mut hello).unwrap();
        peer.write_all(&hello).unwrap();
        let mut interested = [0; 5];
        peer.read_exact(&mut interested).unwrap();
        assert_eq!(interested, [0, 0, 0, 1, 2]);
        peer.write_all(&[0, 0, 0, 1, 1]).unwrap();
        let mut ids = Vec::new();
        loop {
            let mut query = [0; 17];
            match peer.read_exact(&mut query) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => panic!("{e}"),
            }
            assert_eq!(query[..5], [0, 0, 0, 13, 6]);
            let id = u32::from_be_bytes(query[5..9].try_into().unwrap());
            let start =
                id as usize * PIECE + u32::from_be_bytes(query[9..13].try_into().unwrap()) as usize;
            let size = u32::from_be_bytes(query[13..17].try_into().unwrap());
            let mut packet = (size + 9).to_be_bytes().to_vec();
            packet.push(7);
            packet.extend_from_slice(&query[5..13]);
            packet.extend_from_slice(&bytes[start..start + size as usize]);
            if corrupt {
                *packet.last_mut().unwrap() ^= 1;
            }
            peer.write_all(&packet).unwrap();
            ids.push(id);
        }
        ids
    })
}

#[test]
fn selected_file_resumes_verified_pieces_without_materializing_its_neighbour() {
    let (meta, data, expected, listener, catalog) = setup();
    let source = catalog
        .approve(catalog.digest(), "audio", true, false)
        .unwrap();
    let magnet = format!("magnet:?xt=urn:btih:{}", source.info_hash());
    let manifest = TorrentManifest::admit(&source, &meta, Some(&magnet)).unwrap();
    assert_eq!(manifest.files()[1].relative_path, "Album/b.flac");
    assert_eq!(manifest.files()[1].index, 1);
    assert!(
        TorrentManifest::admit(
            &source,
            &meta,
            Some("magnet:?xt=urn:btih:ffffffffffffffffffffffffffffffffffffffff")
        )
        .is_err()
    );
    let pass1 = seed(listener.try_clone().unwrap(), data.clone(), false);
    let mut file = tempfile::tempfile().unwrap();
    let stop = AtomicBool::new(false);
    let result = manifest.download_file(&source, 1, &mut file, &stop, |done| {
        if done >= (PIECE + PIECE / 2) as u64 {
            stop.store(true, Ordering::Release);
        }
    });
    assert_eq!(result.unwrap_err(), CANCELLED);
    assert_eq!(pass1.join().unwrap(), [0, 1]);
    let pass2 = seed(listener, data, false);
    stop.store(false, Ordering::Release);
    manifest
        .download_file(&source, 1, &mut file, &stop, |_| {})
        .unwrap();
    assert_eq!(pass2.join().unwrap(), [0, 2, 3]);
    let mut copied = Vec::new();
    file.rewind().unwrap();
    file.read_to_end(&mut copied).unwrap();
    assert_eq!(copied, expected);
}

#[test]
fn invalid_piece_never_enters_stage_and_revocation_stops_before_connect() {
    let (meta, data, _, listener, catalog) = setup();
    let source = catalog
        .approve(catalog.digest(), "audio", true, false)
        .unwrap();
    let manifest = TorrentManifest::admit(&source, &meta, None).unwrap();
    let pass = seed(listener.try_clone().unwrap(), data, true);
    let mut file = tempfile::tempfile().unwrap();
    let cancel = AtomicBool::new(false);
    assert!(
        manifest
            .download_file(&source, 1, &mut file, &cancel, |_| {})
            .is_err()
    );
    assert_eq!(pass.join().unwrap(), [0]);
    assert_eq!(file.metadata().unwrap().len(), 0);
    let invalid_lease = manifest.download_file_checked(
        &source,
        1,
        &mut file,
        &cancel,
        || Err("lease no longer current".into()),
        |_| {},
    );
    assert_eq!(invalid_lease.unwrap_err(), "lease no longer current");
    catalog.revoke();
    assert!(
        manifest
            .download_file(&source, 1, &mut file, &cancel, |_| {})
            .is_err()
    );
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[cfg(all(target_os = "linux", feature = "bundled-torrent-worker"))]
#[test]
fn native_intake_requires_private_info_only_ipv4_and_bounded_total() {
    fn admitted(envelope: &[u8], peer: &str, private: bool, bytes: u64) -> TorrentManifest {
        let piece = 4 * 1024 * 1024;
        let pieces = vec![1; (bytes.div_ceil(piece) * 20) as usize];
        let mut info = format!(
            "d6:lengthi{bytes}e4:name10:audio.flac12:piece lengthi{piece}e6:pieces{}:",
            pieces.len()
        )
        .into_bytes();
        info.extend_from_slice(&pieces);
        if private {
            info.extend_from_slice(b"7:privatei1e");
        }
        info.push(b'e');
        let raw = [envelope, info.as_slice(), b"e"].concat();
        let data = json!({
            "schema":1,"catalog_id":"fixture","entries":[{
                "source_id":"audio","title":"Generated audio","artist":"Test",
                "info_hash":format!("{:x}", Sha1::digest(&info)),
                "metainfo_sha256":format!("{:x}", Sha256::digest(&raw)),
                "metainfo_file":"audio.torrent","peer":peer,
                "rights":{"holder":"Test","reference":"test:owner",
                    "download":true,"redistribution":true,"whole_torrent":true},
                "files":[{"index":0,"bytes":bytes,"sha256":"a".repeat(64)}]
            }]
        });
        let catalog = SourceCatalog::parse(&serde_json::to_vec(&data).unwrap()).unwrap();
        let source = catalog
            .approve(catalog.digest(), "audio", true, false)
            .unwrap();
        TorrentManifest::admit(&source, &raw, None).unwrap()
    }
    assert!(
        admitted(b"d4:info", "127.0.0.1:7777", true, 1)
            .check_bundled_policy()
            .is_ok()
    );
    for (envelope, peer, private, bytes) in [
        (
            b"d7:comment4:note4:info".as_slice(),
            "127.0.0.1:7777",
            true,
            1,
        ),
        (b"d4:info".as_slice(), "127.0.0.1:7777", false, 1),
        (b"d4:info".as_slice(), "[::1]:7777", true, 1),
        (
            b"d4:info".as_slice(),
            "127.0.0.1:7777",
            true,
            512 * 1024 * 1024 + 1,
        ),
    ] {
        assert!(
            admitted(envelope, peer, private, bytes)
                .check_bundled_policy()
                .is_err()
        );
    }
}
