use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Barrier,
};

use super::{super::declared_stream_quality, *};

fn stream(source: SoundSource, quality: Option<AudioQuality>) -> Resolved {
    Resolved {
        input: Input::Mpv {
            url: "fixture".to_owned(),
            headers: Vec::new(),
        },
        source,
        candidate: Candidate::Link,
        reason: String::new(),
        lease: None,
        account: None,
        metadata_account: None,
        statistics_eligible: true,
        quality,
    }
}

fn ready(source: SoundSource, quality: Option<AudioQuality>) -> Ready {
    Ready {
        selection: stream(source, quality),
        cache: None,
    }
}

#[test]
fn album_comparison_waits_for_the_better_parallel_candidate_and_cancels_slow_work() {
    let started = Arc::new(Barrier::new(3));
    let (cancel_observed, terminated) = mpsc::channel();
    let winner = compete(
        Vec::new(),
        vec![0, 1, 2],
        &AtomicBool::new(false),
        Duration::from_millis(350),
        move |index, stop| {
            started.wait();
            match index {
                0 => Ok(ready(
                    SoundSource::Stream(ProviderId::YandexMusic),
                    declared_stream_quality(Some("mp3"), Some(320)),
                )),
                1 => {
                    thread::sleep(Duration::from_millis(10));
                    Ok(ready(
                        SoundSource::Download(ProviderId::Jellyfin),
                        Some(AudioQuality::new("flac".into(), Some(900_000), 48_000)),
                    ))
                }
                _ => {
                    while !stop.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    let _ = cancel_observed.send(());
                    Err(Problem::media("cancelled fixture"))
                }
            }
        },
    );
    assert_eq!(
        winner.best.unwrap().1.source,
        SoundSource::Download(ProviderId::Jellyfin)
    );
    terminated.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn album_without_any_ready_source_at_deadline_still_accepts_a_working_stream() {
    let winner = compete(
        Vec::new(),
        vec![()],
        &AtomicBool::new(false),
        Duration::ZERO,
        |(), _| Ok(ready(SoundSource::Stream(ProviderId::Jellyfin), None)),
    );
    assert_eq!(
        winner.best.unwrap().1.source,
        SoundSource::Stream(ProviderId::Jellyfin)
    );
}

#[test]
fn rejected_source_leaves_ready_audio_and_unknown_container_has_no_rank() {
    assert!(declared_stream_quality(Some("mp4"), None).is_none());
    let cached = stream(
        SoundSource::Cached,
        Some(AudioQuality::new("flac".into(), Some(780_000), 44_100)),
    );
    let winner = compete(
        vec![cached],
        vec![false, true],
        &AtomicBool::new(false),
        Duration::from_secs(1),
        |fails, _| {
            if fails {
                Err(Problem::media("unavailable fixture"))
            } else {
                Ok(ready(
                    SoundSource::Stream(ProviderId::YandexMusic),
                    declared_stream_quality(Some("opus"), Some(256)),
                ))
            }
        },
    );
    assert_eq!(winner.best.unwrap().1.source, SoundSource::Cached);
    assert_eq!(winner.problems.len(), 1);
}

#[test]
#[ignore = "requires libmpv beside the test executable"]
fn album_compares_quality_from_two_real_http_audio_streams() {
    let (low, low_server) = serve_wave(22_050, Duration::ZERO);
    let (high, high_server) = serve_wave(48_000, Duration::from_millis(80));
    let competition = compete(
        Vec::new(),
        vec![(low, ProviderId::YandexMusic), (high, ProviderId::Jellyfin)],
        &AtomicBool::new(false),
        COMPARISON_WINDOW,
        |(url, provider), stop| {
            let quality =
                stream_quality(&url, &[], stop).ok_or_else(|| Problem::media("probe failed"))?;
            println!("{provider:?}: {}", quality.label());
            Ok(ready(SoundSource::Stream(provider), Some(quality)))
        },
    );
    low_server.join().unwrap();
    high_server.join().unwrap();
    assert!(competition.problems.is_empty());
    let (_, winner) = competition.best.unwrap();
    assert_eq!(winner.source, SoundSource::Stream(ProviderId::Jellyfin));
    assert_eq!(winner.quality.unwrap().sample_rate_hz, 48_000);
}

fn serve_wave(rate: u32, delay: Duration) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "no audio request");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap() != 0 && !line.trim().is_empty() {
            line.clear();
        }
        thread::sleep(delay);
        let size = rate * 4;
        let mut wav = Vec::with_capacity(44 + size as usize);
        wav.extend(b"RIFF");
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend([1, 0, 1, 0]); // PCM, mono
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 2).to_le_bytes());
        wav.extend([2, 0, 16, 0]); // block alignment and bits per sample
        wav.extend(b"data");
        wav.extend(size.to_le_bytes());
        for frame in 0..size / 2 {
            let t = f64::from(frame) / f64::from(rate);
            let sample = (12_000. * (t * 440. * std::f64::consts::TAU).sin()) as i16;
            wav.extend(sample.to_le_bytes());
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            wav.len()
        )
        .unwrap();
        let _ = stream.write_all(&wav);
    });
    (format!("http://{address}/tone.wav"), worker)
}
