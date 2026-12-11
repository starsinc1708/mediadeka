use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, params};

use super::Result;

pub(in crate::storage::playlists) fn stored_track(
    connection: &Connection,
    playlist: i64,
    observed: &str,
) -> Result<String> {
    let mut statement = connection.prepare_cached(
        "SELECT path FROM local_playlist_track
             WHERE path = ?1 COLLATE NOCASE AND playlist_id = ?2
             ORDER BY (path = ?1 COLLATE BINARY) DESC, ordinal",
    )?;
    let mut rows = statement.query(params![observed, playlist])?;
    while let Some(row) = rows.next()? {
        let stored: String = row.get(0)?;
        if same_entry(Path::new(&stored), Path::new(observed))? {
            return Ok(stored);
        }
    }
    Ok(observed.to_owned())
}

pub(super) fn same_entry(stored: &Path, observed: &Path) -> io::Result<bool> {
    if stored == observed {
        return Ok(true);
    }
    if !stored.is_absolute()
        || !stored
            .as_os_str()
            .eq_ignore_ascii_case(observed.as_os_str())
    {
        return Ok(false);
    }
    let mut parent = PathBuf::new();
    for (old, new) in stored.iter().zip(observed.iter()) {
        if old != new {
            let before = fs::metadata(&parent)?;
            let new_entry = fs::symlink_metadata(parent.join(new))?;
            let old_entry = match fs::symlink_metadata(parent.join(old)) {
                Ok(entry) => entry,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(error) => return Err(error),
            };
            if old_entry.dev() != new_entry.dev() || old_entry.ino() != new_entry.ino() {
                return Ok(false);
            }
            let mut matches = 0;
            for entry in fs::read_dir(&parent)? {
                if entry?.file_name().eq_ignore_ascii_case(new) {
                    matches += 1;
                }
            }
            let after = fs::metadata(&parent)?;
            let stamp = |metadata: &fs::Metadata| {
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                    metadata.mtime(),
                    metadata.mtime_nsec(),
                )
            };
            if stamp(&before) != stamp(&after) || matches == 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if matches > 1 {
                return Ok(false);
            }
        }
        parent.push(new);
    }
    Ok(true)
}

pub(super) fn ambiguous_removal<'a>(
    connection: &Connection,
    playlist: i64,
    prefixes: impl Iterator<Item = &'a String>,
) -> Result<bool> {
    let mut statement = connection.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM local_playlist_track WHERE playlist_id = ?1
         AND substr(path, 1, length(?2)) = ?2 COLLATE NOCASE
         AND substr(path, 1, length(?2)) <> ?2 COLLATE BINARY
         AND substr(path, length(?2) + 1, 1) IN ('', '/'))",
    )?;
    for prefix in prefixes {
        if statement.query_row(params![playlist, prefix], |row| row.get(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}
