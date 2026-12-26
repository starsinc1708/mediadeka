use super::{ManifestItem, TargetIds, TorrentSearchQuery};
use crate::storage::native_metadata::{NativeTrackMetadata, parser};
use std::{
    fs::File,
    io::BufReader,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

fn field(expected: Option<&str>, actual: Option<&str>) -> bool {
    expected.is_none_or(|value| {
        actual.is_some_and(|tag| {
            !value.trim().is_empty() && value.trim().to_lowercase() == tag.trim().to_lowercase()
        })
    })
}

fn matches(query: &TorrentSearchQuery, ids: &TargetIds, tags: &NativeTrackMetadata) -> bool {
    let artist = field(query.artist.as_deref(), tags.artist.as_deref())
        || (query.track.is_none() && field(query.artist.as_deref(), tags.album_artist.as_deref()));
    ids.accepts_tags(tags, query.year, query.edition.as_deref())
        && artist
        && field(query.track.as_deref(), tags.title.as_deref())
        && field(query.album.as_deref(), tags.album.as_deref())
}

pub(super) fn present(
    query: &TorrentSearchQuery,
    ids: &TargetIds,
    root: &Path,
    items: &[ManifestItem],
    stop: &AtomicBool,
) -> Result<bool, String> {
    if query == &TorrentSearchQuery::default() && ids == &TargetIds::default() {
        return Ok(true);
    }
    let album = !ids.album_slots.is_empty();
    if album && items.len() != ids.album_slots.len() {
        return Ok(false);
    }
    let mut found = std::collections::BTreeSet::new();
    let mut release = None;
    for item in items {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let file = File::open(root.join(&item.relative_path)).map_err(super::err)?;
        let Ok((audio, codec)) = parser::probe_reader(BufReader::new(file), false) else {
            continue;
        };
        let tags = parser::extract(&audio, codec);
        if !matches(query, ids, &tags) {
            continue;
        }
        if !album {
            return Ok(true);
        }
        if let Some(value) = tags.release_mbid.as_deref() {
            if release
                .as_deref()
                .is_some_and(|id: &str| !id.eq_ignore_ascii_case(value))
            {
                return Ok(false);
            }
            release = Some(value.to_owned());
        }
        if let Some(slot) = ids.album_slot(&tags) {
            found.insert(slot);
        }
    }
    Ok(album && found == ids.album_slots)
}
