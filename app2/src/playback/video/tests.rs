use super::*;

#[test]
fn seek_keeps_checkpoint_until_the_latest_position_reply() {
    let key = [1; 32];
    let mut playback = ready();
    playback.event(Event::Position(3.)).unwrap();
    playback.update_checkpoint(key);

    assert_eq!(playback.seek(5200), Some(SeekAction::Seek(5200)));
    assert_eq!(playback.event(Event::Restarted).unwrap(), None);
    playback.event(Event::Seek).unwrap();
    playback.event(Event::Position(5.2)).unwrap();
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 3000);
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
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 3000);

    playback.event(Event::Seek).unwrap();
    playback.event(Event::Position(8.2)).unwrap();
    playback.event(Event::Restarted).unwrap();
    playback.event(Event::VideoPosition(Ok(9.))).unwrap();
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 9000);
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
    mpv.video_command(&["loadfile", fixture.to_str().unwrap(), "replace"])
        .unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::Restarted)
    });
    playback.seek(1000).unwrap().send(&mpv).unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::VideoPosition(_))
    });
    playback.update_checkpoint(key);
    assert_eq!(playback.snapshot.checkpoint.unwrap().position_ms, 3000);

    playback.seek(5200).unwrap().send(&mpv).unwrap();
    until_event(&mpv, &mut video, &mut playback, |event| {
        matches!(event, Event::Seek)
    });
    playback.event(Event::Position(5.2)).unwrap();
    playback.update_checkpoint(key);
    let before = playback.snapshot.checkpoint.unwrap();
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
    playback.update_checkpoint(key);
    let after = playback.snapshot.checkpoint.unwrap();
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
#[test]
#[ignore = "requires packaged libmpv with network and software video support"]
fn unix_network_video_uses_relay_and_confirms_seek() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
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
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
                if socket.read_exact(&mut byte).is_err() {
                    break;
                }
                request.push(byte[0]);
            }
            let text = String::from_utf8(request).unwrap();
            assert!(text.starts_with("GET /stream?link="));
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
        "packaged libmpv network relay: frame, Range and confirmed seek 6000 ms; direct opener rejected"
    );
}
