use std::{fs::File, io::BufReader, path::Path, sync::atomic::AtomicBool};

use crate::{
    acquisition::{self, OpenDownload},
    model::SearchQuery,
    music::{ObjectKind, identity::IdentityScheme},
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    storage::{
        Store,
        import_receipt::ImportReceipt,
        native_metadata::{NativeTrackMetadata, parser},
    },
};

use super::OriginalRequest;

pub(super) struct Selection {
    pub entries: Vec<QueueEntry>,
    pub handles: Vec<File>,
}

#[derive(Debug)]
pub(super) enum Problem {
    Ambiguous,
    Unavailable,
    Download(String),
}

type Result<T> = std::result::Result<T, Problem>;

fn same(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl OriginalRequest {
    fn matches_track(&self, track: &PlaylistTrack) -> bool {
        let album = track.album.as_deref().unwrap_or_default();
        let artist_ok = self.artist.as_deref().is_some_and(|artist| {
            same(artist, &track.artist) || track.artists.iter().any(|name| same(artist, name))
        });
        artist_ok
            && match self.kind {
                ObjectKind::Track => {
                    same(&self.title, &track.title)
                        && self.release.as_deref().is_none_or(|name| same(name, album))
                }
                ObjectKind::Album => same(&self.title, album),
                _ => false,
            }
    }

    pub(in crate::ui) fn accepts_tags(&self, tags: &NativeTrackMetadata) -> bool {
        use IdentityScheme::{RecordingMbid, ReleaseGroupMbid, ReleaseMbid, ReleaseTrackMbid};
        if let Some((disc, number)) = self.ids.position
            && (tags.disc_number.is_some_and(|actual| actual != disc)
                || tags.track_number.is_some_and(|actual| actual != number))
        {
            return false;
        }
        let slot = if self.kind == ObjectKind::Album {
            tags.track_number
                .map(|number| (tags.disc_number.unwrap_or(1), number))
                .or_else(|| (self.track_count == Some(1)).then_some((1, 1)))
        } else {
            None
        };
        if !self.ids.album_slots.is_empty()
            && slot.is_none_or(|position| !self.ids.album_slots.contains(&position))
        {
            return false;
        }
        if let (Some(expected), Some(actual)) = (self.ids.isrcs.get(&slot), &tags.isrc)
            && !expected.contains(actual)
        {
            return false;
        }
        let mut release_confirmed = false;
        for (position, scheme, value) in [
            (None, ReleaseMbid, &tags.release_mbid),
            (None, ReleaseGroupMbid, &tags.release_group_mbid),
            (slot, RecordingMbid, &tags.recording_mbid),
            (slot, ReleaseTrackMbid, &tags.release_track_mbid),
        ] {
            if let (Some(expected), Some(actual)) = (self.ids.mbids.get(&(position, scheme)), value)
            {
                if !expected.eq_ignore_ascii_case(actual) {
                    return false;
                }
                release_confirmed |= scheme == ReleaseMbid;
            }
        }
        let date = tags.release_date.as_ref().or(tags.recording_date.as_ref());
        !tags.identity_conflict
            && self.year.is_none_or(|year| {
                date.and_then(|date| date.get(..4)) == Some(year.to_string().as_str())
            })
            && (release_confirmed
                || self.edition.as_deref().is_none_or(|edition| {
                    tags.album
                        .as_deref()
                        .is_some_and(|album| album.to_lowercase().contains(&edition.to_lowercase()))
                }))
    }

    pub(super) fn local(&self) -> Result<Option<Selection>> {
        if !self.exact_metadata
            || self.artist.is_none()
            || !(self.kind == ObjectKind::Track
                || self.kind == ObjectKind::Album && self.track_count.is_some())
        {
            return Err(Problem::Ambiguous);
        }
        let query = SearchQuery::parse(&format!(
            "{} {}",
            self.title,
            self.artist.as_deref().unwrap_or_default()
        ))
        .ok_or(Problem::Ambiguous)?;
        let store = Store::open_default().map_err(|_| Problem::Unavailable)?;
        let rows = store
            .local_library_matches(&query, 513)
            .map_err(|_| Problem::Unavailable)?;
        if rows.len() > 512 {
            return Err(Problem::Ambiguous);
        }
        self.select(rows.into_iter().map(|(id, track)| (id, track, None)), None)
    }

    fn select<'a>(
        &self,
        rows: impl Iterator<Item = (i64, PlaylistTrack, Option<&'a ImportReceipt>)>,
        cancelled: Option<&AtomicBool>,
    ) -> Result<Option<Selection>> {
        let mut selected = Vec::new();
        for (id, track, receipt) in rows {
            if !self.matches_track(&track) {
                continue;
            }
            let Some(Media::File(path)) = &track.media else {
                continue;
            };
            let Ok(file) = pin(path) else {
                if cancelled.is_some() {
                    return Err(Problem::Unavailable);
                }
                continue;
            };
            if let (Some(item), Some(stop)) = (receipt, cancelled)
                && (item.path != *path || !item.verify_bytes(stop))
            {
                return Err(Problem::Unavailable);
            }
            let (tagged, codec) = parser::probe_reader(BufReader::new(&file), false)
                .map_err(|_| Problem::Unavailable)?;
            let tags = parser::extract(&tagged, codec);
            if !self.accepts_tags(&tags)
                || tags
                    .title
                    .as_deref()
                    .is_some_and(|title| !same(title, &track.title))
                || tags
                    .artist
                    .as_deref()
                    .is_some_and(|artist| !same(artist, &track.artist))
                || tags
                    .album
                    .as_deref()
                    .is_some_and(|album| !same(album, track.album.as_deref().unwrap_or_default()))
            {
                continue;
            }
            let order = (
                tags.disc_number.unwrap_or(1),
                tags.track_number.unwrap_or(0),
            );
            selected.push((order, tags.release_mbid, id, track, file));
        }
        if selected.is_empty() && cancelled.is_none() {
            return Ok(None);
        }
        let expected = if self.kind == ObjectKind::Album {
            self.track_count.ok_or(Problem::Ambiguous)?
        } else {
            1
        };
        if selected.len() < expected && cancelled.is_none() {
            return Ok(None);
        }
        if selected.len() != expected {
            return Err(Problem::Ambiguous);
        }
        selected.sort_by_key(|row| row.0);
        if expected > 1
            && (selected[0].0 != (1, 1)
                || selected.windows(2).any(|pair| {
                    let [(a, release_a, ..), (b, release_b, ..)] = pair else {
                        return true;
                    };
                    release_a != release_b || !next_slot(*a, *b)
                }))
        {
            return Err(Problem::Ambiguous);
        }
        let (entries, handles) = selected
            .into_iter()
            .enumerate()
            .map(|(index, (_, _, id, track, file))| {
                (
                    QueueEntry {
                        playlist: PlaylistKey::Local(id),
                        playlist_revision: None,
                        recommendations: Vec::new(),
                        index,
                        track,
                    },
                    file,
                )
            })
            .unzip();
        Ok(Some(Selection { entries, handles }))
    }

    pub(super) fn imported(&self, id: &str, cancelled: &AtomicBool) -> Result<Option<Selection>> {
        let job = job_snapshot(id)?;
        match job.state.as_str() {
            "finished" if job.imported => (),
            "failed"
                if self.kind == ObjectKind::Track && job.reason.as_deref() == Some("import") =>
            {
                ()
            }
            "queued" | "searching" | "resolving" | "downloading" | "paused" | "verifying"
            | "importing" => return Ok(None),
            _ => {
                return Err(Problem::Download(
                    crate::ui::MainView::open_download_message(&job),
                ));
            }
        }
        let revision = job.manifest_revision;
        if revision <= 0 || job.attempt_id != revision {
            return Err(Problem::Unavailable);
        }
        let store = Store::open_default().map_err(|_| Problem::Unavailable)?;
        let receipts = store
            .import_receipts(id, revision)
            .map_err(|_| Problem::Unavailable)?;
        if self.kind == ObjectKind::Album
            && (!job.imported
                || job.state != "finished"
                || Some(receipts.len()) != self.track_count
                || receipts.iter().any(|r| !r.verified()))
        {
            return Err(Problem::Ambiguous);
        }
        let mut rows = Vec::new();
        for item in receipts.iter().filter(|r| r.verified()) {
            let path = item.path.to_str().ok_or(Problem::Unavailable)?;
            let (playlist, track) = store
                .local_library_track(path)
                .map_err(|_| Problem::Unavailable)?
                .ok_or(Problem::Unavailable)?;
            rows.push((playlist, track, Some(item)));
        }
        let selection = self.select(rows.into_iter(), Some(cancelled))?;
        if let Some(selected) = &selection {
            for entry in &selected.entries {
                let Some(Media::File(path)) = &entry.track.media else {
                    return Err(Problem::Unavailable);
                };
                let item = receipts
                    .iter()
                    .find(|r| r.path == *path && r.verified())
                    .ok_or(Problem::Unavailable)?;
                let (Some(file), Some(track)) = (item.file_id, item.track_id) else {
                    return Err(Problem::Unavailable);
                };
                if store
                    .verified_file(file, track)
                    .map_err(|_| Problem::Unavailable)?
                    .as_ref()
                    != Some(path)
                {
                    return Err(Problem::Unavailable);
                }
            }
        }
        let current = store
            .import_receipts(id, revision)
            .map_err(|_| Problem::Unavailable)?;
        let latest = job_snapshot(id)?;
        if latest.manifest_revision != revision
            || latest.attempt_id != revision
            || latest.state != job.state
            || receipts.len() != current.len()
            || !receipts.iter().zip(&current).all(|(a, b)| {
                a.slot == b.slot
                    && a.track_id == b.track_id
                    && a.file_id == b.file_id
                    && a.path == b.path
                    && a.verified() == b.verified()
            })
        {
            return Err(Problem::Unavailable);
        }
        Ok(selection)
    }
}

fn next_slot((disc, track): (u32, u32), next: (u32, u32)) -> bool {
    (next.0 == disc && track.checked_add(1) == Some(next.1))
        || (disc.checked_add(1) == Some(next.0) && next.1 == 1)
}

fn job_snapshot(id: &str) -> Result<OpenDownload> {
    acquisition::list_open_downloads()
        .map_err(|_| Problem::Unavailable)?
        .into_iter()
        .find(|job| job.id == id)
        .ok_or(Problem::Unavailable)
}

fn pin(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_target_never_falls_back_to_title_or_artist_substring() {
        let mut track = PlaylistTrack {
            id: "one".into(),
            title: "Тень".into(),
            artist: "Иван".into(),
            artists: vec![],
            artist_credits: vec![],
            album: Some("EP".into()),
            album_ref: None,
            artwork: None,
            added: None,
            duration: None,
            media: None,
        };
        let target = OriginalRequest::new(ObjectKind::Track, "Тень")
            .unwrap()
            .with_metadata(Some("Иван"), Some("EP"), None, None);
        assert!(target.matches_track(&track));
        track.artist = "Иванов".into();
        assert!(!target.matches_track(&track));
        track.artist = "Иван".into();
        track.album = Some("Deluxe".into());
        assert!(!target.matches_track(&track));
        let album = OriginalRequest::new(ObjectKind::Album, "Тень")
            .unwrap()
            .with_metadata(Some("Иван"), None, None, None)
            .with_track_count(2);
        assert!(!album.matches_track(&track));
        assert!(next_slot((1, 1), (1, 2)));
        assert!(next_slot((1, 9), (2, 1)));
        assert!(!next_slot((1, 1), (1, 1)));
        assert!(!next_slot((1, 1), (1, 3)));
    }
}
