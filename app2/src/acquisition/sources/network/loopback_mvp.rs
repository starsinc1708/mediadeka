use std::{
    fs,
    net::SocketAddr,
    sync::OnceLock,
    time::{Duration, Instant},
};

use librqbit::{ListenerOptions, Session, SessionOptions};

use super::{list_open_downloads, queue_open_magnet};
use crate::storage::Store;

static PEER: OnceLock<(SocketAddr, String)> = OnceLock::new();

pub(super) fn peer() -> Option<SocketAddr> {
    PEER.get().map(|(addr, _)| *addr)
}

pub(super) fn permits(magnet: &str) -> bool {
    PEER.get()
        .is_some_and(|(addr, expected)| addr.ip().is_loopback() && expected == magnet)
}

pub(super) fn options() -> SessionOptions {
    SessionOptions {
        dht: None,
        disable_trackers: true,
        disable_local_service_discovery: true,
        ipv4_only: true,
        listen: Some(ListenerOptions {
            listen_addr: ([127, 0, 0, 1], 0).into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn audio() -> Vec<u8> {
    let len = 5 * 48_000 * 2u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(96_000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    for i in 0..len / 2 {
        let phase = i as f32 * std::f32::consts::TAU / 120.0;
        wav.extend(((phase.sin() * 2000.0) as i16).to_le_bytes());
    }
    wav
}

#[test]
#[ignore = "isolated process, disposable MEDIADEKA_PROFILE_DIR and libmpv"]
fn local_magnet_imports_one_verified_file() {
    let root = Store::profile_directory().unwrap();
    assert!(root.is_absolute() && !root.join("mediadeka.sqlite3").exists());
    assert!(std::env::var_os("MEDIADEKA_DOWNLOAD_DIR").is_none());
    let seed_dir = tempfile::tempdir().unwrap();
    let source = seed_dir.path().join("MVP.wav");
    let bytes = audio();
    fs::write(&source, &bytes).unwrap();
    let runtime = crate::runtime::async_handle().unwrap();
    let (session, torrent, handle) = runtime.block_on(async {
        let session = Session::new_with_opts(seed_dir.path().into(), options())
            .await
            .unwrap();
        let (torrent, handle) = session
            .create_and_serve_torrent(&source, Default::default())
            .await
            .unwrap();
        handle.wait_until_completed().await.unwrap();
        (session, torrent, handle)
    });
    let addr = session.listen_addr().unwrap();
    assert!(addr.ip().is_loopback());
    let magnet = torrent.as_magnet().to_string();
    PEER.set((addr, magnet.clone())).unwrap();
    let started = Instant::now();
    let queued = queue_open_magnet(&magnet).unwrap();
    let item = loop {
        let item = list_open_downloads()
            .unwrap()
            .into_iter()
            .find(|item| item.id == queued.id)
            .unwrap();
        if item.imported {
            break item;
        }
        assert!(
            started.elapsed() < Duration::from_secs(40) && item.state != "failed",
            "{item:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let store = Store::open_default().unwrap();
    let receipts = store
        .import_receipts(&item.id, item.manifest_revision)
        .unwrap();
    assert_eq!(receipts.len(), 1);
    let receipt = &receipts[0];
    assert!(receipt.verified());
    assert!(receipt.path.starts_with(root.join("downloads")));
    assert_eq!(fs::read(&receipt.path).unwrap(), bytes);
    assert!(
        store
            .local_library_track(receipt.path.to_str().unwrap())
            .unwrap()
            .is_some()
    );
    assert!(handle.stats().finished);
    eprintln!(
        "loopback: {} bytes, verified local file, {:?}",
        bytes.len(),
        started.elapsed()
    );
}
