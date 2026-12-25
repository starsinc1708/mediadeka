use std::io::Cursor;

use super::parser;
use lofty::{
    config::WriteOptions,
    tag::{Accessor, ItemKey, Tag, TagExt, TagType},
};

#[test]
fn actual_tagged_and_untagged_audio_keep_measured_properties_without_inventing_identity() {
    let mut wav = b"RIFF".to_vec();
    wav.extend(196_u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(8000_u32.to_le_bytes());
    wav.extend(16000_u32.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(160_u32.to_le_bytes());
    wav.extend([0_u8; 160]);
    let (audio, codec) = parser::probe_reader(Cursor::new(wav), false).unwrap();
    let raw = parser::extract(&audio, codec);
    assert_eq!(raw.codec.as_deref(), Some("pcm"));
    assert_eq!((raw.bit_depth, raw.sample_rate_hz), (Some(16), Some(8000)));
    assert!(raw.release_mbid.is_none() && raw.recording_mbid.is_none());

    let audio = include_bytes!("../../../tests/torrent_acquisition_chain/one.flac");
    let mut bytes = Cursor::new(audio.to_vec());
    let mut tag = Tag::new(TagType::VorbisComments);
    let artist = "00000001-1234-1234-1234-123456789abc";
    let release = "00000002-1234-1234-1234-123456789abc";
    let group = "00000003-1234-1234-1234-123456789abc";
    let recording = "00000004-1234-1234-1234-123456789abc";
    let track = "00000005-1234-1234-1234-123456789abc";
    for (key, value) in [
        (ItemKey::MusicBrainzArtistId, artist),
        (ItemKey::MusicBrainzReleaseArtistId, artist),
        (ItemKey::MusicBrainzReleaseGroupId, group),
        (ItemKey::MusicBrainzReleaseId, release),
        (ItemKey::MusicBrainzRecordingId, recording),
        (ItemKey::MusicBrainzTrackId, track),
        (ItemKey::Isrc, "US-ABC-26-00001"),
        (ItemKey::AlbumArtist, "The Test Ensemble"),
        (ItemKey::ReleaseDate, "2026-03"),
        (ItemKey::RecordingDate, "2022"),
    ] {
        assert!(tag.insert_text(key, value.into()));
    }
    tag.set_track(3);
    tag.set_disk(2);
    tag.save_to(&mut bytes, WriteOptions::default()).unwrap();
    bytes.set_position(0);
    let (audio, codec) = parser::probe_reader(bytes, false).unwrap();
    let tags = parser::extract(&audio, codec);
    assert_eq!(tags.album_artist.as_deref(), Some("The Test Ensemble"));
    assert_eq!(tags.artist_mbids, [artist]);
    assert_eq!(tags.album_artist_mbids, [artist]);
    assert_eq!(
        (
            tags.release_mbid.as_deref(),
            tags.release_group_mbid.as_deref()
        ),
        (Some(release), Some(group))
    );
    assert_eq!(
        (
            tags.recording_mbid.as_deref(),
            tags.release_track_mbid.as_deref()
        ),
        (Some(recording), Some(track))
    );
    assert_eq!(tags.isrc.as_deref(), Some("USABC2600001"));
    assert_eq!((tags.disc_number, tags.track_number), (Some(2), Some(3)));
    assert_eq!(
        (tags.recording_date.as_deref(), tags.release_date.as_deref()),
        (Some("2022"), Some("2026-03"))
    );
    assert_eq!(tags.codec.as_deref(), Some("flac"));
    assert!(!tags.identity_conflict);
}
