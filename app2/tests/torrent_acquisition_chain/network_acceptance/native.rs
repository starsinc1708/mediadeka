use std::{
    env, fs,
    io::{ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::AtomicBool,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    acquisition::{
        Action, JobState, TorrentSearchHit, accept_search_hit, command, digest, list_catalogs,
        load_catalog, playable, release_picker, search_authorized_torrents, snapshot,
        sources::{TestNetworkClient, save_network_catalog},
    },
    playback::{Playback, SoundSource, Status},
};

use super::{
    super::{FIRST, HASH, PIECE, SECOND, connection, wait, wait_idle},
    CatalogServer, ReleaseFixture, URL,
};

#[path = "native_resume.rs"]
mod native_resume;

#[path = "installed_debian.rs"]
mod installed_debian;

const HELPER: &str = "mediadeka-torrent-worker";

fn bundled_helper() -> std::path::PathBuf {
    env::current_exe().unwrap().with_file_name(HELPER)
}

fn approve_from_https(profile: &Path) -> (ReleaseFixture, TorrentSearchHit) {
    let stand = ReleaseFixture::new();
    let server = CatalogServer::start(vec![stand.body.clone(), stand.body.clone()]);
    let endpoint = save_network_catalog(profile, URL).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let stop = AtomicBool::new(false);
    let response = client
        .search(&stand.query, std::slice::from_ref(&endpoint), &stop)
        .unwrap();
    assert!(response.failures.is_empty());
    let [hit] = response.hits.as_slice() else {
        panic!("one authored match must arrive from the exact enrolled HTTPS catalog");
    };
    assert_eq!(hit.file_indices, [1]);
    assert!(list_catalogs(profile).unwrap().is_empty());
    stand.assert_idle();

    let peer = stand.peer.local_addr().unwrap();
    assert!(
        client
            .approve(profile, &endpoint, hit, peer, false, &stop)
            .is_err()
    );
    assert_eq!(server.requests(), 1);
    let saved = client
        .approve(profile, &endpoint, hit, peer, true, &stop)
        .unwrap();
    assert_eq!(server.requests(), 2);
    server.finish();

    assert_ne!(saved.pin, hit.catalog_pin);
    let catalog = load_catalog(profile, &saved.pin).unwrap();
    let [source] = catalog.sources.as_slice() else {
        panic!("only the reviewed release belongs in the saved catalog");
    };
    assert_eq!(source.id, hit.source_id);
    let found = search_authorized_torrents(profile, &stand.query).unwrap();
    let [selected] = found.as_slice() else {
        panic!("saved local catalog should yield the selected match");
    };
    assert_eq!(selected.catalog_pin, saved.pin);
    assert_eq!(selected.source_id, hit.source_id);
    assert_eq!(selected.file_indices, [1]);
    let picker = release_picker(profile, selected).unwrap();
    assert_eq!(picker.preview.sources[0].files.len(), 1);
    assert_eq!(picker.preview.sources[0].files[0].index, 1);
    assert!(accept_search_hit(profile, selected, &[0], true).is_err());
    assert!(accept_search_hit(profile, selected, &[1], false).is_err());
    assert!(!profile.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();
    (stand, selected.clone())
}

#[test]
#[ignore = "requires a trusted sibling libtorrent worker, native libmpv, and an isolated audio output"]
fn enrolled_https_reaches_libtorrent_import_and_native_playback_after_seed_shutdown() {
    assert_eq!(
        env::var("MEDIADEKA_ACCEPT_NATIVE_AUDIO").as_deref(),
        Ok("1"),
        "set MEDIADEKA_ACCEPT_NATIVE_AUDIO=1 only on an isolated audio stand"
    );
    assert!(bundled_helper().is_file(), "missing bundled helper");
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (stand, selected) = approve_from_https(path);
    let (worker, observed) = seed_libtorrent(stand.peer, SeedMode::Serve);
    let ids = accept_search_hit(path, &selected, &[1], true).unwrap();
    let [id] = ids.as_slice() else {
        panic!("exactly one job must be queued for the selected FLAC");
    };
    let peer_id = observed.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(peer_id.starts_with(b"-LT"), "expected libtorrent peer ID");
    wait(path, *id, JobState::Imported);
    worker.join().unwrap();
    wait_idle(path);
    let item = playable(path, *id).unwrap();
    let local = item.library_file().unwrap();
    let verified = fs::read(local).unwrap();
    assert_eq!(verified, SECOND);
    assert_ne!(verified, FIRST);
    assert_eq!(digest(&verified), digest(SECOND));
    let jobs = snapshot(path).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].received, SECOND.len() as u64);
    let quality = jobs[0].quality.as_ref().unwrap();
    assert_eq!(quality.codec, "flac");
    assert_eq!(quality.sample_rate_hz, 44_100);
    assert_eq!(quality.bit_depth, Some(16));

    let mut playback = Playback::new();
    playback.set_volume(0.0);
    playback.play(vec![item], 0);
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        playback.poll();
        if playback.status() == &Status::Playing
            && playback.position() > 0.2
            && playback.sound_source() == Some(&SoundSource::LocalFile)
        {
            break;
        }
        assert!(
            !matches!(playback.status(), Status::Failed(_)) && Instant::now() < deadline,
            "offline Playback did not advance after the peer closed: {:?}",
            playback.status()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "requires a trusted sibling libtorrent worker and a private loopback peer"]
fn cancelling_a_native_transfer_disconnects_and_does_not_import() {
    assert!(bundled_helper().is_file(), "missing bundled helper");
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (stand, selected) = approve_from_https(path);
    let (worker, observed) = seed_libtorrent(stand.peer, SeedMode::Hold);
    let ids = accept_search_hit(path, &selected, &[1], true).unwrap();
    assert_eq!(ids.len(), 1);
    let peer_id = observed.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(peer_id.starts_with(b"-LT"));
    command(path, ids[0], Action::Cancel).unwrap();
    wait(path, ids[0], JobState::Cancelled);
    worker.join().unwrap();
    wait_idle(path);
    assert!(playable(path, ids[0]).is_err());
    assert!(command(path, ids[0], Action::Resume).is_err());
    native_resume::assert_no_native_scratch(path);
}

#[test]
#[ignore = "run this exact test in a separate clean binary directory without the native helper"]
fn a_missing_bundled_helper_never_falls_back_to_the_legacy_peer() {
    assert!(
        !bundled_helper().exists(),
        "run the test binary from a separate disposable directory without its helper"
    );
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (stand, selected) = approve_from_https(path);
    if let Ok(ids) = accept_search_hit(path, &selected, &[1], true) {
        assert_eq!(ids.len(), 1);
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let jobs = snapshot(path).unwrap();
            let [job] = jobs.as_slice() else {
                panic!("expected exactly one authorized job");
            };
            assert_eq!(job.id, ids[0]);
            if job.state == JobState::Failed {
                break;
            }
            assert!(
                job.state != JobState::Imported && Instant::now() < deadline,
                "missing worker did not fail closed: {:?}",
                job.state
            );
            stand.assert_idle();
            thread::sleep(Duration::from_millis(20));
        }
        wait_idle(path);
        assert!(playable(path, ids[0]).is_err());
    }
    stand.assert_idle();
}

enum SeedMode {
    Serve,
    Hold,
}

fn seed_libtorrent(listener: TcpListener, mode: SeedMode) -> (JoinHandle<()>, Receiver<[u8; 20]>) {
    let (report, observed) = mpsc::channel();
    let worker = thread::spawn(move || {
        let stream = connection(&listener);
        serve(stream, mode, report).unwrap();
    });
    (worker, observed)
}

fn serve(mut stream: TcpStream, mode: SeedMode, report: Sender<[u8; 20]>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(8)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let payload = [FIRST, SECOND].concat();
    let mut hello = [0; 68];
    stream.read_exact(&mut hello)?;
    assert_eq!(&hello[..20], b"\x13BitTorrent protocol");
    assert_eq!(crate::acquisition::hex(&hello[28..48]), HASH);
    let peer_id: [u8; 20] = hello[48..].try_into().unwrap();
    hello[20..28].fill(0);
    hello[48..].copy_from_slice(b"-MD0001-localseed001");
    stream.write_all(&hello)?;
    stream.write_all(&[0, 0, 0, 2, 5, 0xf0])?;
    stream.write_all(&[0, 0, 0, 1, 1])?;
    let mut report = Some(report);
    loop {
        let mut size = [0; 4];
        if let Err(error) = stream.read_exact(&mut size) {
            if matches!(
                error.kind(),
                ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset
            ) {
                assert!(
                    report.is_none(),
                    "native peer disconnected before requesting data"
                );
                return Ok(());
            }
            return Err(error);
        }
        let size = u32::from_be_bytes(size) as usize;
        assert!(size <= 64 * 1024);
        if size == 0 {
            continue;
        }
        let mut msg = vec![0; size];
        stream.read_exact(&mut msg)?;
        assert_ne!(
            msg[0], 7,
            "the native download fixture must not receive uploads"
        );
        if msg[0] != 6 {
            continue;
        }
        assert_eq!(msg.len(), 13);
        if let Some(report) = report.take() {
            report.send(peer_id).unwrap();
        }
        let piece = u32::from_be_bytes(msg[1..5].try_into().unwrap()) as usize;
        let begin = u32::from_be_bytes(msg[5..9].try_into().unwrap()) as usize;
        let bytes = u32::from_be_bytes(msg[9..13].try_into().unwrap()) as usize;
        assert!(bytes > 0 && begin + bytes <= PIECE);
        let offset = piece * PIECE + begin;
        let block = &payload[offset..offset + bytes];
        if matches!(mode, SeedMode::Serve) {
            stream.write_all(&((9 + bytes) as u32).to_be_bytes())?;
            stream.write_all(&[7])?;
            stream.write_all(&msg[1..9])?;
            stream.write_all(block)?;
        }
    }
}
