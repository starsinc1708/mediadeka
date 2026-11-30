use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

use crate::{
    playback::quality,
    playlist::{Media, PlaylistKey},
    providers::{Capabilities, Credentials, Profile, ProviderId, Session},
    storage::Store,
};

use super::{Playback, SoundSource, Status, entry};

#[test]
#[ignore = "requires libmpv 2.3+, a native audio output, and a disposable profile"]
fn native_audio_transport_and_http_stream() {
    let output =
        std::env::var("MEDIADEKA_AUDIO_EXPECTED_OUTPUT").expect("expected mpv audio driver");
    assert!(!output.is_empty() && output != "null" && output != "pcm");
    let profile = std::env::var_os("MEDIADEKA_PROFILE_DIR").expect("disposable profile directory");
    let store = Store::open(std::path::Path::new(&profile)).unwrap();
    assert!(store.listening_history().unwrap().is_empty());

    let fixture = tempfile::tempdir().unwrap();
    let wave = wave();
    let local = fixture.path().join("Mediadeka native audio.wav");
    fs::write(&local, &wave).unwrap();
    let decoded = quality::validate(&local, Some(8), &AtomicBool::new(false)).unwrap();
    assert_eq!(decoded.sample_rate_hz, 48_000);
    let local_entry = |index| entry(index, Some(Media::File(local.clone())));

    let mut player = Playback::new();
    player.request_devices();
    wait_for(&mut player, "device list", |p| !p.devices().is_empty());
    assert_eq!(player.audio_device(), "auto");
    player.set_volume(0.35);
    wait_for(&mut player, "volume", |p| (p.volume() - 0.35).abs() < 0.001);
    player.play(vec![local_entry(0), local_entry(1)], 0);
    playing(&mut player, &output, SoundSource::LocalFile);
    let local_peak = monitor_signal();
    store
        .record_sound(&player.take_sound_started().unwrap())
        .unwrap();
    assert_eq!(
        store.listening_history().unwrap()[0].source,
        SoundSource::LocalFile
    );

    player.toggle_pause();
    wait_for(&mut player, "paused", |p| p.status() == &Status::Paused);
    let paused = player.position();
    thread::sleep(Duration::from_millis(220));
    player.poll();
    assert!((player.position() - paused).abs() < 0.1);
    assert!(player.seekable());
    player.seek(3.2);
    wait_for(&mut player, "seek to 3.2 seconds", |p| {
        (p.position() - 3.2).abs() < 0.25
    });
    assert_eq!(player.status(), &Status::Paused);
    player.toggle_pause();
    wait_for(&mut player, "resume from seek", |p| {
        p.status() == &Status::Playing && p.position() > 3.45
    });
    player.next();
    wait_for(&mut player, "next queue item", |p| {
        p.status() == &Status::Playing
            && p.current().is_some_and(|entry| entry.index == 1)
            && p.position() > 0.15
    });

    let unavailable = fixture.path().join("missing.wav");
    player.play(vec![entry(2, Some(Media::File(unavailable)))], 0);
    wait_for(&mut player, "missing local file", |p| {
        matches!(p.status(), Status::Failed(_))
    });

    let (url, server) = serve_wave(wave, "/audio.wav".into());
    player.play(vec![entry(3, Some(Media::Url(url)))], 0);
    playing(&mut player, &output, SoundSource::Link);
    let stream_peak = monitor_signal();
    server.join().unwrap();
    store
        .record_sound(&player.take_sound_started().unwrap())
        .unwrap();
    let history = store.listening_history().unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].source, SoundSource::Link);

    println!(
        "audio driver={output}, decoded={}, devices={}, local monitor peak={local_peak:?}, HTTP monitor peak={stream_peak:?}",
        decoded.label(),
        player.devices().len()
    );
}

#[test]
#[ignore = "requires libmpv, a native audio output, and a disposable unlocked keyring"]
fn native_jellyfin_plays_authenticated_stream_from_saved_profile() {
    let output =
        std::env::var("MEDIADEKA_AUDIO_EXPECTED_OUTPUT").expect("expected mpv audio driver");
    let store = Store::open_default().unwrap();
    assert!(
        store.accounts().unwrap().is_empty(),
        "use an empty test profile"
    );
    let id = "4993314984b04e50aae8065d75d206ee";
    let account = "desktop-audio-fixture-account";
    let fixture_key = "isolated-jellyfin-fixture-key";
    let route = format!("/Audio/{id}/stream?static=true&api_key={fixture_key}");
    let (server_address, server) = serve_wave(wave(), route);
    let provider = ProviderId::Jellyfin;
    let session = Session {
        provider,
        profile: Profile {
            id: account.into(),
            name: "Desktop audio test".into(),
        },
        credentials: Credentials::Jellyfin {
            server: server_address,
            device: "mediadeka-desktop-fixture".into(),
            access_token: fixture_key.into(),
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    assert!(store.use_account(&session, || Some(()), || {}).unwrap());
    let mut track = entry(
        0,
        Some(Media::Provider {
            provider,
            id: id.into(),
        }),
    );
    track.track.id = id.into();
    track.playlist = PlaylistKey::Source {
        provider,
        profile: Some(account.into()),
        id: "desktop-jellyfin-fixture".into(),
    };
    let mut player = Playback::new();
    player.play(vec![track], 0);
    playing(&mut player, &output, SoundSource::Stream(provider));
    let peak = monitor_signal();
    server.join().unwrap();
    drop(player);
    assert!(
        store
            .disconnect_account(provider, account, || Some(()))
            .unwrap()
            .is_some()
    );
    println!("authenticated Jellyfin source, native {output} audio, monitor peak={peak:?}");
}

fn playing(player: &mut Playback, output: &str, source: SoundSource) {
    wait_for(
        player,
        "active audio output with progressing playback",
        |p| p.status() == &Status::Playing && p.position() > 0.2,
    );
    assert_eq!(player.frame.output.as_deref(), Some(output));
    assert_eq!(player.sound_source(), Some(&source));
    let (codec, decoded_rate, output_rate) = player.frame.test_audio_format.as_ref().unwrap();
    assert!(!codec.is_empty() && *decoded_rate == 48_000. && *output_rate > 0.);
}

fn wait_for(player: &mut Playback, condition: &str, reached: impl Fn(&Playback) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        player.poll();
        if reached(player) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{condition}: status={:?}, output={:?}, position={:.3}, error={:?}",
            player.status(),
            player.frame.output,
            player.position(),
            player.error()
        );
        thread::sleep(Duration::from_millis(15));
    }
}

fn monitor_signal() -> Option<u16> {
    let monitor = std::env::var("MEDIADEKA_AUDIO_MONITOR_SOURCE").ok()?;
    let mut child = Command::new("parec")
        .args([
            "--device",
            &monitor,
            "--raw",
            "--format=s16le",
            "--rate=48000",
            "--channels=2",
            "--latency-msec=40",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start PulseAudio monitor capture");
    let mut samples = child.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut bytes = [0; 4096];
        while samples.read_exact(&mut bytes).is_ok() {
            let peak = bytes
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
                .max()
                .unwrap();
            if peak > 256 {
                let _ = send.send(peak);
                break;
            }
        }
    });
    let measured = receive.recv_timeout(Duration::from_secs(5));
    let _ = child.kill();
    child.wait().unwrap();
    reader.join().unwrap();
    Some(measured.expect("observe nonzero audio on the native PulseAudio sink"))
}

fn serve_wave(bytes: Vec<u8>, request_path: String) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = if request_path == "/audio.wav" {
        format!("http://{address}{request_path}")
    } else {
        format!("http://{address}")
    };
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "mpv did not request the HTTP audio"
                    );
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let expected = format!("GET {request_path} ");
        assert!(
            line.starts_with(&expected),
            "unexpected fixture HTTP request path"
        );
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                break;
            }
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )
        .unwrap();
        stream.write_all(&bytes).unwrap();
    });
    (url, server)
}

fn wave() -> Vec<u8> {
    let rate = 48_000_u32;
    let frames = 8 * rate;
    let data_size = frames * 2;
    let mut wave = Vec::with_capacity(44 + data_size as usize);
    wave.extend(b"RIFF");
    wave.extend((36 + data_size).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16_u32.to_le_bytes());
    wave.extend([1, 0, 1, 0]);
    wave.extend(rate.to_le_bytes());
    wave.extend((rate * 2).to_le_bytes());
    wave.extend([2, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend(data_size.to_le_bytes());
    for frame in 0..frames {
        let phase = f64::from(frame) * 440. * std::f64::consts::TAU / f64::from(rate);
        wave.extend(((phase.sin() * 12_000.) as i16).to_le_bytes());
    }
    wave
}
