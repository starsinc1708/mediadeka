use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{PlaylistTrack, Result, Store, StoreError, date_added, file_track, imports};

pub(super) fn protected_root(store: &Store) -> Result<PathBuf> {
    Ok(store
        .directory()
        .canonicalize()?
        .join("torrent-acquisition"))
}

impl Store {
    pub(crate) fn acquired_library_root(&self) -> Result<PathBuf> {
        Ok(protected_root(self)?.join("library"))
    }

    pub(crate) fn acquired_playlist_track(
        &self,
        path: &Path,
    ) -> Result<Option<(i64, usize, PlaylistTrack)>> {
        let connection = self.connect()?;
        let root = self.acquired_library_root()?;
        acquired_row(&connection, &root, path)
    }

    pub(crate) fn index_acquired_file(
        &self,
        path: &Path,
        file: &File,
        fallback_title: Option<&str>,
        cancelled: &AtomicBool,
        check_current: impl Fn() -> Result<()>,
    ) -> Result<(i64, PlaylistTrack)> {
        imports::check_cancelled(cancelled)?;
        let root = self.acquired_library_root()?;
        if path.parent() != Some(root.as_path()) || !imports::is_audio_path(path) {
            return Err(StoreError::LocalChangeRejected);
        }
        let mut connection = self.connect()?;
        check_current()?;
        if let Some((id, _, track)) = acquired_row(&connection, &root, path)? {
            return Ok((id, track));
        }
        let cover =
            imports::stage_acquired_track(&mut connection, path, file, fallback_title, cancelled)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        check_current()?;
        if let Some((id, _, track)) = acquired_row(&tx, &root, path)? {
            return Ok((id, track));
        }
        let key = root.to_str().ok_or(StoreError::InvalidData)?;
        let id = match tx
            .query_row(
                "SELECT playlist_id FROM local_playlist_folder WHERE path = ?1",
                [key],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            Some(id) => id,
            None => {
                tx.execute(
                    "INSERT INTO local_playlist(name) VALUES (?1)",
                    [crate::tr!("settings.storage.downloads")],
                )?;
                let id = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO local_playlist_folder(playlist_id, path) VALUES (?1, ?2)",
                    params![id, key],
                )?;
                id
            }
        };
        let inserted = tx.execute(
            "INSERT INTO local_playlist_track(playlist_id, ordinal, path, title, artist, album, duration, added, embedded_cover_sha256)
             SELECT ?1, (SELECT COALESCE(MAX(ordinal) + 1, 0) FROM local_playlist_track WHERE playlist_id = ?1),
                    path, title, artist, album, duration, ?2, ?3
             FROM temp.import_track",
            params![id, date_added(), cover],
        )?;
        if inserted != 1 {
            return Err(StoreError::InvalidData);
        }
        tx.execute(
            "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
            [id],
        )?;
        let (playlist, _, row) = acquired_row(&tx, &root, path)?.ok_or(StoreError::InvalidData)?;
        imports::check_cancelled(cancelled)?;
        check_current()?;
        tx.commit()?;
        Ok((playlist, row))
    }
}

fn acquired_row(
    connection: &Connection,
    root: &Path,
    path: &Path,
) -> Result<Option<(i64, usize, PlaylistTrack)>> {
    let path = imports::display_path(path);
    Ok(connection
        .query_row(
            "SELECT track.path, title, artist, album, duration, added, track.playlist_id, track.ordinal, embedded_cover_sha256
         FROM local_playlist_folder AS folder JOIN local_playlist_track AS track USING (playlist_id)
         WHERE folder.path = ?1 AND track.path = ?2 ORDER BY ordinal LIMIT 1",
            params![
                root.to_str().ok_or(StoreError::InvalidData)?,
                path.to_str().ok_or(StoreError::InvalidData)?
            ],
            |r| Ok((r.get(6)?, super::unsigned_column(r, 7)?, file_track(r)?)),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::atomic::AtomicBool};

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::{
        acquisition::import::{find_playable, has_verified_original, import_published},
        playlist::Media,
    };

    #[test]
    fn only_selected_verified_original_is_indexed_and_replayable_after_restart() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("profile");
        let store = Store::open(&db).unwrap();
        let root = store.acquired_library_root().unwrap();
        fs::create_dir_all(&root).unwrap();
        let other = root.join("unverified.wav");
        super::super::tests::write_wave(&other);
        let bytes = fs::read(&other).unwrap();
        let digest = Sha256::digest(&bytes);
        let path = root.join(format!("{digest:x}.wav"));
        fs::write(&path, bytes).unwrap();
        let cancelled = AtomicBool::new(false);
        let digest: [u8; 32] = digest.into();
        let checked = || {
            import_published(
                &store,
                &root,
                &path,
                &digest,
                Some("Fallback title"),
                &cancelled,
            )
        };
        assert!(find_playable(&store, &path, &digest).is_err());
        assert!(!has_verified_original(&store, &path, &cancelled));
        let (id, track) = checked().unwrap();
        assert_eq!(
            (track.title.as_str(), track.artist.as_str(), track.duration),
            ("Tones", "Synth", Some(1))
        );
        assert!(
            matches!(&track.media, Some(Media::File(file)) if file.canonicalize().unwrap()==path)
        );
        assert_eq!(checked().unwrap(), (id, track.clone()));
        let Some(Media::File(playback_path)) = &track.media else {
            panic!("Imported fixture must have a local playback path");
        };
        assert!(has_verified_original(&store, playback_path, &cancelled));
        assert!(!has_verified_original(
            &store,
            playback_path,
            &AtomicBool::new(true)
        ));
        let other_profile = Store::open(temp.path().join("other-profile")).unwrap();
        assert!(!has_verified_original(
            &other_profile,
            playback_path,
            &cancelled
        ));
        let cache_dir = temp.path().join("sound-cache");
        fs::create_dir(&cache_dir).unwrap();
        let same_bytes = cache_dir.join(path.file_name().unwrap());
        fs::copy(&path, &same_bytes).unwrap();
        assert!(!has_verified_original(&store, &same_bytes, &cancelled));

        assert!(store.connected_local_folders().unwrap().is_empty());
        assert!(
            store
                .connect_local_folder(&root, &cancelled, |_| {})
                .is_err()
        );
        let (parent, _) = store.connect_local_folder(&db, &cancelled, |_| {}).unwrap();
        assert!(
            store
                .local_playlist(parent)
                .unwrap()
                .unwrap()
                .tracks
                .is_empty()
        );
        assert!(find_playable(&store, &other, &digest).is_err());
        drop(store);
        let store = Store::open(db).unwrap();
        assert_eq!(
            find_playable(&store, &path, &digest).unwrap(),
            (id, 0, track.clone())
        );
        assert_eq!(store.local_library_tracks().unwrap(), vec![(id, track)]);
        let mut alternate = fs::read(&path).unwrap();
        let start = alternate.windows(5).position(|w| w == b"Tones").unwrap();
        alternate[start..start + 5].copy_from_slice(b"Other");
        let next = Sha256::digest(&alternate);
        let second = root.join(format!("{next:x}.wav"));
        fs::write(&second, &alternate).unwrap();
        let next: [u8; 32] = next.into();
        let (_, other_track) =
            import_published(&store, &root, &second, &next, None, &cancelled).unwrap();
        assert_eq!(
            find_playable(&store, &second, &next).unwrap(),
            (id, 1, other_track)
        );
        fs::write(&second, fs::read(&path).unwrap()).unwrap();
        assert!(find_playable(&store, &second, &next).is_err());
        assert!(!has_verified_original(&store, &second, &cancelled));
        fs::remove_file(&second).unwrap();
        assert!(!has_verified_original(&store, &second, &cancelled));
        let forged = root.join(format!("{}.wav", "0".repeat(64)));
        fs::copy(&path, &forged).unwrap();
        assert!(import_published(&store, &root, &forged, &[0; 32], None, &cancelled).is_err());
        assert!(find_playable(&store, &forged, &[0; 32]).is_err());
        #[cfg(unix)]
        {
            let outside = temp.path().join("outside.wav");
            fs::rename(&path, &outside).unwrap();
            fs::hard_link(&outside, &path).unwrap();
            assert!(find_playable(&store, &path, &digest).is_err());
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&outside, &path).unwrap();
            assert!(find_playable(&store, &path, &digest).is_err());
            assert!(import_published(&store, &root, &path, &digest, None, &cancelled).is_err());
            let moved_root = temp.path().join("moved");
            fs::rename(root.parent().unwrap(), &moved_root).unwrap();
            let outsider = temp.path().join("outsider");
            fs::create_dir(&outsider).unwrap();
            fs::copy(outside, outsider.join("Private.wav")).unwrap();
            std::os::unix::fs::symlink(outsider, root.parent().unwrap()).unwrap();
            let profile_root = store.directory().canonicalize().unwrap();
            assert!(matches!(
                store
                    .rescan_local_folder(parent, &profile_root, &cancelled)
                    .unwrap(),
                super::super::FolderScan::Unchanged
            ));
            assert!(
                store
                    .local_playlist(parent)
                    .unwrap()
                    .unwrap()
                    .tracks
                    .is_empty()
            );
        }
    }
}
