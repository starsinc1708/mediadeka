use std::{
    env, fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use sha2::{Digest, Sha256};

use crate::playback::{Playback, SoundSource, Status};

use super::{JobState, accept, command, playable, preview, snapshot};

const FIRST: &[u8] = include_bytes!("one.flac");
const SECOND: &[u8] = include_bytes!("two.flac");
const TORRENT: &[u8] = include_bytes!("tones.torrent");
const HASH: &str = "d72db533f818e9c6a6e689f69430d453344342d0";
const PIECE: usize = 16384;
const PLAYBACK_JOB: &str = "MEDIADEKA_TEST_NATIVE_PLAYBACK_JOB";

pub(crate) fn catalog(dir: &Path, peer: &TcpListener) -> (std::path::PathBuf, String) {
    catalog_for(dir, peer, TORRENT, HASH, &[FIRST, SECOND])
}

fn author_album(endpoint: std::net::SocketAddr, destination: &Path) -> super::ExportedCatalog {
    let sender = tempfile::tempdir().unwrap();
    let album = sender.path().join("Generated tones");
    fs::create_dir(&album).unwrap();
    fs::write(album.join("one.flac"), FIRST).unwrap();
    let two = album.join("two.flac");
    fs::write(&two, SECOND).unwrap();
    let torrent = sender.path().join("original.torrent");
    fs::write(
        &torrent,
        [b"d7:comment7:fixture".as_slice(), &TORRENT[1..]].concat(),
    )
    .unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let export = |confirmed| {
        super::export_owned_catalog(
            &torrent,
            sender.path(),
            destination,
            endpoint,
            "Fixture author",
            confirmed,
            &stop,
        )
    };
    assert!(export(false).is_err());
    let mut forged = SECOND.to_vec();
    *forged.last_mut().unwrap() ^= 1;
    fs::write(&two, forged).unwrap();
    assert!(export(true).is_err());
    assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
    fs::write(&two, SECOND).unwrap();
    let exported = export(true).unwrap();
    sender.close().unwrap();
    exported
}

#[test]
fn owner_exports_a_searchable_release_for_a_clean_recipient_without_the_originals() {
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    peer.set_nonblocking(true).unwrap();
    let delivery = tempfile::tempdir().unwrap();
    let exported = author_album(peer.local_addr().unwrap(), delivery.path());
    assert_eq!(fs::read_dir(&exported.directory).unwrap().count(), 2);
    let manifest = exported.directory.join("catalog.json");
    let recipient = tempfile::tempdir().unwrap();
    let preview = preview(&manifest).unwrap();
    assert!(super::install_catalog(recipient.path(), &preview, &"1".repeat(64)).is_err());
    super::install_catalog(recipient.path(), &preview, &exported.pin).unwrap();
    let query = super::TorrentSearchQuery {
        artist: Some("Generated tones".into()),
        album: Some("Mediadeka loopback".into()),
        ..Default::default()
    };
    let hits = super::search_authorized_torrents(recipient.path(), &query).unwrap();
    let [hit] = hits.as_slice() else {
        panic!("one transferred release should match on the new profile");
    };
    assert_eq!(hit.file_indices, [0, 1]);
    assert_eq!(hit.size_bytes, (FIRST.len() + SECOND.len()) as u64);
    assert!(!recipient.path().join("torrent-acquisition").exists());
    assert_eq!(
        peer.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn catalog_for(
    dir: &Path,
    peer: &TcpListener,
    metainfo: &[u8],
    hash: &str,
    contents: &[&[u8]],
) -> (std::path::PathBuf, String) {
    fs::write(dir.join("tones.torrent"), metainfo).unwrap();
    let files: Vec<_> = contents
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let title = ["Fixture one", "Fixture two"][index];
            json!({"index": index, "title": title, "bytes": file.len(),
            "sha256": format!("{:x}", Sha256::digest(file)), "version": "unknown"})
        })
        .collect();
    let data = serde_json::to_vec(&json!({
        "schema": 1, "catalog_id": "test-tones",
        "entries": [{"source_id":"tones","title":"Generated tones","artist":"Mediadeka fixture",
            "info_hash": hash, "metainfo_sha256": format!("{:x}",Sha256::digest(metainfo)), "metainfo_file":"tones.torrent",
            "magnet":format!("magnet:?xt=urn:btih:{hash}"), "peer":peer.local_addr().unwrap().to_string(),
            "rights":{"holder":"Mediadeka fixture author","reference":"owner:generated-sine-fixtures",
                "download":true,"redistribution":true,"whole_torrent":true},"files":files}]
    })).unwrap();
    let pin = format!("{:x}", Sha256::digest(&data));
    let path = dir.join("catalog.json");
    fs::write(&path, data).unwrap();
    (path, pin)
}

fn serve(
    mut stream: TcpStream,
    payload: &[u8],
    hash: &str,
    corrupt: bool,
    mut respond: impl FnMut(usize, &mut TcpStream) -> bool,
) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut hello = [0; 68];
    stream.read_exact(&mut hello)?;
    assert_eq!(&hello[..20], b"\x13BitTorrent protocol");
    assert_eq!(super::hex(&hello[28..48]), hash);
    hello[20..28].fill(0);
    hello[48..].copy_from_slice(b"-MD0001-localseed001");
    stream.write_all(&hello)?;
    let pieces = payload.len().div_ceil(PIECE);
    let mut bitfield = vec![0_u8; pieces.div_ceil(8)];
    for index in 0..pieces {
        bitfield[index / 8] |= 0x80 >> (index % 8);
    }
    stream.write_all(&(bitfield.len() as u32 + 1).to_be_bytes())?;
    stream.write_all(&[5])?;
    stream.write_all(&bitfield)?;
    let mut interested = false;
    loop {
        let mut frame = [0; 17];
        if let Err(error) = stream.read_exact(&mut frame[..4]) {
            if matches!(
                error.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
            ) {
                return Ok(());
            }
            return Err(error);
        }
        let length = u32::from_be_bytes(frame[..4].try_into().unwrap()) as usize;
        if length == 0 {
            continue;
        }
        assert!(length <= 65536);
        stream.read_exact(&mut frame[4..5])?;
        match (frame[4], length) {
            (2, 1) => {
                interested = true;
                stream.write_all(&[0, 0, 0, 1, 1])?;
                continue;
            }
            (3, 1) => {
                interested = false;
                continue;
            }
            (4, 5) | (5, _) | (8, 13) => {
                stream.read_exact(&mut vec![0; length - 1])?;
                continue;
            }
            (6, 13) => assert!(interested),
            other => panic!("unexpected seed frame {other:?}"),
        }
        stream.read_exact(&mut frame[5..])?;
        let piece = u32::from_be_bytes(frame[5..9].try_into().unwrap()) as usize;
        let begin = u32::from_be_bytes(frame[9..13].try_into().unwrap()) as usize;
        let count = u32::from_be_bytes(frame[13..17].try_into().unwrap());
        assert!(count != 0 && begin + count as usize <= PIECE);
        let at = piece * PIECE + begin;
        if !respond(piece, &mut stream) {
            return Ok(());
        }
        let mut block = payload[at..at + count as usize].to_vec();
        if corrupt {
            block[0] ^= 1;
        }
        stream.write_all(&(count + 9).to_be_bytes())?;
        stream.write_all(&[7])?;
        stream.write_all(&frame[5..13])?;
        stream.write_all(&block)?;
    }
}

pub(crate) fn seed(listener: TcpListener, corrupt: bool) -> thread::JoinHandle<()> {
    seed_files(listener, corrupt, 1)
}

fn seed_files(listener: TcpListener, corrupt: bool, files: usize) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let payload = [FIRST, SECOND].concat();
        for _ in 0..files {
            serve(connection(&listener), &payload, HASH, corrupt, |_, _| true).unwrap();
        }
    })
}

fn connection(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        match listener.accept() {
            Ok((stream, addr)) => {
                assert!(addr.ip().is_loopback());
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < until, "no connection to the owned seed");
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("fixture seed: {error}"),
        }
    }
}

fn wait(profile: &Path, id: i64, target: JobState) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let row = snapshot(profile)
            .unwrap()
            .into_iter()
            .find(|job| job.id == id)
            .unwrap();
        if row.state == target {
            return;
        }
        assert!(
            row.state != JobState::Failed && Instant::now() < until,
            "expected {target:?}, got {:?}: {:?}",
            row.state,
            row.failure
        );
        thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn denies_unreviewed_input_and_keeps_corrupt_bytes_out_of_library() {
    let profile = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (path, pin) = catalog(sources.path(), &listener);
    let release = preview(&path).unwrap();
    assert!(accept(profile.path(), &release, "tones", &pin, &[1], false).is_err());
    assert!(
        accept(
            profile.path(),
            &release,
            "tones",
            &"0".repeat(64),
            &[1],
            true
        )
        .is_err()
    );
    assert!(accept(profile.path(), &release, "tones", &pin, &[9], true).is_err());
    assert!(snapshot(profile.path()).unwrap().is_empty());
    let seed = seed(listener, true);
    let id = accept(profile.path(), &release, "tones", &pin, &[1], true).unwrap()[0];
    wait(profile.path(), id, JobState::Failed);
    seed.join().unwrap();
    assert!(playable(profile.path(), id).is_err());
    command(profile.path(), id, super::Action::Cancel).unwrap();
    wait(profile.path(), id, JobState::Cancelled);
}

#[test]
#[ignore = "requires the bundled libmpv beside the test executable"]
fn authorized_torrent_imports_selected_original_once_and_plays_after_seed_shutdown() {
    complete_transfer(false);
}

#[test]
#[ignore = "requires bundled libmpv and a native audio output"]
fn authorized_torrent_native_playback_advances_with_seed_offline() {
    assert_eq!(
        std::env::var("MEDIADEKA_ACCEPT_NATIVE_AUDIO").as_deref(),
        Ok("1"),
        "set MEDIADEKA_ACCEPT_NATIVE_AUDIO=1 on the isolated native audio stand"
    );
    complete_transfer(true);
}

pub(super) fn verify_native_playback(profile: &Path, id: i64) {
    const TEST: &str = "acquisition::acceptance::native_playback_from_imported_fixture";
    let output = Command::new(env::current_exe().unwrap())
        .args(["--ignored", "--exact", TEST, "--test-threads=1"])
        .env(crate::profile::OVERRIDE, profile)
        .env(PLAYBACK_JOB, id.to_string())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "subprocess of the isolated native playback acceptance"]
fn native_playback_from_imported_fixture() {
    assert_eq!(
        env::var("MEDIADEKA_ACCEPT_NATIVE_AUDIO").as_deref(),
        Ok("1")
    );
    let profile = env::var_os(crate::profile::OVERRIDE).unwrap();
    let id = env::var(PLAYBACK_JOB).unwrap().parse().unwrap();
    let item = playable(Path::new(&profile), id).unwrap();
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

fn complete_transfer(native_playback: bool) {
    let profile = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (path, pin) = catalog(sources.path(), &listener);
    let release = preview(&path).unwrap();
    let peer = seed(listener, false);
    let ids = accept(profile.path(), &release, "tones", &pin, &[1], true).unwrap();
    assert_eq!(ids.len(), 1);
    let id = ids[0];
    wait(profile.path(), id, JobState::Imported);
    peer.join().unwrap();
    let item = playable(profile.path(), id).unwrap();
    let local = item.library_file().unwrap();
    assert_eq!(fs::read(local).unwrap(), SECOND);
    assert!(item.is_playable());
    assert_eq!(
        accept(profile.path(), &release, "tones", &pin, &[1], true).unwrap(),
        ids
    );
    let jobs = snapshot(profile.path()).unwrap();
    assert_eq!(jobs.len(), 1);
    let quality = jobs[0].quality.as_ref().expect("verified audio metadata");
    assert_eq!(quality.codec, "flac");
    assert_eq!(quality.sample_rate_hz, 44_100);
    assert_eq!(quality.bit_depth, Some(16));
    assert!(playable(profile.path(), id).unwrap().same_recording(&item));
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let audio = crate::playback::validate_acquired_audio(
        Path::new(local),
        &profile.path().join("offline-check.pcm"),
        Duration::from_millis(2800),
        &stopped,
    )
    .unwrap();
    assert_eq!(audio.codec, "flac");
    if native_playback {
        verify_native_playback(profile.path(), id);
    }
}
#[test]
fn paused_job_stays_paused_on_reopen_until_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (path, pin) = catalog(source.path(), &listener);
    let release = preview(&path).unwrap();
    let id = accept(dir.path(), &release, "tones", &pin, &[1], true).unwrap()[0];
    let deadline = Instant::now() + Duration::from_secs(8);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    Instant::now() < deadline,
                    "worker did not contact the owned seed"
                );
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("fixture: {error}"),
        }
    };
    command(dir.path(), id, super::Action::Pause).unwrap();
    drop(stream);
    wait(dir.path(), id, JobState::Paused);
    super::kick(dir.path()).unwrap();
    assert_eq!(
        super::jobs::JobStore::open(dir.path())
            .unwrap()
            .get(id)
            .unwrap()
            .state,
        JobState::Paused
    );
    assert!(playable(dir.path(), id).is_err());
    command(dir.path(), id, super::Action::Cancel).unwrap();
    wait(dir.path(), id, JobState::Cancelled);
    assert!(command(dir.path(), id, super::Action::Resume).is_err());
}

#[test]
fn polling_retries_recovery_after_the_previous_runner_releases_its_lease() {
    let profile = tempfile::tempdir().unwrap();
    let store = super::JobStore::open(profile.path()).unwrap();
    let invalid_receipt = b"unreadable receipt fixture";
    let id = store
        .enqueue_approved(
            [6; 20],
            super::digest(invalid_receipt),
            &[(0, 100)],
            invalid_receipt,
            &[],
        )
        .unwrap()[0];
    let lease = store.claim(id).unwrap();
    snapshot(profile.path()).unwrap();
    wait_idle(profile.path());
    assert_eq!(store.get(id).unwrap().state, JobState::Downloading);
    drop(lease);
    assert_eq!(
        snapshot(profile.path()).unwrap()[0].state,
        JobState::Downloading
    );
    wait(profile.path(), id, JobState::Failed);
    wait_idle(profile.path());
}

#[test]
#[ignore = "requires bundled libmpv for verification of both FLACs"]
fn authorized_torrent_imports_full_album_once() {
    let profile = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (path, pin) = catalog(sources.path(), &listener);
    let local = preview(&path).unwrap();
    super::install_catalog(profile.path(), &local, &pin).unwrap();
    fs::remove_dir_all(sources.path()).unwrap();
    let release = super::load_catalog(profile.path(), &pin).unwrap();
    let selection: Vec<_> = release.sources[0]
        .files
        .iter()
        .map(|file| file.index)
        .collect();
    assert_eq!(selection, [0, 1]);
    let seed = seed_files(listener, false, 2);
    let ids = accept(profile.path(), &release, "tones", &pin, &selection, true).unwrap();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    for &id in &ids {
        wait(profile.path(), id, JobState::Imported);
    }
    seed.join().unwrap();
    for (&id, bytes) in ids.iter().zip([FIRST, SECOND]) {
        let item = playable(profile.path(), id).unwrap();
        assert_eq!(fs::read(item.library_file().unwrap()).unwrap(), bytes);
        let row = snapshot(profile.path())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id)
            .unwrap();
        assert_eq!(row.received, bytes.len() as u64);
        assert_eq!(row.received, row.bytes);
        assert_eq!(row.quality.unwrap().codec, "flac");
    }
    assert_eq!(
        accept(profile.path(), &release, "tones", &pin, &[1, 0], true).unwrap(),
        [ids[1], ids[0]]
    );
    assert_eq!(snapshot(profile.path()).unwrap().len(), 2);
    let library = crate::storage::Store::open(profile.path()).unwrap();
    let first = playable(profile.path(), ids[0]).unwrap();
    let crate::playlist::PlaylistKey::Local(collection) = first.playlist else {
        panic!("acquired album is not a local collection");
    };
    assert!(library.delete_local_playlist(collection).unwrap());
    super::kick(profile.path()).unwrap();
    wait_idle(profile.path());
    assert!(ids.iter().all(|&id| playable(profile.path(), id).is_err()));
    assert_eq!(
        accept(profile.path(), &release, "tones", &pin, &[1], true).unwrap(),
        [ids[1]]
    );
    wait(profile.path(), ids[1], JobState::Imported);
    assert!(playable(profile.path(), ids[0]).is_err());
    let restored = playable(profile.path(), ids[1]).unwrap();
    assert_eq!(fs::read(restored.library_file().unwrap()).unwrap(), SECOND);
    let crate::playlist::PlaylistKey::Local(collection) = restored.playlist else {
        panic!("restored track is not in the local library");
    };
    assert_eq!(
        library
            .local_playlist(collection)
            .unwrap()
            .unwrap()
            .tracks
            .len(),
        1
    );
}

fn wait_idle(profile: &Path) {
    let dir = profile.canonicalize().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while super::active().lock().unwrap().contains_key(&dir) {
        assert!(
            Instant::now() < deadline,
            "test profile worker stayed active"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn padded_fixture() -> (Vec<u8>, Vec<u8>, String) {
    assert_eq!(&SECOND[..8], b"fLaC\0\0\0\x22");
    let mut audio = SECOND[..42].to_vec();
    audio.extend([1, 0x20, 0, 0]);
    audio.resize(audio.len() + (2 << 20), 0);
    audio.extend_from_slice(&SECOND[42..]);
    let pieces: Vec<_> = audio.chunks(PIECE).flat_map(sha1::Sha1::digest).collect();
    let mut info = format!(
        "d6:lengthi{}e4:name10:tones.flac12:piece lengthi{PIECE}e6:pieces{}:",
        audio.len(),
        pieces.len()
    )
    .into_bytes();
    info.extend(pieces);
    info.extend(b"7:privatei1ee");
    let hash = format!("{:x}", sha1::Sha1::digest(&info));
    (audio, [b"d4:info", &info[..], b"e"].concat(), hash)
}

fn wait_checkpoint(profile: &Path, id: i64, bytes: u64) {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let row = snapshot(profile)
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap();
        assert!(row.received <= bytes && bytes < row.bytes);
        if row.received == bytes && row.state == JobState::Downloading {
            return;
        }
        assert!(
            !matches!(row.state, JobState::Failed | JobState::Cancelled) && Instant::now() < until,
            "expected checkpoint {bytes}, got {} {:?}",
            row.received,
            row.state
        );
        thread::sleep(Duration::from_millis(15));
    }
}

fn wait_for_disconnect(stream: &mut TcpStream) {
    stream
        .set_read_timeout(Some(Duration::from_secs(25)))
        .unwrap();
    match stream.read(&mut [0]) {
        Ok(0) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ) => {}
        other => panic!(
            "fixture expected the paused or cancelled worker to close its socket, got {other:?}"
        ),
    }
}

#[test]
fn checkpointed_flac_resumes_in_a_fresh_process_and_cancels_without_import() {
    const CHILD: &str = "MEDIADEKA_TEST_TORRENT_CHECKPOINT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let profile = std::env::current_dir().unwrap();
        assert_eq!(
            fs::read(profile.join("owned-checkpoint-stand")).unwrap(),
            b"private-test"
        );
        let jobs = snapshot(&profile).unwrap();
        assert_eq!(jobs.len(), 1);
        let job = &jobs[0];
        assert_eq!((job.state, job.received), (JobState::Paused, 1 << 20));
        command(&profile, job.id, super::Action::Resume).unwrap();
        wait_checkpoint(&profile, job.id, 2 << 20);
        command(&profile, job.id, super::Action::Cancel).unwrap();
        wait(&profile, job.id, JobState::Cancelled);
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    fs::write(
        profile.path().join("owned-checkpoint-stand"),
        b"private-test",
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (payload, torrent, hash) = padded_fixture();
    let (path, pin) = catalog_for(sources.path(), &listener, &torrent, &hash, &[&payload]);
    let release = preview(&path).unwrap();
    let (disconnected, signal) = std::sync::mpsc::channel();
    let seed = thread::spawn(move || {
        for (first, last) in [(0, 64), (64, 128)] {
            let mut next = first;
            serve(
                connection(&listener),
                &payload,
                &hash,
                false,
                |piece, stream| {
                    assert_eq!(
                        piece, next,
                        "worker requested an unexpected or already verified piece"
                    );
                    next += 1;
                    if piece == last {
                        wait_for_disconnect(stream);
                        return false;
                    }
                    true
                },
            )
            .unwrap();
            assert!((last..=last + 1).contains(&next));
            disconnected.send(()).unwrap();
        }
    });
    let id = accept(profile.path(), &release, "tones", &pin, &[0], true).unwrap()[0];
    wait_checkpoint(profile.path(), id, 1 << 20);
    command(profile.path(), id, super::Action::Pause).unwrap();
    signal.recv_timeout(Duration::from_secs(30)).unwrap();
    wait_idle(profile.path());
    let test = thread::current().name().unwrap().to_owned();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env(CHILD, "1")
        .current_dir(profile.path())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "restart child: {:?} {}",
        child.stdout,
        String::from_utf8_lossy(&child.stderr)
    );
    signal.recv_timeout(Duration::from_secs(30)).unwrap();
    seed.join().unwrap();
    let job = super::jobs::JobStore::open(profile.path())
        .unwrap()
        .get(id)
        .unwrap();
    assert_eq!((job.state, job.received_bytes), (JobState::Cancelled, 0));
    assert!(job.published.is_none());
    assert!(playable(profile.path(), id).is_err());
    assert!(command(profile.path(), id, super::Action::Resume).is_err());
}

fn second_track_search_fixture(
    profile: &Path,
    sources: &Path,
    listener: &TcpListener,
) -> super::TorrentSearchHit {
    let (manifest, pin) = catalog(sources, listener);
    super::install_catalog(profile, &preview(&manifest).unwrap(), &pin).unwrap();
    let candidates = super::search_authorized_torrents(
        profile,
        &super::TorrentSearchQuery {
            artist: Some("Mediadeka fixture".into()),
            track: Some("Fixture two".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let [hit] = candidates.as_slice() else {
        panic!("one saved source should match the authored track");
    };
    assert_eq!(hit.catalog_pin, pin);
    assert_eq!(hit.source_id, "tones");
    assert_eq!(hit.file_indices, [1]);
    hit.clone()
}

#[test]
fn search_hit_cannot_enqueue_without_exact_registered_selection_and_consent() {
    let profile = tempfile::tempdir().unwrap();
    let another = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let dir = profile.path();
    let hit = second_track_search_fixture(dir, sources.path(), &listener);
    let selected = super::preview_search_hit(dir, &hit).unwrap();
    assert_eq!(selected.catalog_digest, hit.catalog_pin);
    let [source] = selected.sources.as_slice() else {
        panic!("one exact reviewed source should be available");
    };
    assert_eq!(source.id, hit.source_id);
    assert_eq!(
        source
            .files
            .iter()
            .map(|file| file.index)
            .collect::<Vec<_>>(),
        [1]
    );
    assert!(super::accept_search_hit(dir, &hit, &[1], false).is_err());
    for invalid in [&[][..], &[0], &[1, 1], &[0, 1], &[256]] {
        assert!(super::accept_search_hit(dir, &hit, invalid, true).is_err());
    }
    assert!(super::preview_search_hit(another.path(), &hit).is_err());
    assert!(super::accept_search_hit(another.path(), &hit, &[1], true).is_err());
    let mut invalid = hit.clone();
    invalid.catalog_pin = "0".repeat(64);
    assert!(super::preview_search_hit(dir, &invalid).is_err());
    invalid.catalog_pin = hit.catalog_pin.clone();
    invalid.source_id = "missing".into();
    assert!(super::preview_search_hit(dir, &invalid).is_err());
    invalid.source_id = hit.source_id.clone();
    invalid.file_indices = vec![1, 2];
    assert!(super::preview_search_hit(dir, &invalid).is_err());
    super::revoke_catalog(dir, &hit.catalog_pin).unwrap();
    assert!(super::preview_search_hit(dir, &hit).is_err());
    assert!(super::accept_search_hit(dir, &hit, &[1], true).is_err());
    assert!(!dir.join("torrent-acquisition/journal.sqlite3").exists());
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}

#[test]
#[ignore = "requires bundled libmpv for native verification of the selected FLAC"]
fn confirmed_search_hit_imports_only_the_selected_flac() {
    let profile = tempfile::tempdir().unwrap();
    let sources = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let hit = second_track_search_fixture(profile.path(), sources.path(), &listener);
    fs::remove_dir_all(sources.path()).unwrap();
    let output = super::preview_search_hit(profile.path(), &hit).unwrap();
    assert_eq!(output.sources[0].files.len(), 1);
    let peer = seed(listener, false);
    let ids = super::accept_search_hit(profile.path(), &hit, &[1], true).unwrap();
    assert_eq!(ids.len(), 1);
    wait(profile.path(), ids[0], JobState::Imported);
    peer.join().unwrap();
    let job = super::jobs::JobStore::open(profile.path())
        .unwrap()
        .get(ids[0])
        .unwrap();
    assert_eq!(job.file_index, 1);
    let local = playable(profile.path(), ids[0]).unwrap();
    assert_eq!(fs::read(local.library_file().unwrap()).unwrap(), SECOND);
    assert_eq!(snapshot(profile.path()).unwrap().len(), 1);
}

#[path = "network_acceptance.rs"]
mod network_acceptance;

#[path = "acceptance/discography.rs"]
mod discography;

#[path = "acceptance/smart_selection.rs"]
mod smart_selection;

#[path = "acceptance/offline_collection.rs"]
mod offline_collection;
