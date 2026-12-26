use super::{ManifestItem, TorrentSearchQuery};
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

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect()
}

fn matches(query: &TorrentSearchQuery, tags: &NativeTrackMetadata) -> bool {
    let date = tags
        .release_date
        .as_deref()
        .or(tags.recording_date.as_deref());
    let artist = field(query.artist.as_deref(), tags.artist.as_deref())
        || (query.track.is_none() && field(query.artist.as_deref(), tags.album_artist.as_deref()));
    !tags.identity_conflict
        && artist
        && field(query.track.as_deref(), tags.title.as_deref())
        && field(query.album.as_deref(), tags.album.as_deref())
        && query
            .year
            .is_none_or(|year| date.and_then(|d| d.get(..4)) == Some(year.to_string().as_str()))
        && query.edition.as_deref().is_none_or(|edition| {
            let want = words(edition);
            !want.is_empty()
                && [tags.album.as_deref(), tags.title.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|tag| words(tag).windows(want.len()).any(|w| w == want.as_slice()))
        })
}

pub(super) fn present(
    query: &TorrentSearchQuery,
    root: &Path,
    items: &[ManifestItem],
    stop: &AtomicBool,
) -> Result<bool, String> {
    if query == &TorrentSearchQuery::default() {
        return Ok(true);
    }
    for item in items {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let file = File::open(root.join(&item.relative_path)).map_err(super::err)?;
        if let Ok((audio, codec)) = parser::probe_reader(BufReader::new(file), false)
            && matches(query, &parser::extract(&audio, codec))
        {
            return Ok(true);
        }
    }
    Ok(false)
}
