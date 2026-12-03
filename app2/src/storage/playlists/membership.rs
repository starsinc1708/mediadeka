use crate::tr;

use rusqlite::{TransactionBehavior, params};

use super::{
    LocalPlaylistSnapshot, Result, Store, StoreError, date_added, library_has_local_file,
    prune_unreferenced_tags, require_manual_playlist,
};
use crate::playlist::{Media, PlaylistTrack};

pub(crate) struct ManualPlaylistMembership {
    pub id: i64,
    pub title: String,
    pub present: bool,
}

pub(crate) struct ManualPlaylistMembershipChange {
    pub snapshot: LocalPlaylistSnapshot,
    pub unlisted_file: Option<String>,
}

impl Store {
    pub(crate) fn manual_playlist_memberships(
        &self,
        path: &str,
    ) -> Result<Vec<ManualPlaylistMembership>> {
        let connection = self.connect()?;
        let mut query = connection.prepare(
            "SELECT playlist.id, playlist.name, EXISTS (
                 SELECT 1 FROM local_playlist_track AS track
                 WHERE track.playlist_id = playlist.id AND track.path = ?1
             )
             FROM local_playlist AS playlist
             WHERE NOT EXISTS (
                 SELECT 1 FROM local_playlist_folder AS folder WHERE folder.playlist_id = playlist.id
             )
             ORDER BY mediadeka_normalize(playlist.name), playlist.id",
        )?;
        Ok(query
            .query_map([path], |row| {
                Ok(ManualPlaylistMembership {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    present: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn set_manual_playlist_membership(
        &self,
        id: i64,
        track: &PlaylistTrack,
        present: bool,
    ) -> Result<ManualPlaylistMembershipChange> {
        let path = match &track.media {
            Some(Media::File(file)) => file.to_str().filter(|path| !path.is_empty()),
            _ => None,
        }
        .ok_or(StoreError::InvalidData)?;
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_manual_playlist(&transaction, id)?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_playlist WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(StoreError::PlaylistInput(
                tr!("playlist-backend.deleted").into(),
            ));
        }
        let current: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_playlist_track WHERE playlist_id = ?1 AND path = ?2)",
            params![id, path],
            |row| row.get(0),
        )?;
        let mut unlisted_file = None;
        if present != current {
            if present {
                if !library_has_local_file(&transaction, path)? {
                    return Err(StoreError::PlaylistInput(
                        tr!("playlist-backend.track-unavailable").into(),
                    ));
                }
                transaction.execute(
                    "INSERT INTO local_playlist_track
                     (playlist_id, ordinal, path, title, artist, album, duration, added)
                     SELECT ?1, COALESCE(MAX(ordinal) + 1, 0), ?2, ?3, ?4, ?5, ?6, ?7
                     FROM local_playlist_track WHERE playlist_id = ?1",
                    params![
                        id,
                        path,
                        track.title,
                        track.artist,
                        track.album,
                        track.duration.filter(|duration| *duration > 0),
                        date_added()
                    ],
                )?;
            } else {
                transaction.execute(
                    "DELETE FROM local_playlist_track WHERE playlist_id = ?1 AND path = ?2",
                    params![id, path],
                )?;
                prune_unreferenced_tags(&transaction, [path])?;
                if !library_has_local_file(&transaction, path)? {
                    unlisted_file = Some(path.to_owned());
                }
            }
            transaction.execute(
                "UPDATE local_playlist SET revision = revision + 1 WHERE id = ?1",
                [id],
            )?;
        }
        let snapshot =
            Self::local_playlist_snapshot_in(&transaction, id)?.ok_or(StoreError::InvalidData)?;
        transaction.commit()?;
        Ok(ManualPlaylistMembershipChange {
            snapshot,
            unlisted_file,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Barrier};

    use super::*;

    #[test]
    fn membership_edits_are_idempotent_and_preserve_unrelated_occurrences() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let file = directory.path().join("first.wav");
        let another = directory.path().join("second.wav");
        super::super::tests::write_wave(&file);
        super::super::tests::write_wave(&another);
        let master = store
            .create_local_playlist("Playlist", &[file.clone(), another.clone(), file.clone()])
            .unwrap();
        let target = store
            .create_local_playlist("Playlist", &[another.clone(), another])
            .unwrap();
        let track = store.local_playlist(master).unwrap().unwrap().tracks[0].clone();
        let Some(Media::File(stored_path)) = &track.media else {
            panic!("expected local track");
        };
        let path = stored_path.to_str().unwrap();
        let members = store.manual_playlist_memberships(path).unwrap();
        assert_eq!(
            members
                .iter()
                .map(|row| (row.id, row.present))
                .collect::<Vec<_>>(),
            [(master, true), (target, false)]
        );
        let before = store
            .local_playlist_snapshot(master)
            .unwrap()
            .unwrap()
            .revision;

        let barrier = Barrier::new(2);
        std::thread::scope(|scope| {
            let add = || {
                barrier.wait();
                store
                    .set_manual_playlist_membership(target, &track, true)
                    .unwrap()
            };
            let first = scope.spawn(add);
            let second = scope.spawn(add);
            for result in [first.join().unwrap(), second.join().unwrap()] {
                assert_eq!(result.snapshot.revision, Some(1));
                assert_eq!(result.snapshot.playlist.tracks.len(), 3);
                assert_eq!(result.snapshot.playlist.tracks[2].id, track.id);
            }
        });

        let removed = store
            .set_manual_playlist_membership(master, &track, false)
            .unwrap();
        assert_eq!(removed.snapshot.revision, Some(before.unwrap_or(0) + 1));
        assert!(removed.unlisted_file.is_none());
        assert_eq!(removed.snapshot.playlist.tracks.len(), 1);
        assert_ne!(removed.snapshot.playlist.tracks[0].id, track.id);

        let removed = store
            .set_manual_playlist_membership(target, &track, false)
            .unwrap();
        assert_eq!(removed.snapshot.revision, Some(2));
        assert_eq!(removed.unlisted_file.as_deref(), Some(path));
        let rows = &removed.snapshot.playlist.tracks;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, rows[1].id);
        let reopened = Store::open(directory.path()).unwrap();
        let retry = reopened
            .set_manual_playlist_membership(target, &track, false)
            .unwrap();
        assert_eq!(retry.snapshot.revision, Some(2));
        assert!(retry.unlisted_file.is_none());
        assert!(
            reopened
                .set_manual_playlist_membership(target, &track, true)
                .is_err()
        );
        assert!(file.is_file());
    }

    #[test]
    fn connected_folders_and_deleted_playlists_are_not_writable_destinations() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let folder = directory.path().join("folder");
        fs::create_dir(&folder).unwrap();
        super::super::tests::write_wave(&folder.join("track.wav"));
        let (id, _) = store
            .connect_local_folder(&folder, &std::sync::atomic::AtomicBool::new(false), |_| ())
            .unwrap();
        let track = store.local_playlist(id).unwrap().unwrap().tracks[0].clone();
        assert!(
            store
                .manual_playlist_memberships(&track.id)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .set_manual_playlist_membership(id, &track, false)
                .is_err()
        );
        store.delete_local_playlist(id).unwrap();
        assert!(
            store
                .set_manual_playlist_membership(id, &track, true)
                .is_err()
        );
    }
}
