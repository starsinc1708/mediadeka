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
    ids.accepts_download(tags, query.year, query.edition.as_deref())
        && artist
        && field(query.track.as_deref(), tags.title.as_deref())
        && field(query.album.as_deref(), tags.album.as_deref())
}

#[derive(PartialEq)]
struct Edition {
    release: Option<String>,
    group: Option<String>,
    date: Option<String>,
}

#[derive(Default)]
struct Album {
    positions: std::collections::BTreeSet<(u32, u32)>,
    tracks: std::collections::BTreeSet<String>,
    edition: Option<Edition>,
}

impl Album {
    fn insert(&mut self, ids: &TargetIds, tags: &NativeTrackMetadata) -> bool {
        let Some(slot) = ids.album_slot(tags) else {
            return false;
        };
        let edition = Edition {
            release: tags.release_mbid.as_ref().map(|id| id.to_ascii_lowercase()),
            group: tags
                .release_group_mbid
                .as_ref()
                .map(|id| id.to_ascii_lowercase()),
            date: tags.release_date.clone(),
        };
        if self.edition.as_ref().is_some_and(|first| first != &edition) {
            return false;
        }
        self.edition = Some(edition);
        self.positions.insert(slot)
            && tags
                .release_track_mbid
                .as_ref()
                .is_none_or(|id| self.tracks.insert(id.to_ascii_lowercase()))
    }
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
    if !ids.valid_download_target()
        || items.is_empty()
        || (query.track.is_some() && (album || items.len() != 1))
        || (query.track.is_none() && query.album.is_some() && !album)
        || (album && (ids.position.is_some() || items.len() != ids.album_slots.len()))
        || (!album && ids != &TargetIds::default() && items.len() != 1)
    {
        return Ok(false);
    }
    let mut found = Album::default();
    for item in items {
        if stop.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let file = File::open(root.join(&item.relative_path)).map_err(super::err)?;
        let Ok((audio, codec)) = parser::probe_reader(BufReader::new(file), false) else {
            return Ok(false);
        };
        let tags = parser::extract(&audio, codec);
        if !matches(query, ids, &tags) || (album && !found.insert(ids, &tags)) {
            return Ok(false);
        }
    }
    Ok(found.positions == ids.album_slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_rejects_mixed_editions_and_duplicate_positions_or_release_tracks() {
        let ids = TargetIds {
            album_slots: [(1, 1), (1, 2)].into(),
            ..Default::default()
        };
        let first = NativeTrackMetadata {
            track_number: Some(1),
            release_mbid: Some("a".into()),
            release_group_mbid: Some("g".into()),
            release_track_mbid: Some("one".into()),
            release_date: Some("2025".into()),
            ..Default::default()
        };
        let second = NativeTrackMetadata {
            track_number: Some(2),
            release_track_mbid: Some("two".into()),
            ..first.clone()
        };
        let accepts = |next: NativeTrackMetadata| {
            let mut album = Album::default();
            assert!(album.insert(&ids, &first));
            album.insert(&ids, &next)
        };
        assert!(accepts(second.clone()));
        assert!(!accepts(NativeTrackMetadata {
            track_number: Some(1),
            ..second.clone()
        }));
        assert!(!accepts(NativeTrackMetadata {
            release_track_mbid: Some("ONE".into()),
            ..second.clone()
        }));
        assert!(!accepts(NativeTrackMetadata {
            release_mbid: None,
            ..second.clone()
        }));
        assert!(!accepts(NativeTrackMetadata {
            release_mbid: Some("b".into()),
            ..second.clone()
        }));
        assert!(!accepts(NativeTrackMetadata {
            release_group_mbid: Some("h".into()),
            ..second.clone()
        }));
        assert!(!accepts(NativeTrackMetadata {
            release_date: Some("2026".into()),
            ..second
        }));
    }
}
