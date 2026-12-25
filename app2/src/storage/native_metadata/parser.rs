use std::{
    collections::BTreeSet,
    io::{Read, Seek},
};

use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType, TaggedFile, TaggedFileExt},
    iff::wav::{WavFile, WavFormat},
    mp4::{Mp4Codec, Mp4File},
    mpeg::{Layer, MpegFile},
    probe::Probe,
    tag::{Accessor, ItemKey},
};

use crate::music::identity::{normalize_isrc, normalize_mbid};

use super::NativeTrackMetadata;

pub(crate) fn probe_reader<R: Read + Seek>(
    reader: R,
    read_art: bool,
) -> Result<(TaggedFile, Option<&'static str>), lofty::error::FileParseError> {
    let options = ParseOptions::new().read_cover_art(read_art);
    let probe = Probe::new(reader).options(options).guess_file_type()?;
    match probe.file_type() {
        Some(FileType::Mpeg) => {
            let file = MpegFile::read_from(&mut probe.into_inner(), options)?;
            let codec = match file.properties().layer() {
                Layer::Layer1 => "mp1",
                Layer::Layer2 => "mp2",
                Layer::Layer3 => "mp3",
            };
            Ok((file.into(), Some(codec)))
        }
        Some(FileType::Mp4) => {
            let file = Mp4File::read_from(&mut probe.into_inner(), options)?;
            let codec = file.properties().codec().and_then(|kind| match kind {
                Mp4Codec::AAC => Some("aac"),
                Mp4Codec::ALAC => Some("alac"),
                Mp4Codec::MP3 => Some("mp3"),
                Mp4Codec::FLAC => Some("flac"),
                _ => None,
            });
            Ok((file.into(), codec))
        }
        Some(FileType::Wav) => {
            let file = WavFile::read_from(&mut probe.into_inner(), options)?;
            let codec = match file.properties().format() {
                WavFormat::PCM => Some("pcm"),
                WavFormat::IEEE_FLOAT => Some("pcm_float"),
                _ => None,
            };
            Ok((file.into(), codec))
        }
        _ => Ok((probe.read()?, None)),
    }
}

pub(crate) fn extract(file: &TaggedFile, parsed_codec: Option<&str>) -> NativeTrackMetadata {
    let tags = file.tags();
    let values = |key| tags.iter().flat_map(move |tag| tag.get_strings(key));
    let text = |key| {
        file.primary_tag()
            .into_iter()
            .chain(tags)
            .filter_map(|tag| tag.get_string(key))
            .map(str::trim)
            .find(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
            .map(str::to_owned)
    };
    let ids = |key| {
        values(key)
            .flat_map(|v| v.split([';', '\0']))
            .filter_map(normalize_mbid)
            .take(64)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let mut conflict = false;
    let mut unique = |key, norm: fn(&str) -> Option<String>| {
        let mut first = None;
        for value in values(key)
            .flat_map(|v| v.split([';', '\0']))
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let Some(id) = norm(value) else {
                conflict = true;
                return None;
            };
            if first.as_ref().is_some_and(|known| known != &id) {
                conflict = true;
                return None;
            }
            first = Some(id);
        }
        first
    };
    let release_group_mbid = unique(ItemKey::MusicBrainzReleaseGroupId, normalize_mbid);
    let release_mbid = unique(ItemKey::MusicBrainzReleaseId, normalize_mbid);
    let recording_mbid = unique(ItemKey::MusicBrainzRecordingId, normalize_mbid);
    let release_track_mbid = unique(ItemKey::MusicBrainzTrackId, normalize_mbid);
    let isrc = unique(ItemKey::Isrc, normalize_isrc);
    let properties = file.properties();
    let codec = parsed_codec.or(match file.file_type() {
        FileType::Flac => Some("flac"),
        FileType::Aac => Some("aac"),
        FileType::Opus => Some("opus"),
        FileType::Vorbis => Some("vorbis"),
        FileType::Speex => Some("speex"),
        FileType::Ape => Some("ape"),
        FileType::WavPack => Some("wavpack"),
        FileType::Mpc => Some("musepack"),
        _ => None,
    });
    let position = |select: fn(&lofty::tag::Tag) -> Option<u32>| {
        let mut iter = tags.iter().filter_map(select).filter(|v| *v > 0);
        let value = iter.next()?;
        if iter.any(|other| other != value) {
            Some(Err(()))
        } else {
            Some(Ok(value))
        }
    };
    let disc = position(|tag| tag.disk());
    let track = position(|tag| tag.track());
    NativeTrackMetadata {
        title: text(ItemKey::TrackTitle),
        album: text(ItemKey::AlbumTitle),
        artist: text(ItemKey::TrackArtist),
        album_artist: text(ItemKey::AlbumArtist),
        artist_mbids: ids(ItemKey::MusicBrainzArtistId),
        album_artist_mbids: ids(ItemKey::MusicBrainzReleaseArtistId),
        release_group_mbid,
        release_mbid,
        recording_mbid,
        release_track_mbid,
        isrc,
        identity_conflict: conflict || disc == Some(Err(())) || track == Some(Err(())),
        disc_number: disc.and_then(Result::ok),
        track_number: track.and_then(Result::ok),
        recording_date: text(ItemKey::RecordingDate).or_else(|| text(ItemKey::Year)),
        release_date: text(ItemKey::ReleaseDate),
        parental_advisory: text(ItemKey::ParentalAdvisory),
        codec: codec.map(str::to_owned),
        sample_rate_hz: properties.sample_rate().filter(|v| *v > 0),
        bit_depth: properties.bit_depth().filter(|v| *v > 0),
        bitrate_kbps: properties.audio_bitrate().filter(|v| *v > 0),
    }
}
