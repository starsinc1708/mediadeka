use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use rusqlite::{TransactionBehavior, params};

use super::{Store, StoreError, date_added, folders::folder_path_sql, imports};
use crate::storage::{Result, lidarr::epoch_current_in};

impl Store {
    pub(crate) fn import_lidarr_files(
        &self,
        epoch: i64,
        paths: impl Iterator<Item = PathBuf>,
        cancelled: &AtomicBool,
        permitted: impl Fn(&Path) -> bool,
    ) -> Result<(usize, usize)> {
        imports::check_cancelled(cancelled)?;
        let mut db = self.connect()?;
        if !epoch_current_in(&db, epoch)? {
            return Err(StoreError::LocalChangeRejected);
        }
        let check_file = self.playlist_original_checker();
        let checked = |path: &Path| permitted(path).then(|| check_file(path)).flatten();
        let mut existing = 0;
        let mut fresh = Vec::new();
        {
            let mut indexed = db.prepare_cached(folder_path_sql!(
                "SELECT EXISTS(SELECT 1 FROM local_playlist_track WHERE path = ?1" + ")"
            ))?;
            for path in paths {
                imports::check_cancelled(cancelled)?;
                let Some(file) = checked(&path) else {
                    continue;
                };
                let Some(name) = file.path.to_str() else {
                    continue;
                };
                if indexed.query_row([name], |r| r.get::<_, bool>(0))? {
                    existing += 1;
                } else if lofty::probe::Probe::open(&file.path)
                    .and_then(|probe| {
                        probe
                            .options(lofty::config::ParseOptions::new().read_cover_art(false))
                            .read()
                    })
                    .is_ok()
                {
                    fresh.push(file);
                }
            }
        }
        imports::stage_original_tracks(&mut db, &fresh, cancelled, &mut |_| {}, &checked)?;
        for file in &fresh {
            imports::check_cancelled(cancelled)?;
            if checked(&file.path).as_ref() != Some(file) {
                return Err(StoreError::LocalChangeRejected);
            }
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        imports::check_cancelled(cancelled)?;
        if !epoch_current_in(&tx, epoch)? {
            return Err(StoreError::LocalChangeRejected);
        }
        existing += tx.execute(folder_path_sql!(
            "DELETE FROM temp.import_track AS staging WHERE EXISTS (SELECT 1 FROM temp.import_track AS earlier WHERE earlier.path = staging.path" + " AND earlier.ordinal < staging.ordinal)"
        ), [])?;
        existing += tx.execute(folder_path_sql!(
            "DELETE FROM temp.import_track AS staging WHERE EXISTS (SELECT 1 FROM local_playlist_track AS track WHERE track.path = staging.path" + ")"
        ), [])?;
        let count = tx.query_row("SELECT COUNT(*) FROM temp.import_track", [], |r| {
            r.get::<_, usize>(0)
        })?;
        if count == 0 {
            return Ok((0, existing));
        }
        let bound = tx.query_row(
            "SELECT library_playlist_id FROM lidarr_connection WHERE singleton = 1",
            [],
            |r| r.get::<_, Option<i64>>(0),
        )?;
        let id = match bound {
            Some(id) => id,
            None => {
                tx.execute("INSERT INTO local_playlist(name) VALUES ('Lidarr')", [])?;
                let id = tx.last_insert_rowid();
                tx.execute(
                    "UPDATE lidarr_connection SET library_playlist_id = ?1 WHERE singleton = 1",
                    [id],
                )?;
                id
            }
        };
        let offset = tx.query_row(
            "SELECT COALESCE(MAX(ordinal) + 1, 0) FROM local_playlist_track WHERE playlist_id = ?1",
            [id],
            |r| r.get::<_, i64>(0),
        )?;
        let imported = tx.execute(
            "INSERT INTO local_playlist_track(playlist_id, ordinal, path, title, artist, album, duration, added)
             SELECT ?1, ordinal + ?2, path, title, artist, album, duration, ?3 FROM temp.import_track ORDER BY ordinal",
            params![id, offset, date_added()],
        )?;
        tx.execute(
            "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
            [id],
        )?;
        imports::check_cancelled(cancelled)?;
        tx.commit()?;
        Ok((imported, existing))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist::Media;
    use std::{cell::Cell, fs};

    #[test]
    fn additive_import_checks_current_epoch_and_keeps_user_playlists_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(temp.path().join("profile")).unwrap();
        let db = store.connect().unwrap();
        db.execute("UPDATE lidarr_connection SET epoch = 1, server='http://localhost', credential_ref='fixture' WHERE singleton=1",[]).unwrap();
        let prior = store.create_local_playlist("Lidarr", &[]).unwrap();
        let a = temp.path().join("a.wav");
        let b = temp.path().join("b.wav");
        let bad = temp.path().join("broken.wav");
        super::super::tests::write_wave(&a);
        super::super::tests::write_wave(&b);
        fs::write(&bad, b"not audio").unwrap();
        let stop = AtomicBool::new(false);
        let apply =
            |files: Vec<PathBuf>| store.import_lidarr_files(1, files.into_iter(), &stop, |_| true);
        assert_eq!(apply(vec![a.clone(), bad]).unwrap(), (1, 0));
        assert_eq!(apply(vec![a.clone(), b.clone()]).unwrap(), (1, 1));
        assert_eq!(apply(vec![a.clone(), b.clone()]).unwrap(), (0, 2));
        let tracks = store.local_library_tracks().unwrap();
        assert_eq!(tracks.len(), 2);
        assert_ne!(tracks[0].0, prior);
        assert_eq!(tracks[0].0, tracks[1].0);
        assert!(
            tracks
                .iter()
                .all(|(_, t)| t.artist == "Synth" && matches!(t.media, Some(Media::File(_))))
        );
        fs::remove_file(&b).unwrap();
        assert_eq!(apply(vec![b.clone()]).unwrap(), (0, 0));
        assert_eq!(store.local_library_tracks().unwrap().len(), 2);
        let c = temp.path().join("c.wav");
        super::super::tests::write_wave(&c);
        let changed = Cell::new(false);
        let revoked = store.import_lidarr_files(1, [c.clone()].into_iter(), &stop, |_| {
            if !changed.replace(true) {
                db.execute("UPDATE lidarr_connection SET epoch=2 WHERE singleton=1", [])
                    .unwrap();
            }
            true
        });
        assert!(matches!(revoked, Err(StoreError::LocalChangeRejected)));
        assert!(matches!(
            store.import_lidarr_files(2, [c].into_iter(), &AtomicBool::new(true), |_| true),
            Err(StoreError::ImportCancelled)
        ));
        assert_eq!(store.local_library_tracks().unwrap().len(), 2);
    }
}
