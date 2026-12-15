use std::{
    io::{ErrorKind, Write},
    net::TcpListener,
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

use sha1::{Digest, Sha1};

use crate::{providers::downloads::DownloadCandidate, storage::AudioStaging};

use super::*;

const FIXTURE_SECONDS: u32 = 4;

#[test]
#[ignore = "uses the bundled Windows libmpv to decode a synthetic fixture into a PCM file"]
fn full_ready_budget_resumes_a_verified_original_after_release() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let partial = store.sound_partial_directory().unwrap();
    let mut occupied = Vec::new();
    while let Some(lease) = AudioStaging::try_ready(&partial).unwrap() {
        occupied.push(lease);
        assert!(occupied.len() <= 8);
    }
    assert_eq!(occupied.len(), 8);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let wav = fixture_wav();
    let origin: url::Url = format!("http://{}/original", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let fixture_hash = Sha1::digest(&wav).into();
    let fixture_len = wav.len() as u64;
    let candidate = Candidate::Provider {
        provider: ProviderId::Jellyfin,
        profile: "synthetic-only".into(),
        id: "original".into(),
    };
    let cancelled = AtomicBool::new(false);
    let (begin, started) = mpsc::channel();

    thread::scope(|scope| {
        let fetched = scope.spawn(|| {
            fetch_verified(
                &store,
                &partial,
                &candidate,
                Some(FIXTURE_SECONDS),
                &cancelled,
                |_, _, _, _, _| {
                    begin.send(()).unwrap();
                    Ok((
                        DownloadCandidate {
                            url: origin.clone(),
                            headers: Default::default(),
                            format: Some("WAV".into()),
                            sample_rate_hz: Some(48_000),
                            bitrate_bps: None,
                            bytes: Some(fixture_len),
                            sha1: Some(fixture_hash),
                        },
                        None,
                    ))
                },
            )
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(matches!(listener.accept(), Err(error) if error.kind() == ErrorKind::WouldBlock));

        drop(occupied.pop().unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut connection = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("No loopback request after freeing one ready slot: {error}"),
            }
        };
        connection
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        connection
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert!(
            request(&connection)
                .first()
                .is_some_and(|line| line.starts_with("GET /original "))
        );
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            wav.len()
        )
        .unwrap();
        connection.write_all(&wav).unwrap();
        drop(connection);

        let verified = fetched.join().unwrap().unwrap();
        assert_eq!(verified.quality.sample_rate_hz, 48_000);
        assert_eq!(std::fs::read(verified.path.path()).unwrap(), wav);
        assert!(AudioStaging::try_ready(&partial).unwrap().is_none());
        let resolved = verified
            .selection(
                ProviderId::Jellyfin,
                Candidate::Download(ProviderId::Jellyfin),
                "Synthetic verified original",
                None,
            )
            .unwrap();
        let path = verified.path.path().to_path_buf();
        drop(verified);
        assert!(path.exists());
        assert!(resolved.file_guard.is_some());
        let replacement = path.with_extension("bak");
        assert!(std::fs::rename(&path, &replacement).is_err());
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(AudioStaging::try_ready(&partial).unwrap().is_none());
        drop(resolved);
        assert!(!path.exists());
        assert!(AudioStaging::try_ready(&partial).unwrap().is_some());
    });
}

fn fixture_wav() -> Vec<u8> {
    let rate = 48_000_u32;
    let frames = rate * FIXTURE_SECONDS;
    let size = frames * 4;
    let mut wav = Vec::with_capacity((size + 44) as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(size + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&size.to_le_bytes());
    let mut random = 1_u32;
    for _ in 0..frames {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let sample = ((random >> 18) as i16 - 8192).to_le_bytes();
        wav.extend_from_slice(&sample);
        wav.extend_from_slice(&sample);
    }
    wav
}
