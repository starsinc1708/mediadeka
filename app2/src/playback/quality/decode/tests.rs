use std::{
    env, fs,
    fs::File,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use super::{FRAME_BYTES, SAMPLE_RATE, pcm::Observation, validate, validate_acquired_audio};

#[test]
#[ignore = "requires the bundled libmpv beside the test executable"]
fn validates_audio_and_rejects_silent_edges_wrong_duration_and_corruption() {
    let directory = tempfile::tempdir().unwrap();
    let valid = directory.path().join("audible.wav");
    let leading = directory.path().join("leading.wav");
    let trailing = directory.path().join("trailing.wav");
    let truncated = directory.path().join("truncated.wav");
    wave(&valid, |frame| frame > 1000, 4);
    wave(&leading, |frame| frame >= SAMPLE_RATE * 5 / 2, 4);
    wave(&trailing, |frame| frame < SAMPLE_RATE * 3 / 2, 4);
    let mut broken = fs::read(&valid).unwrap();
    broken.truncate(44 + SAMPLE_RATE as usize * FRAME_BYTES * 3);
    fs::write(&truncated, broken).unwrap();
    let active = AtomicBool::new(false);
    let quality = validate(&valid, Some(4), &active).unwrap();
    assert_eq!(quality.label(), "PCM · 1\u{202f}536 кбит/с · 48 кГц");
    assert_eq!(quality.rank(), (true, 1_536_000, 48_000));
    assert!(
        validate(&valid, Some(9), &active)
            .unwrap_err()
            .contains("Длительность")
    );
    assert!(
        validate(&leading, Some(4), &active)
            .unwrap_err()
            .contains("В начале")
    );
    assert!(
        validate(&trailing, Some(4), &active)
            .unwrap_err()
            .contains("В конце")
    );
    assert!(validate(&truncated, Some(4), &active).is_err());
    assert!(validate(&valid, None, &active).is_err());
    assert!(
        validate(&valid, Some(4), &AtomicBool::new(true))
            .unwrap_err()
            .contains("отменена")
    );
    println!(
        "libmpv decoded {quality:?} and rejected wrong duration, silent edges, truncation and cancellation"
    );
}

#[test]
#[ignore = "requires libmpv and broadband native and MP3-128-transcoded FLAC fixtures"]
fn spectral_rank_detects_a_lossy_to_lossless_transcode() {
    let read_fixture = |name| PathBuf::from(env::var_os(name).expect("path to FLAC fixture"));
    let native = read_fixture("MEDIADEKA_AUDIO_NATIVE_FLAC");
    let transcoded = read_fixture("MEDIADEKA_AUDIO_TRANSCODED_FLAC");
    let active = AtomicBool::new(false);
    let native = validate(&native, Some(4), &active).unwrap();
    let transcoded = validate(&transcoded, Some(4), &active).unwrap();
    assert_eq!(native.codec, "flac");
    assert_eq!(transcoded.codec, "flac");
    assert!(native.bitrate_bps.is_some());
    assert!(transcoded.bitrate_bps.is_some());
    assert!(native.rank().0, "native {native:?}");
    assert_eq!(
        transcoded.rank(),
        (false, 128_000, 48_000),
        "{transcoded:?}"
    );
    println!("native {native:?}; converted from MP3-128 {transcoded:?}");
}

#[test]
fn decoded_pcm_observation_requires_complete_frames_and_respects_cancellation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("observation.pcm");
    let active = AtomicBool::new(false);
    for invalid in [0, FRAME_BYTES - 1, FRAME_BYTES + 1] {
        fs::write(&path, vec![0; invalid]).unwrap();
        assert!(Observation::read(&File::open(&path).unwrap(), &active).is_err());
    }
    fs::write(&path, vec![0; SAMPLE_RATE as usize * FRAME_BYTES / 2]).unwrap();
    let file = File::open(&path).unwrap();
    let actual = Observation::read(&file, &active).unwrap();
    assert_eq!(actual.frames, u64::from(SAMPLE_RATE) / 2);
    assert_eq!(actual.duration_seconds(), 0.5);
    assert!(Observation::read(&file, &AtomicBool::new(true)).is_err());
}

#[test]
fn acquired_pcm_preflight_cleans_only_its_own_scratch_on_refusal() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("short.wav");
    let source_bytes = b"fixture";
    fs::write(&source, source_bytes).unwrap();
    let scratch = directory.path().join("owned.pcm");
    let missing = directory.path().join("absent.wav");
    let active = AtomicBool::new(false);
    let cancelled = AtomicBool::new(true);
    let duration = Duration::from_secs(4);

    fs::write(&scratch, b"pre-existing fixture").unwrap();
    assert!(validate_acquired_audio(&source, &scratch, duration, &active).is_err());
    assert_eq!(fs::read(&scratch).unwrap(), b"pre-existing fixture");
    fs::remove_file(&scratch).unwrap();

    for (input, expected, token) in [
        (source.as_path(), duration, &cancelled),
        (source.as_path(), Duration::ZERO, &active),
        (source.as_path(), Duration::from_secs(1_801), &active),
        (missing.as_path(), duration, &active),
        (source.as_path(), duration, &active),
    ] {
        assert!(validate_acquired_audio(input, &scratch, expected, token).is_err());
        assert!(!scratch.exists());
        assert_eq!(fs::read(&source).unwrap(), source_bytes);
    }
}

#[test]
#[ignore = "requires libmpv 2.3+; no audio output device is used"]
fn pcm_validation_reads_fixture_formats_without_altering_inputs_or_leaving_pcm() {
    let directory = tempfile::tempdir().unwrap();
    let wav = directory.path().join("generated.wav");
    wave(&wav, |_| true, 4);
    let flac = directory.path().join("original.flac");
    fs::write(
        &flac,
        include_bytes!("../../../../tests/torrent_acquisition_chain/two.flac"),
    )
    .unwrap();
    let mut fixtures = vec![
        (wav, "pcm_s16le", 48_000, 4000),
        (flac, "flac", 44_100, 2800),
    ];
    if let Some(mp3) = env::var_os("MEDIADEKA_AUDIO_TEST_MP3") {
        fixtures.push((PathBuf::from(mp3), "mp3", 48_000, 4000));
    }
    let scratch = directory.path().join("validation.pcm");
    fs::write(&scratch, b"pre-existing file").unwrap();
    assert!(
        validate_acquired_audio(
            &fixtures[0].0,
            &scratch,
            Duration::from_secs(4),
            &AtomicBool::new(false)
        )
        .is_err()
    );
    assert_eq!(fs::read(&scratch).unwrap(), b"pre-existing file");
    fs::remove_file(&scratch).unwrap();
    for (path, codec, sample_rate, duration_ms) in fixtures {
        let before = fs::read(&path).unwrap();
        let expected = Duration::from_millis(duration_ms);
        let cancelled = AtomicBool::new(true);
        let error = validate_acquired_audio(&path, &scratch, expected, &cancelled).unwrap_err();
        assert!(error.contains("отменена"));
        assert!(!scratch.exists());
        let active = AtomicBool::new(false);
        let actual = validate_acquired_audio(&path, &scratch, expected, &active).unwrap();
        assert_eq!(actual.codec, codec);
        assert_eq!(actual.sample_rate_hz, sample_rate);
        assert!(!scratch.exists());
        assert!(validate_acquired_audio(&path, &scratch, expected * 2, &active).is_err());
        assert!(!scratch.exists());
        assert!(fs::read(path).unwrap() == before);
        println!("{codec}: {sample_rate} Hz source, {duration_ms} ms fixture; PCM scratch removed");
    }
}

fn wave(path: &Path, is_audible: impl Fn(u32) -> bool, seconds: u32) {
    let frames = SAMPLE_RATE * seconds;
    let data_size = frames * FRAME_BYTES as u32;
    let mut data = Vec::new();
    data.extend(b"RIFF");
    data.extend((36 + data_size).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16_u32.to_le_bytes());
    data.extend(1_u16.to_le_bytes());
    data.extend(2_u16.to_le_bytes());
    data.extend(SAMPLE_RATE.to_le_bytes());
    data.extend((SAMPLE_RATE * FRAME_BYTES as u32).to_le_bytes());
    data.extend((FRAME_BYTES as u16).to_le_bytes());
    data.extend(16_u16.to_le_bytes());
    data.extend(b"data");
    data.extend(data_size.to_le_bytes());
    let mut random = 1_u32;
    for frame in 0..frames {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let sample = if is_audible(frame) {
            (random >> 18) as i16 - 8192
        } else {
            0
        };
        data.extend(sample.to_le_bytes());
        data.extend(sample.to_le_bytes());
    }
    fs::write(path, data).unwrap();
}
