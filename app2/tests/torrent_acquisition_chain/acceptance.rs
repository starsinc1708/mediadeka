use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use sha2::{Digest, Sha256};

use super::{JobState, accept, command, playable, preview, snapshot};

const FIRST: &[u8] = include_bytes!("one.flac");
const SECOND: &[u8] = include_bytes!("two.flac");
const TORRENT: &[u8] = include_bytes!("tones.torrent");
const HASH: &str = "d72db533f818e9c6a6e689f69430d453344342d0";
const PIECE: usize = 16384;

fn catalog(dir: &Path, peer: &TcpListener) -> (std::path::PathBuf, String) {
    fs::write(dir.join("tones.torrent"), TORRENT).unwrap();
    let files: Vec<_> = [FIRST, SECOND].into_iter().enumerate().map(|(index, file)| { let title = ["Fixture one", "Fixture two"][index]; json!({
        "index": index, "title": title, "bytes": file.len(), "sha256": format!("{:x}", Sha256::digest(file)), "version": "unknown"
    })}).collect();
    let data = serde_json::to_vec(&json!({
        "schema": 1, "catalog_id": "test-tones",
        "entries": [{"source_id":"tones","title":"Generated tones","artist":"Mediadeka fixture",
            "info_hash": HASH, "metainfo_sha256": format!("{:x}",Sha256::digest(TORRENT)), "metainfo_file":"tones.torrent",
            "magnet":format!("magnet:?xt=urn:btih:{HASH}"), "peer":peer.local_addr().unwrap().to_string(),
            "rights":{"holder":"Mediadeka fixture author","reference":"owner:generated-sine-fixtures",
                "download":true,"redistribution":true,"whole_torrent":true},"files":files}]
    })).unwrap();
    let pin = format!("{:x}", Sha256::digest(&data));
    let path = dir.join("catalog.json");
    fs::write(&path, data).unwrap();
    (path, pin)
}

fn serve(stream: &mut TcpStream, corrupt: bool) -> Result<(), std::io::Error> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let payload = [FIRST, SECOND].concat();
    let mut hello = [0; 68];
    stream.read_exact(&mut hello)?;
    assert_eq!(&hello[..20], b"\x13BitTorrent protocol");
    assert_eq!(super::hex(&hello[28..48]), HASH);
    hello[48..].copy_from_slice(b"-MD0001-localseed001");
    stream.write_all(&hello)?;
    let mut interested = [0; 5];
    stream.read_exact(&mut interested)?;
    assert_eq!(interested, [0, 0, 0, 1, 2]);
    stream.write_all(&[0, 0, 0, 1, 1])?;
    loop {
        let mut frame = [0; 17];
        if let Err(error) = stream.read_exact(&mut frame) {
            if matches!(
                error.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
            ) {
                return Ok(());
            }
            return Err(error);
        }
        assert_eq!(&frame[..5], &[0, 0, 0, 13, 6]);
        let piece = u32::from_be_bytes(frame[5..9].try_into().unwrap()) as usize;
        let begin = u32::from_be_bytes(frame[9..13].try_into().unwrap()) as usize;
        let count = u32::from_be_bytes(frame[13..17].try_into().unwrap());
        assert!(count != 0 && begin + count as usize <= PIECE);
        let at = piece * PIECE + begin;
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

fn seed(listener: TcpListener, corrupt: bool) -> thread::JoinHandle<()> {
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(12);
        loop {
            match listener.accept() {
                Ok((mut stream, addr)) => {
                    assert!(addr.ip().is_loopback());
                    return serve(&mut stream, corrupt).unwrap();
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < until, "no connection to the owned seed");
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("fixture seed: {error}"),
            }
        }
    })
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
            row.error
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
        use crate::playback::{Playback, SoundSource, Status};
        let mut transport = Playback::new();
        transport.set_volume(0.0);
        transport.play(vec![item], 0);
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            transport.poll();
            if transport.status() == &Status::Playing
                && transport.position() > 0.2
                && transport.sound_source() == Some(&SoundSource::LocalFile)
            {
                break;
            }
            assert!(
                !matches!(transport.status(), Status::Failed(_)) && Instant::now() < deadline,
                "Local transport did not start: {:?}",
                transport.status()
            );
            thread::sleep(Duration::from_millis(10));
        }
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
