use super::*;

const OWN_FLAC: &[u8] = &[
    0x66, 0x4c, 0x61, 0x43, 0x00, 0x00, 0x00, 0x22, 0x10, 0x00, 0x10, 0x00, 0x00, 0x00, 0x0b, 0x00,
    0x00, 0x0d, 0x01, 0xf4, 0x00, 0xf0, 0x00, 0x00, 0x1f, 0x40, 0x1e, 0xe0, 0x19, 0x36, 0x71, 0x60,
    0x9c, 0x7d, 0x63, 0xcf, 0xe8, 0x9b, 0x92, 0x0a, 0xd3, 0x13, 0x84, 0x00, 0x00, 0x0e, 0x06, 0x00,
    0x00, 0x00, 0x66, 0x66, 0x6d, 0x70, 0x65, 0x67, 0x00, 0x00, 0x00, 0x00, 0xff, 0xf8, 0xc4, 0x08,
    0x00, 0x04, 0x00, 0x00, 0x00, 0xf8, 0x54, 0xff, 0xf8, 0x74, 0x08, 0x01, 0x0f, 0x3f, 0x80, 0x00,
    0x00, 0x00, 0x48, 0xf3,
];
const SHA: &str = "c48cdca5cd43a9a9017e2e36b61cf5b93260f708da4c53f564628f31b773ef07";

#[test]
fn inspect_staging_by_content_and_pinned_digest() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("track-explicit.mp3");
    let active = AtomicBool::new(false);
    fs::write(&path, OWN_FLAC).unwrap();
    let size = OWN_FLAC.len() as u64;
    let (h, sha) = inspect(&path, size, SHA, &active).unwrap();
    assert_eq!(h.container, FileType::Flac);
    assert_eq!(
        (h.sample_rate_hz, h.bit_depth, h.duration),
        (8_000, Some(16), Duration::from_secs(1))
    );
    assert_eq!(sha, SHA);
    assert!(inspect(&path, size - 1, SHA, &active).is_err());
    assert!(inspect(&path, size, &"0".repeat(64), &active).is_err());
    assert!(inspect(&path, size, SHA, &AtomicBool::new(true)).is_err());
    let not_audio = b"not an audio container";
    fs::write(&path, not_audio).unwrap();
    assert!(
        inspect(
            &path,
            not_audio.len() as u64,
            &format!("{:x}", Sha256::digest(not_audio)),
            &active
        )
        .is_err()
    );
}

#[test]
#[ignore = "requires native libmpv"]
fn full_decode_accepts_authored_silence_without_guessing_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("explicit.part");
    fs::write(&path, OWN_FLAC).unwrap();
    let active = AtomicBool::new(false);
    let audio = verify(
        &path,
        &directory.path().join("validation.pcm"),
        OWN_FLAC.len() as u64,
        SHA,
        ContentVersion::Unknown,
        &active,
    )
    .unwrap();
    assert_eq!(
        (audio.extension, audio.codec.as_str(), audio.version),
        ("flac", "flac", ContentVersion::Unknown)
    );
    let truncated = &OWN_FLAC[..71];
    fs::write(&path, truncated).unwrap();
    assert!(
        verify(
            &path,
            &directory.path().join("validation.pcm"),
            truncated.len() as u64,
            &format!("{:x}", Sha256::digest(truncated)),
            ContentVersion::Clean,
            &active
        )
        .is_err()
    );
}
