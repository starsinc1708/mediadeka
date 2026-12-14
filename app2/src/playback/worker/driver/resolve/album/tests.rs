use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Barrier,
};

use super::{super::declared_stream_quality, *};

#[test]
fn private_album_track_with_equal_ids_requires_its_own_queue_profile() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let db = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
    db.execute_batch(
        "INSERT INTO account VALUES
            ('opensubsonic', 'one', 'One',
                '{\"home\":false,\"profile_selection\":false,\"device_code\":false}', 'one'),
            ('opensubsonic', 'two', 'Two',
                '{\"home\":false,\"profile_selection\":false,\"device_code\":false}', 'two');
         INSERT INTO account_source VALUES ('opensubsonic', 'one');",
    )
    .unwrap();
    let provider = ProviderId::OpenSubsonic;
    let id = "shared-track-id".to_owned();
    let mut entry = crate::playback::tests::entry(
        0,
        Some(crate::playlist::Media::Provider {
            provider,
            id: id.clone(),
        }),
    );
    entry.track.id.clone_from(&id);
    let mut request = Resolve {
        generation: 1,
        entry,
        room_account: None,
        cancelled: Arc::new(AtomicBool::new(false)),
        rejected: Vec::new(),
        setup_failed: false,
        prefetched: None,
        prefer_uncensored: false,
        preference: crate::playback::SourcePreference::Automatic,
    };
    let playlist = |provider, profile: Option<&str>| PlaylistKey::Source {
        provider,
        profile: profile.map(str::to_owned),
        id: crate::model::scoped_key(crate::model::ObjectKind::Album, "shared-album-id"),
    };
    let candidate = |profile: &str| Candidate::Provider {
        provider,
        profile: profile.into(),
        id: id.clone(),
    };
    for (queue_provider, bound) in [(provider, None), (ProviderId::Jellyfin, Some("two"))] {
        request.entry.playlist = playlist(queue_provider, bound);
        assert!(is_entry(&request.entry));
        assert!(!request.entry.is_playable());
        assert!(matches!(
            super::super::resolve(&request, || Ok(store.clone()), || panic!("unexpected download")),
            Err(Failure::Track(message)) if message.starts_with("Для записи OpenSubsonic не указан профиль.")
        ));
    }

    for (bound, other) in [("one", "two"), ("two", "one")] {
        db.execute(
            "UPDATE account_source SET profile_id = ?1 WHERE provider = 'opensubsonic'",
            [bound],
        )
        .unwrap();
        request.entry.playlist = playlist(provider, Some(bound));
        assert!(request.entry.is_playable());
        request.rejected = vec![(
            candidate(bound),
            format!("Трек отклонён для профиля {bound}."),
        )];
        assert!(matches!(
            super::super::resolve(&request, || Ok(store.clone()), || panic!("unexpected download")),
            Err(Failure::Track(message)) if message == format!(
                "Трек отклонён для профиля {bound}. · Не удалось получить оригинал OpenSubsonic."
            )
        ));
        let mut decision = Decision::new(&request.cancelled, &[], false, Preparation::Playback);
        assert!(matches!(
            decision.direct(
                &store,
                &request.entry,
                candidate(other),
                "fixture",
                &mut None
            ),
            Ok(None)
        ));
        assert!(decision.notes.is_empty());
    }
}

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
        file_guard: None,
        account: None,
        metadata_account: None,
        statistics_eligible: true,
        quality,
        content_version: crate::model::ContentVersion::Unknown,
        fallback: None,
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
        None,
        SourcePriority::Automatic,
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
        None,
        SourcePriority::Automatic,
        |(), _| Ok(ready(SoundSource::Stream(ProviderId::Jellyfin), None)),
    );
    assert_eq!(
        winner.best.unwrap().1.source,
        SoundSource::Stream(ProviderId::Jellyfin)
    );
}

#[test]
fn internal_preference_keeps_exact_originals_and_bounds_fallback() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let cancelled = AtomicBool::new(false);
    let provider = ProviderId::Jellyfin;
    let source = Candidate::Provider {
        provider,
        profile: "test-profile".into(),
        id: "exact-track".into(),
    };
    let rejected = [(source.clone(), "Unavailable direct stream".into())];
    let mut decision = Decision::new(&cancelled, &rejected, false, Preparation::Playback);
    let jobs = source_jobs(
        &store,
        [(source.clone(), "exact fixture")],
        &mut decision,
        None,
    );
    assert!(matches!(
        jobs.as_slice(),
        [Job::Original { source: queued, candidate: Candidate::AlbumDownload { profile, id, .. }, .. }]
            if queued == &source && profile == "test-profile" && id == "exact-track"
    ));

    let original = compete(
        vec![stream(SoundSource::Soloist, None)],
        jobs,
        &cancelled,
        Duration::from_secs(2),
        Some(Duration::from_secs(2)),
        SourcePriority::PreferInternal,
        move |_, _| Ok(ready(SoundSource::Download(provider), None)),
    );
    assert_eq!(
        original.best.unwrap().1.source,
        SoundSource::Download(provider)
    );

    let internal = SoundSource::Stream(provider);
    for (priority, expected) in [
        (SourcePriority::Automatic, SoundSource::Soloist),
        (SourcePriority::PreferInternal, internal),
    ] {
        let winner = compete(
            vec![stream(SoundSource::Soloist, None), stream(internal, None)],
            Vec::new(),
            &cancelled,
            Duration::ZERO,
            None,
            priority,
            |(), _| unreachable!(),
        );
        assert_eq!(winner.best.unwrap().1.source, expected);
    }

    let (observed, stopped) = mpsc::channel();
    let fallback = compete(
        Vec::new(),
        vec![()],
        &cancelled,
        Duration::ZERO,
        Some(Duration::ZERO),
        SourcePriority::PreferInternal,
        move |(), stop| {
            while !stop.load(Ordering::Acquire) {
                thread::yield_now();
            }
            observed.send(()).unwrap();
            Err(Problem::media("pending source cancelled"))
        },
    );
    assert!(fallback.best.is_none());
    stopped.recv_timeout(Duration::from_secs(2)).unwrap();
    let external = compete(
        vec![stream(SoundSource::Soloist, None)],
        vec![()],
        &cancelled,
        Duration::from_secs(2),
        None,
        SourcePriority::PreferInternal,
        |(), _| Err(Problem::media("internal source declined")),
    );
    assert_eq!(external.best.unwrap().1.source, SoundSource::Soloist);
}

#[test]
fn album_keeps_confirmed_lossless_over_higher_bitrate_unclassified_wavpack() {
    let source = SoundSource::Stream(ProviderId::YandexMusic);
    for priority in [SourcePriority::Automatic, SourcePriority::PreferQuality] {
        let selection = |options| {
            compete(
                options,
                Vec::new(),
                &AtomicBool::new(false),
                Duration::ZERO,
                None,
                priority,
                |(), _| unreachable!(),
            )
            .best
            .unwrap()
            .1
            .source
        };
        let ambiguous = || stream(source, declared_stream_quality(Some("wavpack"), Some(1500)));
        let cached = || {
            stream(
                SoundSource::Cached,
                Some(AudioQuality::new("flac".into(), Some(600_000), 44_100)),
            )
        };
        assert_eq!(selection(vec![ambiguous(), cached()]), SoundSource::Cached);
        assert_eq!(selection(vec![cached(), ambiguous()]), SoundSource::Cached);
        assert_eq!(selection(vec![ambiguous()]), source);
    }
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
        None,
        SourcePriority::Automatic,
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
        None,
        SourcePriority::Automatic,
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
