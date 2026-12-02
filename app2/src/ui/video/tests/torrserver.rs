use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
};

use super::*;

const TEST: &str =
    "ui::video::tests::torrserver::native_torrserver_stream_restores_and_stops_offline";
const FIXTURE: &str = "MEDIADEKA_TORRSERVER_VIDEO_FIXTURE";
const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
#[ignore = "requires native Windows desktop, bundled libmpv and FFmpeg on PATH"]
fn native_torrserver_stream_restores_and_stops_offline() {
    if let Some(path) = env::var_os(FIXTURE) {
        let server = Fixture::start(PathBuf::from(path), false, false);
        let evidence = env::var_os("MEDIADEKA_TORRSERVER_VIDEO_EVIDENCE").map(PathBuf::from);
        let result = Arc::new(Mutex::new(None));
        let completed = Arc::clone(&result);
        application()
            .with_quit_mode(QuitMode::Explicit)
            .run(move |cx| {
                cx.spawn(async move |cx| {
                    let outcome = check_stream(cx, server, evidence.as_deref()).await;
                    *completed.lock().unwrap() = Some(outcome);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        result.lock().unwrap().take().unwrap().unwrap();
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let video = profile.path().join("stream.mp4");
    let output = Process::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-t",
            "12",
            "-c:v",
            "mpeg4",
            "-movflags",
            "+faststart",
        ])
        .arg(&video)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Process::new(env::current_exe().unwrap())
        .args([TEST, "--exact", "--ignored", "--nocapture"])
        .env(FIXTURE, &video)
        .env("MEDIADEKA_PROFILE_DIR", profile.path())
        .output()
        .unwrap();
    let log = [output.stdout, output.stderr].concat();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&log));
    println!("{}", String::from_utf8_lossy(&log));
}

#[test]
#[ignore = "requires isolated local TorrServer fixture, native Windows desktop and bundled libmpv"]
fn native_real_torrserver_restores_seek() {
    const URL: &str = "MEDIADEKA_REAL_TORRSERVER_URL";
    const CHILD: &str = "MEDIADEKA_REAL_TORRSERVER_CHILD";
    let input = env::var(URL).expect("explicit isolated loopback fixture URL required");
    let parsed = url::Url::parse(&input).unwrap();
    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    let stream = TorrServerStream::parse(&input).expect("valid TorrServer stream");
    if env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        let output = Process::new(env::current_exe().unwrap())
            .args([
                "ui::video::tests::torrserver::native_real_torrserver_restores_seek",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", profile.path())
            .output()
            .unwrap();
        let log = [output.stdout, output.stderr].concat();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&log));
        println!("{}", String::from_utf8_lossy(&log));
        return;
    }
    let result = Arc::new(Mutex::new(None));
    let completed = result.clone();
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                let outcome = check_real_stream(cx, stream).await;
                *completed.lock().unwrap() = Some(outcome);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result.lock().unwrap().take().unwrap().unwrap();
}

async fn check_real_stream(cx: &mut AsyncApp, stream: TorrServerStream) -> gpui::Result<()> {
    let main = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 800.,
                height: 400.,
                reduced_motion: true,
            },
        )
    })?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let video = open_stream(main, cx, stream.clone(), deadline).await?;
    wait(cx, deadline, "real stream frame", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.status == Status::Ready && view.picture.read(cx).frame_size().is_some()
        })
    })
    .await?;
    let shown = video.update(cx, |view, _, cx| {
        assert!(view.status.seekable);
        let shown = view.picture.read(cx).stats().shown;
        view.seek(SEEK, cx);
        shown
    })?;
    wait(cx, deadline, "real stream seek", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.position_ms.abs_diff(5500) <= 150
                && view.picture.read(cx).stats().shown > shown
        })
    })
    .await?;
    close(video, cx, deadline).await?;
    let reopened = open_stream(main, cx, stream, deadline).await?;
    wait(cx, deadline, "real stream restore", |cx| {
        reopened.update(cx, |view, _, _| {
            view.status.status == Status::Ready
                && view.status.paused
                && view.status.position_ms.abs_diff(5500) <= 150
        })
    })
    .await?;
    close(reopened, cx, deadline).await?;
    println!("Real loopback TorrServer frame, confirmed seek and restore passed.");
    Ok(())
}

struct Fixture {
    address: std::net::SocketAddr,
    stopped: Arc<AtomicBool>,
    ranges: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
    unsafe_requests: Arc<AtomicUsize>,
    arm_seek_stall: Arc<AtomicBool>,
    stalled_range: Arc<AtomicBool>,
    stalled_offset: Arc<AtomicUsize>,
    thread: Option<thread::JoinHandle<()>>,
    media: PathBuf,
}

impl Fixture {
    fn start(path: PathBuf, stall: bool, stall_after_prefix: bool) -> Self {
        let bytes = Arc::new(fs::read(&path).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let ranges = Arc::new(AtomicUsize::new(0));
        let connections = Arc::new(AtomicUsize::new(0));
        let unsafe_requests = Arc::new(AtomicUsize::new(0));
        let arm_seek_stall = Arc::new(AtomicBool::new(false));
        let stalled_range = Arc::new(AtomicBool::new(false));
        let stalled_offset = Arc::new(AtomicUsize::new(0));
        let shutdown = stopped.clone();
        let range_count = ranges.clone();
        let accepted = connections.clone();
        let unsafe_count = unsafe_requests.clone();
        let armed = arm_seek_stall.clone();
        let blocked = stalled_range.clone();
        let blocked_offset = stalled_offset.clone();
        let thread = thread::spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((socket, _)) => {
                        accepted.fetch_add(1, Ordering::Release);
                        let bytes = bytes.clone();
                        let ranges = range_count.clone();
                        let stopped = shutdown.clone();
                        let unsafe_count = unsafe_count.clone();
                        let armed = armed.clone();
                        let blocked = blocked.clone();
                        let blocked_offset = blocked_offset.clone();
                        thread::spawn(move || {
                            if stall {
                                while !stopped.load(Ordering::Acquire) {
                                    thread::sleep(Duration::from_millis(10));
                                }
                            } else {
                                serve(
                                    socket,
                                    &bytes,
                                    ServeContext {
                                        ranges: &ranges,
                                        unsafe_requests: &unsafe_count,
                                        stopped: &stopped,
                                        stall_after_prefix,
                                        armed: &armed,
                                        blocked: &blocked,
                                        blocked_offset: &blocked_offset,
                                    },
                                );
                            }
                        });
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            address,
            stopped,
            ranges,
            connections,
            unsafe_requests,
            arm_seek_stall,
            stalled_range,
            stalled_offset,
            thread: Some(thread),
            media: path,
        }
    }

    fn url(&self) -> String {
        format!("http://{}/stream?link={HASH}&index=1&play", self.address)
    }

    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ServeContext<'a> {
    ranges: &'a AtomicUsize,
    unsafe_requests: &'a AtomicUsize,
    stopped: &'a AtomicBool,
    stall_after_prefix: bool,
    armed: &'a AtomicBool,
    blocked: &'a AtomicBool,
    blocked_offset: &'a AtomicUsize,
}

fn serve(mut socket: TcpStream, data: &[u8], context: ServeContext<'_>) {
    let ServeContext {
        ranges,
        unsafe_requests,
        stopped,
        stall_after_prefix,
        armed,
        blocked,
        blocked_offset,
    } = context;
    let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    while request.len() < 16384 && !request.ends_with(b"\r\n\r\n") {
        match socket.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(count) => request.extend_from_slice(&buffer[..count]),
        }
    }
    let text = String::from_utf8_lossy(&request);
    let expected = format!("/stream?link={HASH}&index=1&play");
    let target = text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1));
    let secrets = text.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(key, _)| {
            key.eq_ignore_ascii_case("authorization") || key.eq_ignore_ascii_case("cookie")
        })
    });
    if target != Some(expected.as_str()) || secrets {
        unsafe_requests.fetch_add(1, Ordering::Relaxed);
    }
    let range = text.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case("range").then_some(value.trim())
    });
    let (start, end) = range
        .and_then(|value| {
            let (start, end) = value.strip_prefix("bytes=")?.split_once('-')?;
            let start = start.parse::<usize>().ok()?;
            let end = if end.is_empty() {
                data.len().checked_sub(1)?
            } else {
                end.parse::<usize>().ok()?.min(data.len().checked_sub(1)?)
            };
            (start <= end && end < data.len()).then_some((start, end))
        })
        .unwrap_or((0, data.len() - 1));
    let partial = range.is_some();
    if partial {
        ranges.fetch_add(1, Ordering::Relaxed);
    }
    if stall_after_prefix && armed.load(Ordering::Acquire) && partial && start > 131072 {
        blocked_offset.store(start, Ordering::Release);
        blocked.store(true, Ordering::Release);
        while !stopped.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
        }
        return;
    }
    let status = if partial {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let content_range = if partial {
        format!("Content-Range: bytes {start}-{end}/{}\r\n", data.len())
    } else {
        String::new()
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n{content_range}Connection: close\r\n\r\n",
        end - start + 1
    );
    let _ = socket.write_all(header.as_bytes());
    if !text.starts_with("HEAD ") {
        let body = &data[start..=end];
        if stall_after_prefix && body.len() > 131072 {
            let _ = socket.write_all(&body[..131072]);
            while !stopped.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(10));
            }
        } else {
            let _ = socket.write_all(body);
        }
    }
}

async fn check_stream(
    cx: &mut AsyncApp,
    mut server: Fixture,
    evidence: Option<&Path>,
) -> gpui::Result<()> {
    if let Some(path) = evidence {
        fs::create_dir_all(path)?;
    }
    let main = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 800.,
                height: 400.,
                reduced_motion: true,
            },
        )
    })?;
    let stream = TorrServerStream::parse(&server.url()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(45);
    let video = open_stream(main, cx, stream.clone(), deadline).await?;
    wait(cx, deadline, "network frame", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.status == Status::Ready && view.picture.read(cx).frame_size().is_some()
        })
    })
    .await?;
    let first = capture(video, cx, evidence, "torrserver-open")?;
    let shown = video.update(cx, |view, _, cx| {
        assert!(view.status.seekable);
        let shown = view.picture.read(cx).stats().shown;
        view.seek(SEEK, cx);
        shown
    })?;
    wait(cx, deadline, "network seek", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.position_ms.abs_diff(5500) <= 150
                && view.picture.read(cx).stats().shown > shown
        })
    })
    .await?;
    assert_ne!(first, capture(video, cx, evidence, "torrserver-seek")?);
    close(video, cx, deadline).await?;
    for attempt in 1..=3 {
        let reopened = open_stream(main, cx, stream.clone(), deadline).await?;
        wait(cx, deadline, "network restore", |cx| {
            reopened.update(cx, |view, _, _| {
                view.status.status == Status::Ready
                    && view.status.paused
                    && view.status.position_ms.abs_diff(5500) <= 150
            })
        })
        .await
        .inspect_err(|_error| {
            if let Ok(status) = reopened.update(cx, |view, _, _| view.status.clone()) {
                eprintln!("network restore attempt {attempt} last status: {status:?}");
            }
        })?;
        println!("network restore {attempt}: confirmed position 5.5 seconds");
        close(reopened, cx, deadline).await?;
    }
    assert!(server.ranges.load(Ordering::Relaxed) > 0);
    assert_eq!(server.unsafe_requests.load(Ordering::Relaxed), 0);
    let mut stalled = Fixture::start(server.media.clone(), true, false);
    let waiting = open_stream(
        main,
        cx,
        TorrServerStream::parse(&stalled.url()).unwrap(),
        deadline,
    )
    .await?;
    wait(cx, deadline, "stalled request", |_| {
        Ok(stalled.connections.load(Ordering::Acquire) > 0)
    })
    .await?;
    close(waiting, cx, Instant::now() + Duration::from_secs(8)).await?;
    stalled.stop();
    let mut seek_stall = Fixture::start(server.media.clone(), false, true);
    let seeking = open_stream(
        main,
        cx,
        TorrServerStream::parse(&seek_stall.url()).unwrap(),
        deadline,
    )
    .await?;
    wait(cx, deadline, "frame before stalled seek", |cx| {
        seeking.update(cx, |view, _, cx| {
            view.status.status == Status::Ready && view.picture.read(cx).frame_size().is_some()
        })
    })
    .await?;
    seek_stall.arm_seek_stall.store(true, Ordering::Release);
    seeking.update(cx, |view, _, cx| {
        assert!(view.status.seekable);
        view.seek(10.5, cx);
    })?;
    wait(cx, deadline, "stalled seek range", |_| {
        Ok(seek_stall.stalled_range.load(Ordering::Acquire))
    })
    .await?;
    println!(
        "stalled seek Range offset {}",
        seek_stall.stalled_offset.load(Ordering::Acquire)
    );
    close(seeking, cx, Instant::now() + Duration::from_secs(8)).await?;
    seek_stall.stop();
    server.stop();
    let unavailable = open_stream(main, cx, stream, deadline).await?;
    wait(cx, deadline, "offline failure", |cx| {
        unavailable.update(cx, |view, _, _| {
            matches!(view.status.status, Status::Error(_))
        })
    })
    .await?;
    close(unavailable, cx, deadline).await?;
    println!(
        "TorrServer-shaped HTTP stream decoded and restored a seek; stalled opening and seek cancelled and offline opening failed cleanly."
    );
    Ok(())
}

async fn open_stream(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    stream: TorrServerStream,
    deadline: Instant,
) -> gpui::Result<WindowHandle<VideoWindow>> {
    main.update(cx, |view, window, cx| {
        view.local_video.window = None;
        view.open_torrserver_video(stream, window, cx);
    })?;
    let mut opened = None;
    wait(cx, deadline, "network video window", |cx| {
        opened = main.update(cx, |view, _, _| view.local_video.window)?;
        Ok(opened.is_some())
    })
    .await?;
    Ok(opened.unwrap())
}
