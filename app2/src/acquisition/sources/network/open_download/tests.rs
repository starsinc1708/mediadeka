use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

fn tone() -> Vec<u8> {
    let len = 80_000u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    for i in 0..len / 2 {
        let sample = (4000.0 * (i as f64 * std::f64::consts::TAU * 440.0 / 8000.0).sin()) as i16;
        wav.extend(sample.to_le_bytes());
    }
    wav
}

fn target() -> TorrentSearchQuery {
    TorrentSearchQuery {
        artist: Some("Fixture".into()),
        track: Some("Tone".into()),
        ..Default::default()
    }
}

fn source(url: &str, size: u64) -> Source {
    Source::Http {
        url: url.into(),
        name: "tone.wav".into(),
        size,
    }
}

#[test]
fn retry_range_replays_one_verified_receipt_and_rejects_late_attempt() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/tone.wav", listener.local_addr().unwrap());
    let wav = tone();
    let len = wav.len() as u64;
    let server = std::thread::spawn(move || {
        for offset in [0, 4096] {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let request = BufReader::new(&socket)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            if offset == 0 {
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                socket.write_all(&wav[..4096]).unwrap();
            } else {
                assert!(request.contains("range: bytes=4096-"), "{request}");
                write!(socket,"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4096-{}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",len-1,len-4096).unwrap();
                socket.write_all(&wav[offset..]).unwrap();
            }
        }
    });
    let sources = vec![source("invalid", len), source(&url, len)];
    let (mut job, created) = journal::insert(&store, &target(), sources.clone()).unwrap();
    assert!(created);
    let (mut stale, created) = journal::insert(&store, &target(), sources).unwrap();
    assert!(!created);
    assert_eq!(job.view.id, stale.view.id);
    let stop = AtomicBool::new(false);
    run(&store, &mut job, &stop, Instant::now()).unwrap();
    server.join().unwrap();
    assert_eq!(job.view.attempt_id, 2);
    assert_eq!(job.view.state, "finished");
    assert!(job.view.imported);
    assert!(stale.save(&store, "failed").is_err());
    let before = store.import_receipts(&job.view.id, 2).unwrap();
    assert_eq!(before.len(), 1);
    assert!(before[0].verified());
    assert_eq!(fs::read(&before[0].path).unwrap(), tone());
    let mut replay = journal::read(&store, Some(&job.view.id))
        .unwrap()
        .pop()
        .unwrap();
    replay.view.imported = false;
    replay.save(&store, "importing").unwrap();
    run(&store, &mut replay, &stop, Instant::now()).unwrap();
    let after = store.import_receipts(&job.view.id, 2).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].file_id, before[0].file_id);
}

#[test]
fn legacy_is_paused_once_and_removal_survives_restart() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let root = private_dir(&store.directory().join("downloads")).unwrap();
    let item = serde_json::json!({"magnet":"magnet:?xt=urn:btih:0000000000000000000000000000000000000000","name":"tone"});
    let bytes = serde_json::to_vec(&[&item, &item]).unwrap();
    fs::write(root.join(".mediadeka-open-downloads.json"), bytes).unwrap();
    journal::restore_legacy(&store).unwrap();
    let jobs = journal::read(&store, None).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].view.state, "paused");
    journal::remove(&store, &jobs[0].view.id).unwrap();
    journal::restore_legacy(&store).unwrap();
    assert!(journal::read(&store, None).unwrap().is_empty());
}

#[test]
fn missing_published_file_and_cancel_do_not_complete() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let (mut job, _) = journal::insert(&store, &target(), vec![source("invalid", 20)]).unwrap();
    job.view.files.push("missing.wav".into());
    job.lengths.push(20);
    job.digests.push("0".repeat(64));
    job.save(&store, "verifying").unwrap();
    let stop = AtomicBool::new(false);
    assert!(run(&store, &mut job, &stop, Instant::now()).is_err());
    assert!(store.import_receipts(&job.view.id, 1).unwrap().is_empty());
    assert!(journal::remove(&store, &job.view.id).unwrap());
    assert!(job.save(&store, "finished").is_err());
    assert!(journal::read(&store, None).unwrap().is_empty());
}

#[test]
fn exhausted_sources_keep_stable_id_and_attempt_order() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    for count in 1..=3 {
        let (mut job, _) =
            journal::insert(&store, &target(), vec![source("invalid", 20); count]).unwrap();
        let id = job.view.id.clone();
        let stop = AtomicBool::new(false);
        assert!(run(&store, &mut job, &stop, Instant::now()).is_err());
        let persisted = journal::read(&store, Some(&id)).unwrap().pop().unwrap();
        assert_eq!(persisted.view.attempt_id, count as i64);
        assert_eq!(persisted.cursor, count - 1);
        assert!(!persisted.view.imported);
    }
}
