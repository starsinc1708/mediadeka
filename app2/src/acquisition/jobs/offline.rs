use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::model::ContentVersion;

use super::{error, files};

pub(in crate::acquisition) struct OfflineJournal {
    reader: Connection,
    library: PathBuf,
}

impl OfflineJournal {
    pub(in crate::acquisition) fn open(profile: &Path) -> Result<Option<Self>, String> {
        let root = profile.join("torrent-acquisition");
        let journal = root.join("journal.sqlite3");
        let library = root.join("library");
        if !files::regular_if_present(&journal)? {
            return Ok(None);
        }
        files::check_dirs(&root, &root.join("stage"), &library)?;
        for sidecar in [
            "journal.sqlite3-wal",
            "journal.sqlite3-shm",
            "journal.sqlite3-journal",
        ] {
            files::regular_if_present(&root.join(sidecar))?;
        }
        let reader = Connection::open_with_flags(
            journal,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(error)?;
        reader.busy_timeout(Duration::from_secs(3)).map_err(error)?;
        reader
            .execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
            .map_err(error)?;
        Ok(Some(Self { reader, library }))
    }

    pub(in crate::acquisition) fn imported_path(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<PathBuf>, String> {
        self.reader.query_row(
            "SELECT extension FROM jobs WHERE digest=?1 AND state='imported' ORDER BY id LIMIT 1",
            [digest],
            |row| row.get::<_, String>(0),
        ).optional().map_err(error)?.map(|ext| files::destination(&self.library, digest, &ext)).transpose()
    }

    pub(in crate::acquisition) fn imported_version(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<ContentVersion>, String> {
        self.reader
            .query_row(
                "SELECT COUNT(DISTINCT version), MAX(version)
                 FROM jobs
                 WHERE digest = ?1 AND state = 'imported' AND version IN ('clean', 'explicit')",
                [digest],
                |row| {
                    let count: u32 = row.get(0)?;
                    let version: Option<String> = row.get(1)?;
                    Ok(match count {
                        0 => None,
                        1 => Some(ContentVersion::from_manifest(version.as_deref())),
                        _ => Some(ContentVersion::Unknown),
                    })
                },
            )
            .map_err(error)
    }
}
