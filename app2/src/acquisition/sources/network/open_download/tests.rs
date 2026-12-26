use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

fn tone() -> Vec<u8> {
    tagged_tone("Tone", "Fixture", "Orbit")
}

fn tagged_tone(title: &str, artist: &str, album: &str) -> Vec<u8> {
    let len = 80_000u32;
    let mut info = b"INFO".to_vec();
    for (tag, value) in [(b"INAM", title), (b"IART", artist), (b"IPRD", album)] {
        info.extend(tag);
        info.extend((value.len() as u32 + 1).to_le_bytes());
        info.extend(value.as_bytes());
        info.push(0);
        if !info.len().is_multiple_of(2) {
            info.push(0)
        }
    }
    let mut wav = b"RIFF".to_vec();
    wav.extend((44 + info.len() as u32 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"LIST");
    wav.extend((info.len() as u32).to_le_bytes());
    wav.extend(info);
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
    // Invalid fixtures fail validation before any socket opens.
    let (url, size) = if url.starts_with("http://") {
        (url.to_owned(), size)
    } else {
        (format!("http://127.0.0.1/{url}"), 0)
    };
    Source::Http {
        url,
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
    let (mut job, created) =
        journal::insert(&store, &target(), &TargetIds::default(), sources.clone()).unwrap();
    assert!(created);
    let (mut stale, created) =
        prepare(&store, &target(), &TargetIds::default(), sources.clone()).unwrap();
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
    assert!(
        !prepare(&store, &target(), &TargetIds::default(), sources.clone())
            .unwrap()
            .1
    );
    fs::remove_file(&after[0].path).unwrap();
    let (again, scheduled) = prepare(&store, &target(), &TargetIds::default(), sources).unwrap();
    assert!(scheduled);
    assert_eq!(again.view.id, job.view.id);
    assert_eq!(again.view.attempt_id, 3);
    assert_eq!(again.view.state, "queued");
    assert!(!again.view.imported);
}

#[test]
fn legacy_is_paused_once_and_removal_survives_restart() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let root = private_dir(&store.directory().join("custom-legacy")).unwrap();
    let (active, _) =
        journal::insert(&store, &target(), &TargetIds::default(), Vec::new()).unwrap();
    let items: Vec<_> = (0..257)
        .chain([0])
        .map(|id| {
            serde_json::json!({
                "magnet":format!("magnet:?xt=urn:btih:{id:040x}"),"name":"tone"
            })
        })
        .collect();
    let bytes = serde_json::to_vec(&items).unwrap();
    fs::write(root.join(".mediadeka-open-downloads.json"), bytes).unwrap();
    journal::restore_from(&store, &root).unwrap();
    let jobs = journal::read(&store, None).unwrap();
    assert_eq!(jobs.len(), 258);
    assert_eq!(jobs[0].view.state, "paused");
    journal::remove(&store, &jobs[0].view.id).unwrap();
    journal::restore_from(&store, &root).unwrap();
    let jobs = journal::read(&store, None).unwrap();
    assert_eq!(jobs.len(), 257);
    assert!(jobs.iter().any(|item| item.view.id == active.view.id));
}

#[test]
fn missing_published_file_and_cancel_do_not_complete() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let (mut job, _) = journal::insert(
        &store,
        &target(),
        &TargetIds::default(),
        vec![source("invalid", 20)],
    )
    .unwrap();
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
        let (mut job, _) = journal::insert(
            &store,
            &target(),
            &TargetIds::default(),
            vec![source("invalid", 20); count],
        )
        .unwrap();
        let id = job.view.id.clone();
        let stop = AtomicBool::new(false);
        assert!(run(&store, &mut job, &stop, Instant::now()).is_err());
        let persisted = journal::read(&store, Some(&id)).unwrap().pop().unwrap();
        assert_eq!(persisted.view.attempt_id, count as i64);
        assert_eq!(persisted.cursor, count - 1);
        assert!(!persisted.view.imported);
    }
}

#[test]
fn actual_manifest_requires_selected_track_artist_album_and_version() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let query = TorrentSearchQuery {
        artist: Some("Quartz".into()),
        album: Some("Orbit".into()),
        track: Some("Amber".into()),
        ..Default::default()
    };
    let (mut job, _) = journal::insert(
        &store,
        &query,
        &TargetIds::default(),
        vec![source("invalid", 12)],
    )
    .unwrap();
    let stop = AtomicBool::new(false);
    let stage = store
        .directory()
        .join("downloads")
        .join(&job.view.id)
        .join(".1.part");
    fs::create_dir_all(&stage).unwrap();
    for (i, (title, artist, album, keep_previous, accepted)) in [
        ("Birch", "Quartz", "Orbit", false, false),
        ("Amber (Live)", "Quartz", "Orbit", false, false),
        ("Amber", "Quartz", "Orbit Live", false, false),
        ("Amber", "Other", "Orbit", false, false),
        ("Amber", "Quartz", "Orbit", true, false),
        ("Amber", "Quartz", "Orbit", false, true),
    ]
    .into_iter()
    .enumerate()
    {
        if !keep_previous {
            for previous in job.view.files.drain(..) {
                fs::remove_file(stage.join(previous)).unwrap();
            }
            job.digests.clear();
            job.lengths.clear();
        }
        let path = format!("{i}.wav");
        let bytes = tagged_tone(title, artist, album);
        fs::write(stage.join(&path), &bytes).unwrap();
        job.digests.push(digest(&stage.join(&path), &stop).unwrap());
        job.lengths.push(bytes.len() as u64);
        job.view.files.push(path);
        job.save(&store, "verifying").unwrap();
        let result = run(&store, &mut job, &stop, Instant::now());
        if !accepted {
            assert_eq!(result.unwrap_err(), "not_found");
            assert!(!job.view.imported);
            assert!(store.import_receipts(&job.view.id, 1).unwrap().is_empty());
        } else {
            result.unwrap();
            assert!(job.view.imported);
            assert_eq!(job.view.state, "finished");
        }
    }
}

#[test]
fn failed_job_requeues_once_and_intact_manifest_retries_import() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let (mut job, _) = journal::insert(&store, &target(), &TargetIds::default(), vec![]).unwrap();
    let stop = AtomicBool::new(false);
    let old = Instant::now() - Duration::from_secs(11);
    assert_eq!(run(&store, &mut job, &stop, old).unwrap_err(), "timeout");
    job.view.reason = Some("timeout".into());
    job.save(&store, "failed").unwrap();
    assert!(prepare(&store, &target(), &TargetIds::default(), vec![]).is_err());

    let sources = || vec![source("invalid", 0)];
    let (mut job, _) =
        journal::insert(&store, &target(), &TargetIds::default(), sources()).unwrap();
    job.view.reason = Some("transfer".into());
    job.save(&store, "failed").unwrap();
    let (mut next, scheduled) =
        prepare(&store, &target(), &TargetIds::default(), sources()).unwrap();
    assert!(scheduled);
    assert_eq!(next.view.id, job.view.id);
    assert_eq!(next.view.attempt_id, 2);
    assert!(
        !prepare(&store, &target(), &TargetIds::default(), sources())
            .unwrap()
            .1
    );
    let root = store
        .directory()
        .join("downloads")
        .join(&job.view.id)
        .join("2");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("tone.wav");
    let bytes = tone();
    fs::write(&file, &bytes).unwrap();
    next.view.files.push("tone.wav".into());
    next.lengths.push(bytes.len() as u64);
    next.digests.push(digest(&file, &stop).unwrap());
    next.view.reason = Some("import".into());
    next.save(&store, "failed").unwrap();
    let (mut retry, scheduled) =
        prepare(&store, &target(), &TargetIds::default(), sources()).unwrap();
    assert!(scheduled);
    assert_eq!(retry.view.attempt_id, 2);
    assert!(retry.generation > next.generation);
    run(&store, &mut retry, &stop, Instant::now()).unwrap();
    assert!(retry.view.imported);
}

#[test]
fn recovery_skips_broken_rows_and_continues_after_schedule_error() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let make = |url| {
        journal::insert(
            &store,
            &target(),
            &TargetIds::default(),
            vec![source(url, 12)],
        )
        .unwrap()
        .0
    };
    let valid = make("valid");
    let failed = make("failed");
    let corrupt = make("corrupt");
    store
        .connect()
        .unwrap()
        .execute(
            "UPDATE download_job SET payload='invalid' WHERE job_id=?1",
            [corrupt.view.id],
        )
        .unwrap();
    let mut ids = Vec::new();
    let result = recover_jobs(&store, |job| {
        ids.push(job.view.id.clone());
        if job.view.id == failed.view.id {
            Err("runtime".into())
        } else {
            Ok(())
        }
    });
    assert!(result.is_err());
    assert_eq!(ids, vec![failed.view.id, valid.view.id]);
    assert_eq!(journal::read(&store, None).unwrap().len(), 2);
}

const A: &str = "10000000-1111-2222-3333-666666666666";
const B: &str = "20000000-1111-2222-3333-666666666666";

#[test]
fn same_text_distinct_recording_and_position_survive_journal() {
    use crate::music::identity::IdentityScheme::RecordingMbid;
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let mut ids = TargetIds {
        position: Some((1, 1)),
        ..Default::default()
    };
    ids.mbids.insert((None, RecordingMbid), A.into());
    ids.isrcs.insert(None, ["USABC2600001".into()].into());
    let insert = |ids: &TargetIds| journal::insert(&store, &target(), ids, vec![]).unwrap();
    let (a, created) = insert(&ids);
    assert!(created);
    let (again, created) = insert(&ids);
    assert!(!created);
    assert_eq!(a.view.id, again.view.id);
    assert_eq!(journal::read(&store, Some(&a.view.id)).unwrap()[0].ids, ids);
    ids.mbids.insert((None, RecordingMbid), B.into());
    let (b, created) = insert(&ids);
    assert!(created);
    assert_ne!(a.view.id, b.view.id);
    ids.position = Some((2, 1));
    assert!(insert(&ids).1);
    ids.position = Some((2, 2));
    assert!(insert(&ids).1);
}

#[test]
fn disk_target_rejects_conflicting_ids_and_partial_album() {
    use crate::music::identity::IdentityScheme::{RecordingMbid, ReleaseMbid};
    use lofty::{
        config::WriteOptions,
        tag::{Accessor, ItemKey, Tag, TagExt, TagType},
    };
    let dir = tempfile::tempdir().unwrap();
    let write = |disc: u32, id: &str| {
        let relative_path = std::path::PathBuf::from(format!("{disc}.flac"));
        let mut bytes = std::io::Cursor::new(
            include_bytes!("../../../../../tests/torrent_acquisition_chain/one.flac").to_vec(),
        );
        let mut tag = Tag::new(TagType::VorbisComments);
        tag.set_track(1);
        tag.set_disk(disc);
        for (key, value) in [
            (ItemKey::TrackTitle, "Tone"),
            (ItemKey::TrackArtist, "Fixture"),
            (ItemKey::AlbumTitle, "Orbit"),
            (ItemKey::MusicBrainzRecordingId, id),
            (ItemKey::MusicBrainzReleaseId, A),
        ] {
            assert!(tag.insert_text(key, value.into()));
        }
        tag.save_to(&mut bytes, WriteOptions::default()).unwrap();
        fs::write(dir.path().join(&relative_path), bytes.get_ref()).unwrap();
        ManifestItem {
            slot: i64::from(disc) - 1,
            relative_path,
            bytes: bytes.get_ref().len() as u64,
            sha256: None,
        }
    };
    let items = [write(1, A), write(2, B)];
    let present = |q: &TorrentSearchQuery, ids: &TargetIds, files: &[ManifestItem]| {
        target::present(q, ids, dir.path(), files, &AtomicBool::new(false)).unwrap()
    };
    let mut ids = TargetIds {
        position: Some((1, 1)),
        ..Default::default()
    };
    ids.mbids.insert((None, RecordingMbid), B.into());
    assert!(!present(&target(), &ids, &items[..1]));
    ids.mbids.insert((None, RecordingMbid), A.into());
    assert!(!present(&target(), &ids, &items));
    assert!(present(&target(), &ids, &items[..1]));
    let album = TorrentSearchQuery {
        artist: Some("Fixture".into()),
        album: Some("Orbit".into()),
        ..Default::default()
    };
    assert!(!present(&album, &TargetIds::default(), &items[..1]));
    let mut ids = TargetIds {
        album_slots: [(1, 1), (2, 1)].into(),
        ..Default::default()
    };
    ids.mbids.insert((Some((2, 1)), RecordingMbid), B.into());
    assert!(!present(&album, &ids, &items[..1]));
    assert!(present(&album, &ids, &items));
    ids.mbids.insert((Some((2, 1)), RecordingMbid), A.into());
    assert!(!present(&album, &ids, &items));
    ids.mbids.insert((Some((2, 1)), RecordingMbid), B.into());
    ids.mbids.insert((None, ReleaseMbid), B.into());
    assert!(!present(&album, &ids, &items));
}

#[test]
fn raw_magnet_and_query_cannot_start_a_download() {
    let magnet = format!("magnet:?xt=urn:btih:{:040x}", 1);
    assert_eq!(
        queue_magnet(&magnet),
        Err(OpenServiceError::Invalid(UNAPPROVED.into()))
    );
    assert_eq!(
        search(&target(), &TargetIds::default(), Instant::now()),
        Err(OpenServiceError::Invalid(UNAPPROVED.into()))
    );
}

#[test]
fn old_search_and_unapproved_sources_never_resume_or_import() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let magnet = Source::Magnet(format!("magnet:?xt=urn:btih:{:040x}", 1));
    for (state, sources) in [
        ("searching", vec![]),
        ("downloading", vec![magnet.clone()]),
        ("paused", vec![magnet.clone()]),
        ("importing", vec![source("invalid", 0), magnet.clone()]),
        ("failed", vec![magnet.clone()]),
    ] {
        let (mut job, _) =
            journal::insert(&store, &target(), &TargetIds::default(), sources).unwrap();
        if state == "importing" || state == "failed" {
            job.view.files.push("tone.wav".into());
            job.view.reason = Some("import".into());
        }
        job.save(&store, state).unwrap();
        let id = job.view.id.clone();
        recover_jobs(&store, |_| panic!("unapproved job scheduled")).unwrap();
        let blocked = journal::read(&store, Some(&id)).unwrap().pop().unwrap();
        if state == "paused" {
            assert_eq!(blocked.view.state, "paused");
            assert!(!change(&store, &id, "resume").unwrap());
        } else {
            assert_eq!(blocked.view.state, "failed");
            assert!(!change(&store, &id, "retry").unwrap());
        }
        let stop = AtomicBool::new(false);
        assert_eq!(
            run(&store, &mut job, &stop, Instant::now()).unwrap_err(),
            "unapproved"
        );
        assert!(store.import_receipts(&id, 1).unwrap().is_empty());
        assert!(!store.directory().join("downloads").join(&id).exists());
        assert!(journal::remove(&store, &id).unwrap());
    }
}
