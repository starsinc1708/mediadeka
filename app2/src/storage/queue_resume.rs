use std::{collections::HashMap, fs};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::{
    playback::{QueueEntry, QueueResume, QueueResumePlan, QueueResumeUpdate},
    playlist::{Media, PlaylistKey},
    providers::ProviderId,
};

use super::{
    Result, Store, StoreError,
    playlists::{OfflineFolderQueue, library_has_local_file},
};

const MAX_PLAN_BYTES: usize = 32 * 1024 * 1024;

pub(super) const MIGRATION: &str = "CREATE TABLE queue_resume (
    singleton INTEGER PRIMARY KEY CHECK (singleton=1),
    session TEXT NOT NULL CHECK (length(session)>0),
    plan TEXT NOT NULL,
    progress TEXT NOT NULL
) STRICT;";

impl Store {
    pub(super) fn delete_queue_account(
        transaction: &Transaction<'_>,
        provider: ProviderId,
        profile: &str,
    ) -> Result<()> {
        let plan = transaction
            .query_row(
                "SELECT plan FROM queue_resume WHERE singleton=1",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(plan) = plan else {
            return Ok(());
        };
        let mut plan: QueueResumePlan = serde_json::from_str(&plan)?;
        if plan.redact(|entry| entry.playlist.connected_source() != Some((provider, Some(profile))))
        {
            transaction.execute(
                "UPDATE queue_resume SET plan=?1 WHERE singleton=1",
                [serde_json::to_string(&plan)?],
            )?;
        }
        Ok(())
    }

    pub(crate) fn save_queue_resume(
        &self,
        update: &QueueResumeUpdate,
        replace_plan: bool,
    ) -> Result<()> {
        let progress = serde_json::to_string(&update.progress)?;
        let mut connection = self.connect()?;
        let session = &update.plan.session;
        if replace_plan {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let active = active_sources(&tx)?;
            let plan = if update
                .plan
                .entries
                .iter()
                .flatten()
                .all(|entry| source_available(&entry.entry, &active))
            {
                serde_json::to_string(update.plan.as_ref())?
            } else {
                let mut filtered = update.plan.as_ref().clone();
                filtered.redact(|entry| source_available(entry, &active));
                serde_json::to_string(&filtered)?
            };
            if plan.len() > MAX_PLAN_BYTES {
                return Err(StoreError::InvalidData);
            }
            tx.execute(
                "INSERT INTO queue_resume VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(singleton) DO UPDATE SET
                    plan=CASE WHEN queue_resume.session=excluded.session
                         THEN queue_resume.plan ELSE excluded.plan END,
                    session=excluded.session, progress=excluded.progress",
                params![session, plan, progress],
            )?;
            tx.commit()?;
        } else {
            connection.execute(
                "UPDATE queue_resume SET progress=?2 WHERE singleton=1 AND session=?1",
                params![session, progress],
            )?;
        }
        Ok(())
    }

    pub(crate) fn queue_resume(&self) -> Result<Option<QueueResume>> {
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        let row = tx
            .query_row(
                "SELECT plan, progress FROM queue_resume WHERE singleton=1
                 AND length(CAST(plan AS BLOB))<=?1",
                [MAX_PLAN_BYTES as i64],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        let Some((plan, progress)) = row else {
            return Ok(None);
        };
        let active = active_sources(&tx)?;
        let mut queue = QueueResume {
            plan: serde_json::from_str(&plan)?,
            progress: serde_json::from_str(&progress)?,
        };
        let mut library_files = HashMap::new();
        let mut offline_folders = None;
        let valid = queue.retain_accessible(|entry, upcoming| -> Result<bool> {
            if !source_available(entry, &active) {
                return Ok(false);
            }
            if let Some(Media::File(path)) = &entry.track.media {
                match fs::metadata(path) {
                    Ok(metadata) if !metadata.is_file() => return Ok(false),
                    Ok(_) => {}
                    Err(_) => {
                        let PlaylistKey::Local(playlist) = entry.playlist else {
                            return Ok(false);
                        };
                        if entry.library_file().is_none() {
                            return Ok(false);
                        }
                        return offline_folders
                            .get_or_insert_with(|| OfflineFolderQueue::new(self))
                            .retains(&tx, playlist, path);
                    }
                }
            }
            let Some(path) = entry.library_file().filter(|_| upcoming) else {
                return Ok(true);
            };
            if let Some(&known) = library_files.get(path) {
                return Ok(known);
            }
            let available = library_has_local_file(&tx, path)?;
            library_files.insert(path.to_owned(), available);
            Ok(available)
        })?;
        if !valid {
            return Err(StoreError::InvalidData);
        }
        tx.commit()?;
        Ok((!queue.plan.order.is_empty()).then_some(queue))
    }
}

fn active_sources(connection: &Connection) -> Result<Vec<(String, String)>> {
    let mut query = connection.prepare(
        "SELECT provider, profile_id FROM account_source JOIN account USING(provider, profile_id)
         WHERE NOT EXISTS (SELECT 1 FROM music_revoked WHERE music_revoked.provider=account.provider
            AND music_revoked.profile_id=account.profile_id AND music_revoked.credential_ref=account.credential_ref)",
    )?;
    let sources = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(sources)
}

fn source_available(entry: &QueueEntry, active: &[(String, String)]) -> bool {
    entry
        .playlist
        .connected_source()
        .is_none_or(|(provider, profile)| {
            profile.is_none_or(|profile| {
                active
                    .iter()
                    .any(|(source, id)| source == provider.as_str() && id == profile)
            })
        })
}

#[cfg(test)]
mod tests {
    use crate::{
        playback::{Playback, QueueEntry},
        playlist::{Media, PlaylistKey, PlaylistTrack},
        providers::ProviderId,
    };

    use super::*;

    fn track(title: &str, playlist: PlaylistKey, index: usize, media: Media) -> QueueEntry {
        QueueEntry {
            playlist,
            playlist_revision: Some(2),
            index,
            track: PlaylistTrack {
                id: title.into(),
                title: title.into(),
                artist: String::new(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: Some(30),
                media: Some(media),
            },
            recommendations: Vec::new(),
        }
    }

    #[test]
    fn account_disconnect_preserves_progress_coordinates_and_redacts_the_old_plan() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let jellyfin = track(
            "jellyfin",
            PlaylistKey::Source {
                provider: ProviderId::Jellyfin,
                profile: Some("a".into()),
                id: "playlist".into(),
            },
            0,
            Media::Provider {
                provider: ProviderId::Jellyfin,
                id: "one".into(),
            },
        );
        let soundcloud = track(
            "soundcloud",
            PlaylistKey::Source {
                provider: ProviderId::SoundCloud,
                profile: Some("b".into()),
                id: "playlist".into(),
            },
            0,
            Media::Provider {
                provider: ProviderId::SoundCloud,
                id: "two".into(),
            },
        );
        let mut connection = store.connect().unwrap();
        for (provider, id) in [(ProviderId::Jellyfin, "a"), (ProviderId::SoundCloud, "b")] {
            connection
                .execute(
                    "INSERT INTO account VALUES (?1, ?2, 'Fixture', '{}', 'fixture')",
                    params![provider.as_str(), id],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO account_source VALUES (?1, ?2)",
                    params![provider.as_str(), id],
                )
                .unwrap();
        }
        let mut player = Playback::new();
        player.append(vec![jellyfin, soundcloud.clone(), soundcloud]);
        let mut update = player.queue_resume_update(None).unwrap();
        update.progress.current = Some(0);
        update.progress.position_ms = 4_000;
        store.save_queue_resume(&update, true).unwrap();

        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        Store::delete_queue_account(&transaction, ProviderId::Jellyfin, "a").unwrap();
        transaction
            .execute(
                "DELETE FROM account_source WHERE provider=?1",
                [ProviderId::Jellyfin.as_str()],
            )
            .unwrap();
        transaction.commit().unwrap();

        let restored = store.queue_resume().unwrap().unwrap();
        assert_eq!(restored.progress.current, Some(0));
        assert_eq!(restored.progress.position_ms, 0);

        update.progress.current = Some(1);
        update.progress.position_ms = 9_000;
        store.save_queue_resume(&update, false).unwrap();
        let restored = store.queue_resume().unwrap().unwrap();
        assert_eq!(restored.plan.entries.len(), 2);
        assert_eq!(restored.progress.current, Some(0));
        assert_eq!(restored.progress.position_ms, 9_000);

        let mut edited = player.queue_resume_update(None).unwrap();
        edited.progress = update.progress;
        store.save_queue_resume(&edited, true).unwrap();
        let plan: String = connection
            .query_row(
                "SELECT plan FROM queue_resume WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!plan.contains("jellyfin"));
        let plan: QueueResumePlan = serde_json::from_str(&plan).unwrap();
        assert_eq!(plan.order, vec![0, 1, 2]);
        assert!(plan.entries[0].is_none());
        assert_eq!(
            plan.entries[1].as_ref().unwrap().entry.track.title,
            "soundcloud"
        );
    }

    #[test]
    fn queue_resume_keeps_exact_connected_folder_entries_until_the_mount_returns() {
        let directory = tempfile::tempdir().unwrap();
        let profile = directory.path().join("profile");
        let mounted = directory.path().join("Mediadeka disk");
        let detached = directory.path().join("Disconnected disk");
        let folder = mounted.join("Music");
        fs::create_dir_all(&folder).unwrap();
        let selected = folder.join("Selected.flac");
        fs::write(
            &selected,
            include_bytes!("../../tests/torrent_acquisition_chain/one.flac"),
        )
        .unwrap();
        let still_online = directory.path().join("outside.wav");
        fs::write(&still_online, b"fixture not played").unwrap();
        let store = Store::open(&profile).unwrap();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let (id, _) = store
            .connect_local_folder(&folder, &cancelled, |_| {})
            .unwrap();
        let indexed = store.local_playlist(id).unwrap().unwrap().tracks.remove(0);
        let Some(Media::File(indexed_path)) = &indexed.media else {
            panic!("expected an exact indexed file");
        };
        assert_eq!(indexed_path.as_os_str(), indexed.id.as_str());
        let target = QueueEntry {
            playlist: PlaylistKey::Local(id),
            playlist_revision: None,
            index: 0,
            track: indexed.clone(),
            recommendations: Vec::new(),
        };
        let mut wrong_folder = target.clone();
        wrong_folder.playlist = PlaylistKey::Local(id + 99);
        let mut unindexed = target.clone();
        unindexed.track.media = Some(Media::File(indexed_path.with_file_name("Absent.wav")));
        unindexed.track.id = indexed_path
            .with_file_name("Absent.wav")
            .to_str()
            .unwrap()
            .into();
        let online = track(
            "other",
            PlaylistKey::Local(42),
            4,
            Media::File(still_online),
        );
        let mut before = Playback::new();
        before.append(vec![
            online,
            target.clone(),
            wrong_folder,
            target,
            unindexed,
        ]);
        let mut snapshot = before.queue_resume_update(None).unwrap();
        snapshot.progress.current = Some(3);
        snapshot.progress.repeat = crate::playback::Repeat::One;
        snapshot.progress.position_ms = 24;
        store.save_queue_resume(&snapshot, true).unwrap();
        drop(store);

        fs::rename(&mounted, &detached).unwrap();
        let store = Store::open(&profile).unwrap();
        let queue = store.queue_resume().unwrap().unwrap();
        assert_eq!(queue.progress.current, Some(2));
        assert_eq!(queue.progress.position_ms, 24);
        assert_eq!(queue.plan.order.len(), 3);
        let rows = |queue: &QueueResume| {
            queue
                .plan
                .order
                .iter()
                .map(|&index| {
                    queue.plan.entries[index]
                        .as_ref()
                        .unwrap()
                        .entry
                        .track
                        .id
                        .clone()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&queue),
            ["other".to_owned(), indexed.id.clone(), indexed.id.clone()]
        );
        let mut restored = Playback::new();
        restored.restore_queue(queue);
        assert!(restored.dormant());
        assert_eq!(restored.status(), &crate::playback::Status::Idle);
        assert_eq!(restored.position(), 0.024);
        assert!(restored.repeat() == crate::playback::Repeat::One);
        assert_eq!(restored.current_index(), Some(2));
        assert_eq!(restored.current().unwrap().track.id, indexed.id);
        store
            .save_queue_resume(&restored.queue_resume_update(None).unwrap(), true)
            .unwrap();

        fs::create_dir_all(&folder).unwrap();
        let empty_mount = store.queue_resume().unwrap().unwrap();
        assert_eq!(
            rows(&empty_mount),
            ["other".to_owned(), indexed.id.clone(), indexed.id.clone()]
        );
        assert_eq!(empty_mount.progress.current, Some(2));
        assert_eq!(empty_mount.progress.position_ms, 24);
        assert!(empty_mount.progress.repeat == crate::playback::Repeat::One);
        fs::remove_dir_all(&mounted).unwrap();
        fs::rename(&detached, &mounted).unwrap();
        let remounted = store.queue_resume().unwrap().unwrap();
        assert_eq!(rows(&remounted), rows(&empty_mount));
        assert_eq!(remounted.progress.current, Some(2));
        assert_eq!(remounted.progress.position_ms, 24);
        assert!(indexed_path.is_file());

        fs::remove_file(indexed_path).unwrap();
        fs::write(folder.join("unrelated.txt"), b"still a readable folder").unwrap();
        let removed = store.queue_resume().unwrap().unwrap();
        assert_eq!(rows(&removed), ["other".to_owned()]);
        assert_eq!(removed.progress.current, Some(0));
        assert_eq!(removed.progress.position_ms, 0);
    }

    #[test]
    fn queue_resume_checks_access_and_isolates_late_progress() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert!(store.queue_resume().unwrap().is_none());
        let provider = ProviderId::YandexMusic;
        let remote = track(
            "remote",
            PlaylistKey::Source {
                provider,
                profile: Some("offline".into()),
                id: "owned".into(),
            },
            0,
            Media::Provider {
                provider,
                id: "11".into(),
            },
        );
        let local = track(
            "file",
            PlaylistKey::Local(42),
            9,
            Media::File(directory.path().join("file.wav")),
        );
        std::fs::write(directory.path().join("file.wav"), b"x").unwrap();
        let missing = track(
            "missing",
            PlaylistKey::Local(42),
            10,
            Media::File(directory.path().join("missing.wav")),
        );
        let mut player = Playback::new();
        player.append(vec![remote, local.clone(), local, missing]);
        let mut old = player.queue_resume_update(None).unwrap();
        old.progress.current = Some(0);
        old.progress.position_ms = 8_250;
        store.save_queue_resume(&old, true).unwrap();

        let safe = Store::open(directory.path())
            .unwrap()
            .queue_resume()
            .unwrap()
            .unwrap();
        assert_eq!(safe.plan.entries.len(), 2);
        assert_eq!(safe.progress.current, Some(0));
        assert_eq!(safe.progress.position_ms, 0);
        let mut restored = Playback::new();
        restored.restore_queue(safe);
        assert!(restored.dormant());
        assert_eq!(restored.current().unwrap().track.title, "file");

        let mut newer = restored.queue_resume_update(None).unwrap();
        newer.progress.current = Some(1);
        newer.progress.position_ms = 4_500;
        store.save_queue_resume(&newer, true).unwrap();
        old.progress.position_ms = 10_000;
        store.save_queue_resume(&old, false).unwrap();
        let saved = store.queue_resume().unwrap().unwrap();
        assert_eq!(saved.progress.current, Some(1));
        assert_eq!(saved.progress.position_ms, 4_500);
        assert_eq!(
            saved.plan.entries[saved.plan.order[1]]
                .as_ref()
                .unwrap()
                .entry
                .index,
            9
        );
    }
}
