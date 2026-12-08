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
#[cfg(unix)]
fn prepare_fixture_socket(socket: &std::net::TcpStream) -> std::io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))
}

#[cfg(unix)]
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
        HardwareDecode::report(None, None, None),
        HardwareDecode::Unavailable
    );
    assert_eq!(
        HardwareDecode::report(Some("no"), Some(false), None),
        HardwareDecode::Unavailable
    );
    assert_eq!(
        HardwareDecode::report(Some("d3d11va"), Some(false), Some("")),
        HardwareDecode::Unavailable
    );
    assert_eq!(
        HardwareDecode::report(Some("d3d11va"), Some(true), Some("auto")),
        HardwareDecode::Active {
            decoder: "d3d11va".into(),
            interop: Some("auto".into())
        }
    );
    assert_eq!(
        HardwareDecode::report(Some("videotoolbox"), None, None),
        HardwareDecode::Active {
            decoder: "videotoolbox".into(),
            interop: None
        }
    );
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
    };
    finished.save_to(&store).unwrap();
    assert_eq!(store.video_position(&finished.key).unwrap(), 0);
    assert!(store.video_continue("", "").unwrap().is_empty());
    assert_eq!(store.video_playback_tracks(&item, "", "").unwrap(), tracks);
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
    };
    in_progress.save_to(&store).unwrap();
    let rows = store.video_continue("", "").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].position_ms, 30_000);
    assert_eq!(rows[0].duration_ms, 60_000);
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
    let session =
        Session::spawn(VideoSource::File(media), move || Store::open(&open), |_| {}).unwrap();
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
    let first_key = *first.resume_key.as_bytes();
    store.save_video_position(&first_key, 3_000).unwrap();

    let open = profile.clone();
    let session = Session::spawn(
        VideoSource::File(std::path::PathBuf::from(&first.locator)),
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

    let finished = session.shutdown();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !finished.is_closed() && Instant::now() < deadline {
        thread::sleep(VIDEO_TICK);
    }
    assert!(finished.is_closed());
    println!("first episode completed and next episode started from its saved position");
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
