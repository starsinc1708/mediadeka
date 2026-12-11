use super::*;

#[test]
fn seek_keeps_checkpoint_until_the_latest_position_reply() {
    let key = [1; 32];
    let mut playback = ready();
    playback.key = key;
    playback.event(Event::Position(3.)).unwrap();
    playback.update_checkpoint();

    assert_eq!(playback.seek(5200), Some(SeekAction::Seek(5200)));
    assert_eq!(playback.event(Event::Restarted).unwrap(), None);
    playback.event(Event::Seek).unwrap();
    playback.event(Event::Position(5.2)).unwrap();
    playback.update_checkpoint();
    assert_eq!(
        playback.snapshot.checkpoint.as_ref().unwrap().position_ms,
        3000
    );
    assert_eq!(playback.seek(6200), None);
    assert_eq!(playback.seek(8200), None);
    assert_eq!(
        playback.event(Event::Restarted).unwrap(),
        Some(SeekAction::ReadPosition)
    );
    assert_eq!(
        playback.event(Event::VideoPosition(Ok(6.))).unwrap(),
        Some(SeekAction::Seek(8200))
    );
    playback.update_checkpoint();
    assert_eq!(
        playback.snapshot.checkpoint.as_ref().unwrap().position_ms,
        3000
    );

    playback.event(Event::Seek).unwrap();
    playback.event(Event::Position(8.2)).unwrap();
    playback.event(Event::Restarted).unwrap();
    playback.event(Event::VideoPosition(Ok(9.))).unwrap();
    playback.update_checkpoint();
    assert_eq!(
        playback.snapshot.checkpoint.as_ref().unwrap().position_ms,
        9000
    );
}

#[test]
#[ignore = "requires bundled libmpv with Matroska, FFV1 and software rendering"]
fn sparse_video_keeps_old_checkpoint_until_mpv_confirms_seek() {
    let profile = std::env::var_os("MEDIADEKA_PROFILE_DIR")
        .map_or_else(tempfile::tempdir, |root| {
            std::fs::create_dir_all(&root)?;
            tempfile::tempdir_in(root)
        })
        .unwrap();
    let fixture = profile.path().join("sparse.mkv");
    write_sparse_fixture(&fixture);
    let (_, key) = local_file(&fixture).unwrap();
    let store = Store::open(profile.path()).unwrap();
    let mpv = Mpv::open_video().unwrap();
    let mut video = SoftwareVideo::new(&mpv).unwrap();
    let mut playback = ready();
    playback.key = key;
    mpv.video_command(&["loadfile", fixture.to_str().unwrap(), "replace"])
        .unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::Restarted)
    });
    playback.seek(1000).unwrap().send(&mpv).unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::VideoPosition(_))
    });
    playback.update_checkpoint();
    assert_eq!(
        playback.snapshot.checkpoint.as_ref().unwrap().position_ms,
        3000
    );

    playback.seek(5200).unwrap().send(&mpv).unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::Seek)
    });
    playback.event(Event::Position(5.2)).unwrap();
    playback.update_checkpoint();
    let before = playback.snapshot.checkpoint.as_ref().unwrap();
    store
        .save_video_position(&before.key, before.position_ms)
        .unwrap();
    assert_eq!(
        Store::open(profile.path())
            .unwrap()
            .video_position(&key)
            .unwrap(),
        3000
    );

    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::VideoPosition(_))
    });
    playback.update_checkpoint();
    let after = playback.snapshot.checkpoint.as_ref().unwrap();
    store
        .save_video_position(&after.key, after.position_ms)
        .unwrap();
    assert_eq!(
        Store::open(profile.path())
            .unwrap()
            .video_position(&key)
            .unwrap(),
        6000
    );
}

fn until_event(
    mpv: &Mpv,
    video: &mut SoftwareVideo<'_>,
    playback: &mut Playback,
    reached: impl Fn(&Event) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        while let Some(event) = mpv.next_event() {
            let done = reached(&event);
            if let Some(action) = playback.event(event).unwrap() {
                action.send(mpv).unwrap();
            }
            if done {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for mpv video event"
        );
        video.frame(320, 180).unwrap();
        thread::sleep(VIDEO_TICK);
    }
}

fn ready() -> Playback {
    Playback {
        snapshot: Snapshot {
            status: Status::Ready,
            duration_ms: 12_000,
            ..Default::default()
        },
        loaded: true,
        ..Default::default()
    }
}
pub(crate) fn write_sparse_fixture(path: &Path) {
    std::fs::write(path, include_bytes!("fixtures/sparse-ffv1.mkv")).unwrap();
}
#[cfg(any(unix, windows))]
fn prepare_fixture_socket(socket: &std::net::TcpStream) -> std::io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))
}

#[cfg(any(unix, windows))]
fn read_fixture_headers(mut reader: impl std::io::Read) -> std::io::Result<Option<String>> {
    use std::io::{Error, ErrorKind};

    let mut request = Vec::new();
    let mut byte = [0];
    while request.len() < 8192 {
        match reader.read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => request.push(byte[0]),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::TimedOut
                        | ErrorKind::WouldBlock
                        | ErrorKind::UnexpectedEof
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        if request.ends_with(b"\r\n\r\n") {
            return String::from_utf8(request)
                .map(Some)
                .map_err(|error| Error::new(ErrorKind::InvalidData, error));
        }
    }
    Err(Error::new(
        ErrorKind::InvalidData,
        "fixture request headers exceed limit",
    ))
}

#[cfg(unix)]
fn fixture_request_is_expected(request: &str) -> bool {
    const TARGET: &str = "/stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play";
    let Some(line) = request.split("\r\n").next() else {
        return false;
    };
    let mut parts = line.split(' ');
    let valid_line = matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (
            Some("GET"),
            Some(TARGET),
            Some("HTTP/1.0" | "HTTP/1.1"),
            None
        )
    );
    valid_line
        && request
            .split("\r\n")
            .skip(1)
            .filter(|line| !line.is_empty())
            .all(|line| {
                line.split_once(':').is_some_and(|(name, value)| {
                    !name.is_empty()
                        && name.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
                        })
                        && value
                            .bytes()
                            .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
                })
            })
}

#[cfg(unix)]
#[test]
fn video_fixture_ignores_abandoned_requests_and_rejects_wrong_complete_requests() {
    use std::io::Cursor;

    for partial in [
        b"".as_slice(),
        b"GET /stream?link=abc HTTP/1.1\r\nHost: local".as_slice(),
    ] {
        assert!(
            read_fixture_headers(Cursor::new(partial))
                .unwrap()
                .is_none()
        );
    }
    let valid = b"GET /stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play HTTP/1.1\r\nHost: local\r\n\r\n";
    assert!(fixture_request_is_expected(
        &read_fixture_headers(Cursor::new(valid)).unwrap().unwrap()
    ));
    for wrong in [
        "POST /stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play HTTP/1.1\r\n\r\n",
        "GET /stream?link=wrong HTTP/1.1\r\n\r\n",
        "GET /stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play HTTP/1.1\r\ninvalid-header\r\n\r\n",
    ] {
        assert!(!fixture_request_is_expected(
            &read_fixture_headers(Cursor::new(wrong)).unwrap().unwrap()
        ));
    }
    assert!(read_fixture_headers(Cursor::new(vec![b'x'; 8192])).is_err());
}

#[cfg(unix)]
#[test]
fn video_fixture_reads_fragmented_request_from_nonblocking_accepted_socket() {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        sync::mpsc,
    };

    struct ObservedReader {
        socket: TcpStream,
        first_byte: Option<mpsc::Sender<()>>,
    }

    impl Read for ObservedReader {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            let count = self.socket.read(bytes)?;
            if count > 0
                && let Some(signal) = self.first_byte.take()
            {
                signal.send(()).unwrap();
            }
            Ok(count)
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (observed, first_byte) = mpsc::channel();
    let server = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket.set_nonblocking(true).unwrap();
        prepare_fixture_socket(&socket).unwrap();
        let request = read_fixture_headers(ObservedReader {
            socket,
            first_byte: Some(observed),
        })
        .unwrap()
        .unwrap();
        assert!(fixture_request_is_expected(&request));
    });
    let mut client = TcpStream::connect(address).unwrap();
    client.write_all(b"GET /stream?link=").unwrap();
    first_byte.recv_timeout(Duration::from_secs(2)).unwrap();
    thread::sleep(Duration::from_millis(100));
    client.write_all(b"0123456789abcdef0123456789abcdef01234567&index=1&play HTTP/1.1\r\nHost: local\r\n\r\n").unwrap();
    server.join().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore = "requires packaged libmpv with network and software video support"]
fn unix_network_video_uses_relay_and_confirms_seek() {
    use std::{
        io::Write,
        net::{TcpListener, TcpStream},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    let profile = std::env::var_os("MEDIADEKA_PROFILE_DIR")
        .map_or_else(tempfile::tempdir, |root| {
            std::fs::create_dir_all(&root)?;
            tempfile::tempdir_in(root)
        })
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let stopped = Arc::new(AtomicBool::new(false));
    let ranges = Arc::new(AtomicUsize::new(0));
    let rejected = Arc::new(AtomicUsize::new(0));
    let abandoned = Arc::new(AtomicUsize::new(0));
    let server_abandoned = abandoned.clone();
    let server_rejected = rejected.clone();
    let server_stopped = stopped.clone();
    let server_ranges = ranges.clone();
    let server = thread::spawn(move || {
        let data = include_bytes!("fixtures/sparse-ffv1.mkv");
        while !server_stopped.load(Ordering::Acquire) {
            let (mut socket, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => panic!("fixture accept: {error}"),
            };
            prepare_fixture_socket(&socket).unwrap();
            let Some(text) = read_fixture_headers(&mut socket).expect("invalid fixture headers")
            else {
                server_abandoned.fetch_add(1, Ordering::Release);
                continue;
            };
            assert!(
                fixture_request_is_expected(&text),
                "unexpected complete fixture request: {text:?}"
            );
            let identity = text.lines().any(|line| {
                line.split_once(':').is_some_and(|(name, value)| {
                    name.eq_ignore_ascii_case("accept-encoding")
                        && value.trim().eq_ignore_ascii_case("identity")
                })
            });
            if !identity {
                server_rejected.fetch_add(1, Ordering::Relaxed);
                let _ = socket.write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            }
            let range = text.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("range").then_some(value.trim())
            });
            let (start, end) = range.map_or((0, data.len() - 1), |value| {
                server_ranges.fetch_add(1, Ordering::Relaxed);
                let (start, end) = value
                    .strip_prefix("bytes=")
                    .unwrap()
                    .split_once('-')
                    .unwrap();
                let start = start.parse::<usize>().unwrap();
                let end = if end.is_empty() {
                    data.len() - 1
                } else {
                    end.parse::<usize>().unwrap().min(data.len() - 1)
                };
                (start, end)
            });
            assert!(start <= end && end < data.len());
            let length = end - start + 1;
            let (status, range_header) = if range.is_some() {
                (
                    "206 Partial Content",
                    format!("Content-Range: bytes {start}-{end}/{}\r\n", data.len()),
                )
            } else {
                ("200 OK", String::new())
            };
            let _ = write!(
                socket,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{range_header}Connection: close\r\n\r\n"
            );
            let _ = socket.write_all(&data[start..=end]);
        }
    });
    drop(TcpStream::connect(address).unwrap());
    let mut partial = TcpStream::connect(address).unwrap();
    partial.write_all(b"GET /stream?link=").unwrap();
    drop(partial);
    let abandoned_deadline = Instant::now() + Duration::from_secs(8);
    while abandoned.load(Ordering::Acquire) < 2 && Instant::now() < abandoned_deadline {
        thread::sleep(VIDEO_TICK);
    }
    assert_eq!(abandoned.load(Ordering::Acquire), 2);
    let stream = TorrServerStream::parse(&format!(
        "http://{address}/stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play"
    ))
    .unwrap();
    let frames = Arc::new(AtomicUsize::new(0));
    let seen = frames.clone();
    let profile_path = profile.path().to_owned();
    let session = Session::spawn(
        VideoSource::TorrServer(stream),
        PlaybackSettings::default(),
        move || Store::open(&profile_path),
        move |_| {
            seen.fetch_add(1, Ordering::Relaxed);
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while (session.snapshot().status != Status::Ready || frames.load(Ordering::Relaxed) == 0)
        && Instant::now() < deadline
    {
        assert!(
            !matches!(session.snapshot().status, Status::Error(_)),
            "network video: {:?}",
            session.snapshot()
        );
        thread::sleep(VIDEO_TICK);
    }
    assert_eq!(session.snapshot().status, Status::Ready);
    assert!(frames.load(Ordering::Relaxed) > 0);
    assert!(session.snapshot().seekable);
    assert!(session.send(Command::Seek(5200)));
    while session.snapshot().position_ms != 6000 && Instant::now() < deadline {
        assert!(
            !matches!(session.snapshot().status, Status::Error(_)),
            "network video: {:?}",
            session.snapshot()
        );
        thread::sleep(VIDEO_TICK);
    }
    assert_eq!(session.snapshot().position_ms, 6000);
    assert!(ranges.load(Ordering::Relaxed) > 0);
    let finished = session.shutdown();
    let close_deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < close_deadline {
        thread::sleep(VIDEO_TICK);
    }
    assert!(finished.is_closed(), "network video worker did not stop");
    assert_eq!(rejected.load(Ordering::Relaxed), 0);
    let direct = Mpv::open_torrserver_video().unwrap();
    let mut direct_video = SoftwareVideo::new(&direct).unwrap();
    direct.video_command(&["loadfile", &format!("ffmpeg://http://{address}/stream?link=0123456789abcdef0123456789abcdef01234567&index=1&play"), "replace"]).unwrap();
    let direct_deadline = Instant::now() + Duration::from_secs(8);
    while rejected.load(Ordering::Relaxed) == 0 && Instant::now() < direct_deadline {
        assert!(
            direct_video.frame(320, 180).unwrap().is_none(),
            "direct opener rendered a frame"
        );
        thread::sleep(VIDEO_TICK);
    }
    assert!(
        rejected.load(Ordering::Relaxed) > 0,
        "direct opener was not rejected by the fixture"
    );
    assert!(direct_video.frame(320, 180).unwrap().is_none());
    drop(direct_video);
    drop(direct);
    stopped.store(true, Ordering::Release);
    server.join().unwrap();
    println!(
        "packaged libmpv network relay: abandoned requests ignored; frame, Range and confirmed seek 6000 ms; direct opener rejected"
    );
}

#[test]
fn hardware_decode_is_only_active_with_a_confirmed_backend() {
    assert_eq!(
        HardwareDecode::report(None, None),
        HardwareDecode::Unavailable
    );
    assert_eq!(
        HardwareDecode::report(Some("no"), None),
        HardwareDecode::Unavailable
    );
    assert_eq!(
        HardwareDecode::report(Some("auto-safe"), Some("")),
        HardwareDecode::Unavailable
    );
    assert_eq!(
        HardwareDecode::report(Some("d3d11va"), Some("auto")),
        HardwareDecode::Active {
            decoder: "d3d11va".into(),
            interop: Some("auto".into())
        }
    );
    assert_eq!(
        HardwareDecode::report(Some("videotoolbox"), None),
        HardwareDecode::Active {
            decoder: "videotoolbox".into(),
            interop: None
        }
    );
}

#[test]
fn hardware_starts_pending_until_the_first_frame() {
    assert_eq!(Snapshot::default().hardware, HardwareDecode::Pending);
}

#[test]
fn finished_episode_clears_resume_and_records_completion() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("show");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Show S01E01.mkv"), b"first").unwrap();
    std::fs::write(folder.join("Show S01E02.mkv"), b"second").unwrap();
    let store = Store::open(profile.path().join("profile")).unwrap();
    let locator = folder.to_string_lossy().into_owned();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&locator]),
        &folder,
        "Show",
    )
    .unwrap();
    let source_id = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source_id, &folder).unwrap();
    store.apply_video_scan(&source_id, &scan).unwrap();
    let episode = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E01.mkv"))
        .unwrap()
        .clone();
    let item = PlaybackItem {
        video: episode.id.clone(),
        title: episode.title_id.clone(),
        episode: episode.episode_id.clone(),
    };
    let tracks = PlaybackTracks {
        audio: Some("1".into()),
        subtitle: Some("2".into()),
    };
    let finished = Checkpoint {
        key: *episode.resume_key.as_bytes(),
        position_ms: 0,
        watched_ms: 60_000,
        duration_ms: 60_000,
        ended: true,
        audio_track: tracks.audio.clone(),
        subtitle_track: tracks.subtitle.clone(),
        item: Some(item.clone()),
        scope: PlaybackScope::default(),
        started_at_ms: 0,
    };
    finished.save_to(&store).unwrap();
    assert_eq!(store.video_position(&finished.key).unwrap(), 0);
    assert!(store.video_continue("", "").unwrap().is_empty());
    assert_eq!(
        store
            .video_playback_resume(&item, "", "")
            .unwrap()
            .unwrap()
            .tracks,
        tracks
    );
    let detail = store
        .video_detail(&episode.title_id, "", "")
        .unwrap()
        .unwrap();
    let stored = detail
        .seasons
        .iter()
        .flat_map(|season| season.episodes.iter())
        .find(|stored| stored.number == 1)
        .unwrap();
    assert!(stored.completed);
    let history = store.video_history("", "").unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].completed);
    assert_eq!(history[0].position_ms, 60_000);

    let second = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E02.mkv"))
        .unwrap()
        .clone();
    let in_progress = Checkpoint {
        key: *second.resume_key.as_bytes(),
        position_ms: 30_000,
        watched_ms: 30_000,
        duration_ms: 60_000,
        ended: false,
        audio_track: None,
        subtitle_track: None,
        item: Some(PlaybackItem {
            video: second.id.clone(),
            title: second.title_id.clone(),
            episode: second.episode_id.clone(),
        }),
        scope: PlaybackScope::default(),
        started_at_ms: 0,
    };
    in_progress.save_to(&store).unwrap();
    let rows = store.video_continue("", "").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].position_ms, 30_000);
    assert_eq!(rows[0].duration_ms, 60_000);
}

#[test]
fn resume_prefers_state_over_legacy() {
    let legacy = 12_000;
    assert_eq!(resume_position(None, legacy), legacy);
    let state = PlaybackResume {
        position_ms: 0,
        duration_ms: 60_000,
        completed: false,
        tracks: PlaybackTracks::default(),
    };
    assert_eq!(resume_position(Some(&state), legacy), legacy);
    let state = PlaybackResume {
        position_ms: 42_000,
        duration_ms: 60_000,
        completed: false,
        tracks: PlaybackTracks::default(),
    };
    assert_eq!(resume_position(Some(&state), legacy), 42_000);
    let completed = PlaybackResume {
        position_ms: 60_000,
        duration_ms: 60_000,
        completed: true,
        tracks: PlaybackTracks::default(),
    };
    assert_eq!(resume_position(Some(&completed), legacy), 0);
    let stale = PlaybackResume {
        position_ms: 90_000,
        duration_ms: 60_000,
        completed: false,
        tracks: PlaybackTracks::default(),
    };
    assert_eq!(resume_position(Some(&stale), legacy), 0);
}

#[test]
fn next_episode_prepares_its_own_saved_position_and_tracks() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("Fixture series");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, data) in [
        ("Fixture series S01E01.mkv", b"first".as_slice()),
        ("Fixture series S01E02.mkv", b"second".as_slice()),
    ] {
        std::fs::write(folder.join(name), data).unwrap();
    }
    let folder_key = folder.to_string_lossy();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&folder_key]),
        &folder,
        "Fixture series",
    )
    .unwrap();
    let path = profile.path().join("profile");
    let store = Store::open(&path).unwrap();
    let source = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source, &folder).unwrap();
    store.apply_video_scan(&source, &scan).unwrap();
    let first = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E01.mkv"))
        .unwrap();
    let second = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E02.mkv"))
        .unwrap();
    let first_item = store
        .video_playback_item(first.resume_key.as_bytes())
        .unwrap()
        .unwrap();
    let next = store
        .next_video_episode(&first_item.video)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            next.item.video.clone(),
            next.resume_key,
            next.season,
            next.number
        ),
        (second.id.clone(), *second.resume_key.as_bytes(), 1, 2)
    );

    let saved = PlaybackTracks {
        audio: Some("2".into()),
        subtitle: Some("3".into()),
    };
    for (item, scope, position_ms, tracks) in [
        (&first_item, "current", 31_000, PlaybackTracks::default()),
        (&next.item, "other", 47_000, PlaybackTracks::default()),
        (&next.item, "current", 22_000, saved.clone()),
    ] {
        store
            .save_video_playback(
                item,
                "jellyfin",
                scope,
                &PlaybackProgress {
                    position_ms,
                    duration_ms: 60_000,
                    completed: false,
                    tracks,
                },
            )
            .unwrap();
    }
    store.save_video_position(&next.resume_key, 13_000).unwrap();
    drop(store);

    let reopened = Store::open(&path).unwrap();
    let mut playback = Playback {
        settings: PlaybackSettings {
            scope: PlaybackScope::new("jellyfin", "current"),
            ..Default::default()
        },
        item: Some(next.item),
        key: next.resume_key,
        ..Default::default()
    };
    playback.prepare_resume(&reopened).unwrap();
    assert_eq!(
        (playback.snapshot.position_ms, playback.pending_tracks),
        (22_000, saved)
    );
}

#[test]
fn stale_end_events_do_not_stop_or_advance_the_new_file() {
    let mut playback = ready();
    playback.loaded = false;
    for start in [None, Some(Event::Start(2))] {
        if let Some(start) = start {
            playback.event(start).unwrap();
        }
        for result in [Ok(()), Err("old episode".into())] {
            playback.event(Event::End { id: 1, result }).unwrap();
            assert!(!playback.snapshot.ended);
            assert!(!playback.advance_pending);
        }
    }
    playback
        .event(Event::End {
            id: 2,
            result: Ok(()),
        })
        .unwrap();
    assert!(!playback.advance_pending);
    assert_eq!(
        playback.event(Event::End {
            id: 2,
            result: Err("new episode".into()),
        }),
        Err(PlaybackError::Backend("new episode".into())),
    );

    playback.event(Event::Loaded).unwrap();
    for result in [Ok(()), Err("old episode".into())] {
        playback.event(Event::End { id: 1, result }).unwrap();
        assert!(!playback.snapshot.ended);
        assert!(!playback.advance_pending);
    }
    playback
        .event(Event::End {
            id: 2,
            result: Ok(()),
        })
        .unwrap();
    assert!(playback.snapshot.ended);
    assert!(playback.advance_pending);

    playback.advance_pending = false;
    playback.loaded = false;
    playback.event(Event::Eof(true)).unwrap();
    assert!(!playback.advance_pending);

    playback.loaded = true;
    playback.event(Event::Eof(true)).unwrap();
    assert!(playback.advance_pending);
}

#[test]
fn selected_external_subtitle_is_not_persisted() {
    let mut playback = ready();
    playback.snapshot.tracks = vec![
        TrackInfo {
            id: 1,
            kind: TrackKind::Audio,
            title: None,
            lang: Some("rus".into()),
            codec: None,
            selected: true,
            external: false,
            default: true,
        },
        TrackInfo {
            id: 1,
            kind: TrackKind::Subtitle,
            title: None,
            lang: Some("rus".into()),
            codec: None,
            selected: false,
            external: false,
            default: false,
        },
        TrackInfo {
            id: 2,
            kind: TrackKind::Subtitle,
            title: Some("External".into()),
            lang: None,
            codec: None,
            selected: true,
            external: true,
            default: false,
        },
    ];
    playback.snapshot.audio = Some(1);
    playback.snapshot.subtitle = Some(2);
    let checkpoint = playback.checkpoint(false);
    assert_eq!(checkpoint.audio_track.as_deref(), Some("1"));
    assert_eq!(checkpoint.subtitle_track, None);

    playback.snapshot.tracks[2].selected = false;
    playback.snapshot.tracks[1].selected = true;
    playback.snapshot.subtitle = Some(1);
    let checkpoint = playback.checkpoint(false);
    assert_eq!(checkpoint.subtitle_track.as_deref(), Some("1"));
}

#[test]
fn playback_scope_does_not_leak_through_legacy_resume_or_history() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("show");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Show S01E01.mkv"), b"first").unwrap();
    std::fs::write(folder.join("Show S01E02.mkv"), b"second").unwrap();
    let store = Store::open(profile.path().join("profile")).unwrap();
    let locator = folder.to_string_lossy().into_owned();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&locator]),
        &folder,
        "Show",
    )
    .unwrap();
    let source_id = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source_id, &folder).unwrap();
    store.apply_video_scan(&source_id, &scan).unwrap();
    let items = scan
        .files
        .iter()
        .map(|file| {
            (
                file,
                store
                    .video_playback_item(file.resume_key.as_bytes())
                    .unwrap()
                    .unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let checkpoint = |file: &crate::video::ScannedVideo,
                      scope: PlaybackScope,
                      position_ms: u64,
                      started_at_ms: u64| Checkpoint {
        key: *file.resume_key.as_bytes(),
        position_ms,
        watched_ms: position_ms,
        duration_ms: 60_000,
        ended: false,
        audio_track: None,
        subtitle_track: None,
        item: Some(
            store
                .video_playback_item(file.resume_key.as_bytes())
                .unwrap()
                .unwrap(),
        ),
        scope,
        started_at_ms,
    };
    checkpoint(items[0].0, PlaybackScope::default(), 30_000, 1_000)
        .save_to(&store)
        .unwrap();
    checkpoint(
        items[1].0,
        PlaybackScope::new("plex", "profile-1"),
        20_000,
        2_000,
    )
    .save_to(&store)
    .unwrap();

    let guest = store.video_continue("", "").unwrap();
    assert_eq!(guest.len(), 1, "{guest:?}");
    assert_eq!(guest[0].video, items[0].1.video);
    let account = store.video_continue("plex", "profile-1").unwrap();
    assert_eq!(account.len(), 1, "{account:?}");
    assert_eq!(account[0].video, items[1].1.video);
    assert_eq!(store.video_history("", "").unwrap().len(), 1);
    assert_eq!(store.video_history("plex", "profile-1").unwrap().len(), 1);
    assert_eq!(
        store
            .video_position(items[0].0.resume_key.as_bytes())
            .unwrap(),
        30_000
    );
    assert_eq!(
        store
            .video_position(items[1].0.resume_key.as_bytes())
            .unwrap(),
        0
    );

    let playback = |scope: PlaybackScope| Playback {
        settings: PlaybackSettings {
            scope,
            ..Default::default()
        },
        key: *items[0].0.resume_key.as_bytes(),
        item: Some(items[0].1.clone()),
        ..Default::default()
    };
    let mut account = playback(PlaybackScope::new("plex", "profile-1"));
    account.prepare_resume(&store).unwrap();
    assert_eq!(account.snapshot.position_ms, 0);
    assert_eq!(account.checkpoint(false).position_ms, 0);
    let mut guest = playback(PlaybackScope::default());
    guest.prepare_resume(&store).unwrap();
    assert_eq!(guest.snapshot.position_ms, 30_000);
    assert_eq!(guest.checkpoint(false).position_ms, 30_000);
}

#[test]
fn saving_the_same_checkpoint_twice_keeps_one_history_event() {
    let profile = tempfile::tempdir().unwrap();
    let folder = profile.path().join("library");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Simple S01E01.mkv"), b"video").unwrap();
    let store = Store::open(profile.path().join("profile")).unwrap();
    let locator = folder.to_string_lossy().into_owned();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&locator]),
        &folder,
        "Simple",
    )
    .unwrap();
    let source_id = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source_id, &folder).unwrap();
    store.apply_video_scan(&source_id, &scan).unwrap();
    let file = &scan.files[0];
    let item = store
        .video_playback_item(file.resume_key.as_bytes())
        .unwrap()
        .unwrap();
    let checkpoint = Checkpoint {
        key: *file.resume_key.as_bytes(),
        position_ms: 12_000,
        watched_ms: 12_000,
        duration_ms: 60_000,
        ended: false,
        audio_track: None,
        subtitle_track: None,
        item: Some(item),
        scope: PlaybackScope::default(),
        started_at_ms: 1_000,
    };
    checkpoint.save_to(&store).unwrap();
    checkpoint.save_to(&store).unwrap();
    let history = store.video_history("", "").unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].position_ms, 12_000);
}

fn wait_until(session: &Session, what: &str, done: impl Fn(&Snapshot) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(&session.snapshot()) {
        assert!(
            !matches!(session.snapshot().status, Status::Error(_)),
            "{what}: {:?}",
            session.snapshot()
        );
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:?}",
            session.snapshot()
        );
        thread::sleep(VIDEO_TICK);
    }
}

#[test]
#[ignore = "requires bundled libmpv, FFmpeg and software video rendering"]
fn bundled_mpv_lists_tracks_chapters_and_adds_external_subtitles() {
    let directory = tempfile::tempdir().unwrap();
    let media = generate_track_fixture(directory.path());
    let external = directory.path().join("external.srt");
    std::fs::write(
        &external,
        "1\n00:00:00,000 --> 00:00:05,000\nВнешний текст\n",
    )
    .unwrap();
    let profile = directory.path().join("profile");
    std::fs::create_dir_all(&profile).unwrap();
    let open = profile.clone();
    let session = Session::spawn(
        VideoSource::File(media),
        PlaybackSettings::default(),
        move || Store::open(&open),
        |_| {},
    )
    .unwrap();
    wait_until(&session, "video ready", |snapshot| {
        snapshot.status == Status::Ready && !snapshot.tracks.is_empty()
    });
    let snapshot = session.snapshot();
    let audio: Vec<_> = snapshot
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Audio)
        .collect();
    let subtitles: Vec<_> = snapshot
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Subtitle)
        .collect();
    assert_eq!(audio.len(), 2, "{snapshot:?}");
    assert!(!subtitles.is_empty(), "{snapshot:?}");
    assert_eq!(snapshot.chapters.len(), 2, "{snapshot:?}");
    assert_eq!(snapshot.chapters[1].position_ms, 2_000);
    assert!(!matches!(snapshot.hardware, HardwareDecode::Pending));

    let second = audio[1].id;
    assert!(session.send(Command::SelectAudio(Some(second))));
    wait_until(&session, "selected audio track", |snapshot| {
        snapshot.audio == Some(second)
    });

    assert!(session.send(Command::AddSubtitle(external)));
    wait_until(&session, "external subtitles", |snapshot| {
        snapshot
            .tracks
            .iter()
            .any(|track| track.kind == TrackKind::Subtitle && track.external)
            && snapshot.subtitle.is_some()
    });

    assert!(session.send(Command::SeekChapter(1)));
    wait_until(&session, "chapter seek", |snapshot| {
        snapshot.position_ms.abs_diff(2_000) <= 400
    });

    let finished = session.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }
    assert!(finished.is_closed());
    println!(
        "tracks: {} audio, {} subtitles, {} chapters; external subtitle selected; chapter seek at 2000 ms",
        audio.len(),
        subtitles.len(),
        snapshot.chapters.len()
    );
}

#[test]
#[ignore = "requires bundled libmpv, FFmpeg and software video rendering"]
fn bundled_mpv_advances_to_the_next_episode_and_records_completion() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("show");
    std::fs::create_dir_all(&folder).unwrap();
    generate_episode(&folder.join("Show S01E01.mkv"));
    generate_episode(&folder.join("Show S01E02.mkv"));
    let profile = root.path().join("profile");
    std::fs::create_dir_all(&profile).unwrap();
    let store = Store::open(&profile).unwrap();
    store.use_guest(|| Some(())).unwrap();
    let locator = folder.to_string_lossy().into_owned();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&locator]),
        &folder,
        "Show",
    )
    .unwrap();
    let source_id = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source_id, &folder).unwrap();
    store.apply_video_scan(&source_id, &scan).unwrap();
    let first = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E01.mkv"))
        .unwrap()
        .clone();
    let second = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E02.mkv"))
        .unwrap()
        .clone();
    let first_key = *first.resume_key.as_bytes();
    store.save_video_position(&first_key, 3_000).unwrap();

    let open = profile.clone();
    let session = Session::spawn(
        VideoSource::File(std::path::PathBuf::from(&first.locator)),
        PlaybackSettings::default(),
        move || Store::open(&open),
        |_| {},
    )
    .unwrap();
    wait_until(&session, "resumed position", |snapshot| {
        snapshot.status == Status::Ready
            && snapshot.duration_ms >= 5_000
            && snapshot.position_ms.abs_diff(3_000) <= 400
    });
    assert!(session.snapshot().next.is_some());
    assert!(session.send(Command::TogglePause));
    assert!(session.send(Command::Seek(5_900)));
    wait_until(&session, "next episode", |snapshot| {
        snapshot.next.is_none() && snapshot.status == Status::Ready
    });

    let detail = store
        .video_detail(&first.title_id, "", "")
        .unwrap()
        .unwrap();
    let episodes = detail
        .seasons
        .iter()
        .flat_map(|season| season.episodes.iter())
        .collect::<Vec<_>>();
    let completed = episodes.iter().find(|episode| episode.number == 1).unwrap();
    assert!(completed.completed, "{episodes:?}");
    assert_eq!(store.video_position(&first_key).unwrap(), 0);
    let history = store.video_history("", "").unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].video, first.id.as_str());
    assert!(history[0].completed);
    let checkpoint = session.checkpoint_on_quit().unwrap();
    checkpoint.save_to(&store).unwrap();
    let history = store.video_history("", "").unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].video, second.id.as_str());
    assert!(!history[0].completed);
    assert!(history[1].completed);

    let finished = session.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }
    assert!(finished.is_closed());
    println!("first episode completed and next episode started; watch history contains both");
}

#[test]
#[ignore = "requires bundled libmpv, FFmpeg and software video rendering"]
fn bundled_mpv_adds_external_subtitles_without_embedded_tracks_and_drops_them_on_reopen() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("library");
    std::fs::create_dir_all(&folder).unwrap();
    let media = folder.join("Simple.mkv");
    generate_episode(&media);
    let external = root.path().join("external.srt");
    std::fs::write(
        &external,
        "1\n00:00:00,000 --> 00:00:05,000\nВнешний текст\n",
    )
    .unwrap();
    let profile = root.path().join("profile");
    std::fs::create_dir_all(&profile).unwrap();
    let store = Store::open(&profile).unwrap();
    store.use_guest(|| Some(())).unwrap();
    let locator = folder.to_string_lossy().into_owned();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&locator]),
        &folder,
        "Library",
    )
    .unwrap();
    let source_id = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source_id, &folder).unwrap();
    store.apply_video_scan(&source_id, &scan).unwrap();
    let item = store
        .video_playback_item(scan.files[0].resume_key.as_bytes())
        .unwrap()
        .unwrap();
    let open = profile.clone();
    let session = Session::spawn(
        VideoSource::File(media.clone()),
        PlaybackSettings::default(),
        move || Store::open(&open),
        |_| {},
    )
    .unwrap();
    wait_until(&session, "video without subtitles", |snapshot| {
        snapshot.status == Status::Ready && !snapshot.tracks.is_empty()
    });
    assert!(
        !session
            .snapshot()
            .tracks
            .iter()
            .any(|track| track.kind == TrackKind::Subtitle)
    );
    assert!(!matches!(
        session.snapshot().hardware,
        HardwareDecode::Pending
    ));
    assert!(session.send(Command::AddSubtitle(external)));
    wait_until(
        &session,
        "external subtitle without embedded ones",
        |snapshot| {
            snapshot
                .tracks
                .iter()
                .any(|track| track.kind == TrackKind::Subtitle && track.external && track.selected)
        },
    );
    let external_id = session.snapshot().subtitle.unwrap();
    thread::sleep(VIDEO_TICK * 4);
    let checkpoint = session.checkpoint_on_quit().unwrap();
    checkpoint.save_to(&store).unwrap();
    let resume = store.video_playback_resume(&item, "", "").unwrap().unwrap();
    assert_eq!(resume.tracks.subtitle, None);
    let finished = session.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }

    let open = profile.clone();
    let reopened = Session::spawn(
        VideoSource::File(media),
        PlaybackSettings::default(),
        move || Store::open(&open),
        |_| {},
    )
    .unwrap();
    wait_until(
        &reopened,
        "reopened without external subtitle",
        |snapshot| snapshot.status == Status::Ready && !snapshot.tracks.is_empty(),
    );
    assert_ne!(reopened.snapshot().subtitle, Some(external_id));
    assert!(reopened.snapshot().subtitle.is_none());
    let finished = reopened.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }
    println!("external subtitle added without embedded tracks and not restored by id");
}

#[test]
#[ignore = "requires bundled libmpv, FFmpeg and software video rendering"]
fn bundled_mpv_three_episodes_do_not_skip_after_stale_end_events() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("show");
    std::fs::create_dir_all(&folder).unwrap();
    for (number, name) in [(1, "First"), (2, "Second"), (3, "Third")] {
        generate_episode(&folder.join(format!("Show S01E0{number} {name}.mkv")));
    }
    let profile = root.path().join("profile");
    std::fs::create_dir_all(&profile).unwrap();
    let store = Store::open(&profile).unwrap();
    store.use_guest(|| Some(())).unwrap();
    let locator = folder.to_string_lossy().into_owned();
    let source = crate::video::Source::local_folder(
        crate::video::SourceId::stable(&[&locator]),
        &folder,
        "Show",
    )
    .unwrap();
    let source_id = store.upsert_video_source(&source).unwrap();
    let scan = crate::video::scan_folder(&source_id, &folder).unwrap();
    store.apply_video_scan(&source_id, &scan).unwrap();
    let first = scan
        .files
        .iter()
        .find(|file| file.locator.ends_with("S01E01 First.mkv"))
        .unwrap()
        .clone();
    let title = first.title_id.clone();
    store
        .save_video_position(first.resume_key.as_bytes(), 3_000)
        .unwrap();

    let open = profile.clone();
    let session = Session::spawn(
        VideoSource::File(std::path::PathBuf::from(&first.locator)),
        PlaybackSettings::default(),
        move || Store::open(&open),
        |_| {},
    )
    .unwrap();
    wait_until(&session, "first episode resumed", |snapshot| {
        snapshot.status == Status::Ready
            && snapshot.duration_ms >= 5_000
            && snapshot.position_ms.abs_diff(3_000) <= 400
    });
    assert_eq!(
        session.snapshot().next.as_ref().map(|next| next.number),
        Some(2)
    );
    assert!(session.send(Command::TogglePause));
    assert!(session.send(Command::Seek(5_900)));
    wait_until(&session, "second episode started", |snapshot| {
        snapshot.status == Status::Ready
            && snapshot.title.as_deref() == Some("Second")
            && snapshot.next.as_ref().map(|next| next.number) == Some(3)
    });
    thread::sleep(Duration::from_millis(600));
    let snapshot = session.snapshot();
    assert_eq!(snapshot.title.as_deref(), Some("Second"));
    assert_eq!(snapshot.next.as_ref().map(|next| next.number), Some(3));

    let detail = store.video_detail(&title, "", "").unwrap().unwrap();
    let episodes = detail
        .seasons
        .iter()
        .flat_map(|season| season.episodes.iter())
        .collect::<Vec<_>>();
    assert!(
        episodes
            .iter()
            .find(|episode| episode.number == 1)
            .unwrap()
            .completed
    );
    assert!(
        !episodes
            .iter()
            .find(|episode| episode.number == 2)
            .unwrap()
            .completed
    );
    assert!(
        !episodes
            .iter()
            .find(|episode| episode.number == 3)
            .unwrap()
            .completed
    );
    assert_eq!(
        store
            .video_position(scan.files[1].resume_key.as_bytes())
            .unwrap(),
        0
    );

    let finished = session.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }
    assert!(finished.is_closed());
    println!("three episodes: first completed, second playing, third untouched");
}

fn ffmpeg(arguments: &[&std::ffi::OsStr]) {
    let output = std::process::Command::new("ffmpeg")
        .args(arguments)
        .output()
        .expect("ffmpeg is available");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn generate_track_fixture(directory: &Path) -> PathBuf {
    use std::ffi::OsStr;
    let media = directory.join("tracks.mkv");
    let subtitle = directory.join("subtitle.srt");
    std::fs::write(
        &subtitle,
        "1\n00:00:00,000 --> 00:00:05,000\nПервый текст\n",
    )
    .unwrap();
    let chapters = directory.join("chapters.txt");
    std::fs::write(
        &chapters,
        ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=2000\ntitle=Intro\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=2000\nEND=6000\ntitle=Main\n",
    )
    .unwrap();
    let mut arguments: Vec<&OsStr> = vec![
        OsStr::new("-hide_banner"),
        OsStr::new("-loglevel"),
        OsStr::new("error"),
        OsStr::new("-f"),
        OsStr::new("lavfi"),
        OsStr::new("-i"),
        OsStr::new("testsrc2=size=320x180:rate=24"),
        OsStr::new("-f"),
        OsStr::new("lavfi"),
        OsStr::new("-i"),
        OsStr::new("sine=frequency=440:sample_rate=48000"),
        OsStr::new("-f"),
        OsStr::new("lavfi"),
        OsStr::new("-i"),
        OsStr::new("sine=frequency=880:sample_rate=48000"),
    ];
    arguments.push(OsStr::new("-i"));
    arguments.push(subtitle.as_os_str());
    arguments.push(OsStr::new("-i"));
    arguments.push(chapters.as_os_str());
    for argument in [
        "-t",
        "6",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map",
        "2:a",
        "-map",
        "3:s",
        "-map_chapters",
        "4",
        "-c:v",
        "ffv1",
        "-c:a",
        "pcm_s16le",
        "-c:s",
        "srt",
        "-metadata:s:a:0",
        "language=rus",
        "-metadata:s:a:0",
        "title=Russian",
        "-metadata:s:a:1",
        "language=eng",
        "-metadata:s:a:1",
        "title=English",
        "-metadata:s:s:0",
        "language=rus",
    ] {
        arguments.push(OsStr::new(argument));
    }
    arguments.push(media.as_os_str());
    ffmpeg(&arguments);
    media
}

fn generate_episode(path: &Path) {
    use std::ffi::OsStr;
    ffmpeg(&[
        OsStr::new("-hide_banner"),
        OsStr::new("-loglevel"),
        OsStr::new("error"),
        OsStr::new("-f"),
        OsStr::new("lavfi"),
        OsStr::new("-i"),
        OsStr::new("testsrc2=size=320x180:rate=24"),
        OsStr::new("-f"),
        OsStr::new("lavfi"),
        OsStr::new("-i"),
        OsStr::new("sine=frequency=440:sample_rate=48000"),
        OsStr::new("-t"),
        OsStr::new("6"),
        OsStr::new("-c:v"),
        OsStr::new("ffv1"),
        OsStr::new("-c:a"),
        OsStr::new("pcm_s16le"),
        path.as_os_str(),
    ]);
}

#[cfg(windows)]
#[test]
fn closing_jellyfin_while_loading_stops_before_item_and_stream_requests() {
    use std::{io::Write, net::TcpListener};

    use crate::providers::{Capabilities, Credentials, Profile, ProviderId};

    const USER: &str = "0123456789abcdef0123456789abcdef";
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let provider = ProviderId::Jellyfin;
    let profile = Profile {
        id: format!("{address}#{USER}"),
        name: "Fixture user".into(),
    };
    let grant = crate::providers::Session {
        provider,
        profile: profile.clone(),
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
        credentials: Credentials::Jellyfin {
            server: address,
            device: "fixture-device".into(),
            access_token: "fixture-token".into(),
        },
    };
    assert!(store.use_account(&grant, || Some(()), || {}).unwrap());
    let account = store.preferred_account(provider).unwrap().unwrap();
    let settings = PlaybackSettings {
        scope: PlaybackScope::new(provider.as_str(), &profile.id),
        ..Default::default()
    };
    let worker_store = store.clone();
    let session = Session::spawn(
        VideoSource::Jellyfin {
            account,
            item: "abcdef0123456789abcdef0123456789".into(),
            resume_ms: 0,
        },
        settings,
        move || Ok(worker_store),
        |_| panic!("cancelled loading must not produce a frame"),
    )
    .unwrap();

    let mut socket = {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "Jellyfin request did not start");
                    thread::sleep(VIDEO_TICK);
                }
                Err(error) => panic!("Jellyfin fixture accept failed: {error}"),
            }
        }
    };
    prepare_fixture_socket(&socket).unwrap();
    let request = read_fixture_headers(&mut socket).unwrap().unwrap();
    assert!(request.starts_with("GET /Users/Me "));
    assert!(session.send(Command::Close));
    let body = format!(r#"{{"Id":"{USER}","Name":"Fixture user"}}"#);
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    )
    .unwrap();
    drop(socket);

    let deadline = Instant::now() + Duration::from_secs(8);
    while !session.finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }
    let follow_up = listener.accept();
    store
        .disconnect_account(provider, &profile.id, || Some(()))
        .unwrap();
    assert!(session.finished.is_closed());
    assert_eq!(session.snapshot().status, Status::Stopped(None));
    assert!(matches!(follow_up, Err(error) if error.kind() == std::io::ErrorKind::WouldBlock));
}
