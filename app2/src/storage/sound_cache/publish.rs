use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    time::{Duration, SystemTime},
};

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use crate::{
    music::likes::LikeIdentity,
    playback::{AudioQuality, QueueEntry},
};

use super::staging::{AudioStaging, AudioStagingKind, MAX_STAGED_AUDIO_BYTES, remove_if_present};
use super::{Result, Store, abandoned_sound_cutoff, existing_file, valid_name};
use crate::storage::{Account, StoreError};

const MAX_CACHE_BYTES: i64 = 2 * 1024 * 1024 * 1024;
const PUBLISHED_PREFIX: &str = "audio-published-";
const STAGED_PREFIX: &str = "audio-published-v1-";
const PUBLICATION_TOKEN_BYTES: usize = 16;
const LEGACY_NAME_LENGTH: usize = 6;
const KNOWN_PUBLICATION: &str = "SELECT EXISTS(SELECT 1 FROM sound_cache WHERE file_name=?1
                                              UNION ALL SELECT 1 FROM sound_cache_garbage WHERE file_name=?1)";

impl Store {
    pub(crate) fn publish_cached_audio(
        &self,
        entry: &QueueEntry,
        path: &Path,
        quality: &AudioQuality,
        account: Option<&Account>,
    ) -> Result<bool> {
        self.publish_with_limit(entry, path, quality, account, MAX_CACHE_BYTES)
    }

    fn publish_with_limit(
        &self,
        entry: &QueueEntry,
        path: &Path,
        quality: &AudioQuality,
        account: Option<&Account>,
        limit: i64,
    ) -> Result<bool> {
        let Some(identity) = LikeIdentity::from_track(&entry.playlist, &entry.track) else {
            return Ok(false);
        };
        let identity = serde_json::to_string(&identity)?;
        let input = File::open(path)?;
        let size = input.metadata()?.len();
        if size == 0 || size > MAX_STAGED_AUDIO_BYTES || size as i64 > limit {
            return Ok(false);
        }
        let Some(staging) = self.publication_slot()? else {
            return Ok(false);
        };
        copy_to_stage(input, staging.path(), size)?;
        let directory = self.audio_directory();
        let size = size as i64;
        let mut token = [0; PUBLICATION_TOKEN_BYTES];
        getrandom::fill(&mut token).map_err(|error| io::Error::other(error.to_string()))?;
        let name = published_name(token);
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if transaction.query_row(KNOWN_PUBLICATION, [&name], |row| row.get::<_, bool>(0))? {
            return Ok(false);
        }
        if let Some(account) = account
            && !transaction.query_row(
                "SELECT EXISTS (
                    SELECT 1 FROM account_source JOIN account USING (provider, profile_id)
                    WHERE provider = ?1 AND profile_id = ?2 AND credential_ref = ?3
                    AND NOT EXISTS (
                        SELECT 1 FROM music_revoked
                        WHERE provider = ?1 AND profile_id = ?2 AND credential_ref = ?3
                    )
                 )",
                params![
                    account.provider.as_str(),
                    account.profile.id,
                    account.credential_ref
                ],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(false);
        }
        let origin = entry.playlist.connected_source();
        if let Some((provider, Some(profile))) = origin
            && !transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM account_source WHERE provider = ?1 AND profile_id = ?2)",
                params![provider.as_str(), profile],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(false);
        }
        let existing = transaction
            .query_row(
                "SELECT file_name, byte_count, quality FROM sound_cache WHERE identity=?1",
                [&identity],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((file, bytes, rank)) = existing {
            let current: AudioQuality = serde_json::from_str(&rank)?;
            if existing_file(&directory, &file, bytes) && current.rank() >= quality.rank() {
                return Ok(false);
            }
            transaction.execute(
                "INSERT OR IGNORE INTO sound_cache_garbage VALUES (?1)",
                [&file],
            )?;
        }
        transaction.execute(
            "INSERT INTO sound_cache (identity, file_name, byte_count, last_played, quality,
                                     audio_provider, audio_profile_id)
             VALUES (?1, ?2, ?3, CAST(unixepoch('subsec') * 1000 AS INTEGER), ?4, ?5, ?6)
             ON CONFLICT(identity) DO UPDATE SET
                 file_name=excluded.file_name, byte_count=excluded.byte_count, quality=excluded.quality,
                 audio_provider=excluded.audio_provider, audio_profile_id=excluded.audio_profile_id",
            params![
                identity, name, size, serde_json::to_string(quality)?,
                account.map(|account| account.provider.as_str()),
                account.map(|account| account.profile.id.as_str()),
            ],
        )?;
        if let Some((provider, profile)) = origin {
            let id = match &entry.playlist {
                crate::playlist::PlaylistKey::Source { id, .. }
                | crate::playlist::PlaylistKey::Station { id, .. } => id,
                crate::playlist::PlaylistKey::Local(_) => unreachable!(),
            };
            transaction.execute(
                "INSERT OR IGNORE INTO sound_cache_origin VALUES (?1,?2,?3,?4)",
                params![identity, provider.as_str(), profile.unwrap_or_default(), id],
            )?;
        }
        let mut total: i64 = transaction.query_row(
            "SELECT coalesce(sum(byte_count), 0) FROM sound_cache",
            [],
            |row| row.get(0),
        )?;
        if total > limit {
            let removable = {
                let mut candidates = transaction.prepare(
                    "SELECT identity, file_name, byte_count FROM sound_cache AS cache
                     WHERE retained=0 AND identity<>?1 AND NOT EXISTS (
                         SELECT 1 FROM sound_cache_origin AS origin
                         JOIN pinned_object AS pin USING (provider,profile_id)
                         WHERE origin.identity=cache.identity AND
                           (origin.playlist_id=pin.object_id OR origin.playlist_id=pin.kind||':'||pin.object_id))
                     ORDER BY last_played, identity",
                )?;
                candidates
                    .query_map([&identity], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (old_identity, file, bytes) in removable {
                transaction.execute("DELETE FROM sound_cache WHERE identity=?1", [old_identity])?;
                transaction.execute(
                    "INSERT OR IGNORE INTO sound_cache_garbage VALUES (?1)",
                    [file],
                )?;
                total -= bytes;
                if total <= limit {
                    break;
                }
            }
            if total > limit {
                return Ok(false);
            }
        }
        move_publication(&staging, &directory, token)?;
        transaction.commit()?;
        let _ = remove_if_present(&staging.path().with_extension("move"));
        drop(staging);
        self.clean_sound_cache()?;
        Ok(true)
    }

    fn publication_slot(&self) -> Result<Option<AudioStaging>> {
        let partial = self.sound_partial_directory()?;
        for staging in AudioStaging::slots(&partial, AudioStagingKind::Publication, true)? {
            if self.recover_publication(&staging).is_ok() {
                return Ok(Some(staging));
            }
        }
        Ok(None)
    }

    fn recover_publication(&self, staging: &AudioStaging) -> Result<()> {
        let marker = staging.path().with_extension("move");
        let mut saved = match File::open(&marker) {
            Ok(saved) => saved,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut token = [0; PUBLICATION_TOKEN_BYTES];
        let length = saved.metadata()?.len();
        if length > token.len() as u64 {
            return Err(StoreError::InvalidData);
        }
        if length == token.len() as u64 {
            saved.read_exact(&mut token)?;
            let name = published_name(token);
            let mut connection = self.connect()?;
            connection.busy_timeout(Duration::ZERO)?;
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let committed: bool =
                transaction.query_row(KNOWN_PUBLICATION, [&name], |row| row.get(0))?;
            if !committed {
                remove_if_present(&self.audio_directory().join(name))?;
            }
            transaction.commit()?;
        }
        drop(saved);
        remove_if_present(&marker)?;
        Ok(())
    }

    pub(in crate::storage) fn recover_sound_cache(&self) -> Result<()> {
        let directory = self.audio_directory();
        let mut files = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let partial = directory.join("partial");
        for staging in AudioStaging::slots(&partial, AudioStagingKind::Ready, false)? {
            drop(staging);
        }
        for staging in AudioStaging::slots(&partial, AudioStagingKind::Publication, false)? {
            let _ = self.recover_publication(&staging);
        }
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cutoff = abandoned_sound_cutoff();
        {
            let mut known = transaction.prepare_cached(KNOWN_PUBLICATION)?;
            for entry in &mut files {
                let entry = entry?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if entry.file_type()?.is_file()
                    && abandoned_publication(&entry, name, cutoff)
                    && !known.query_row([name], |row| row.get::<_, bool>(0))?
                    && let Err(error) = remove_if_present(&entry.path())
                {
                    eprintln!("Не удалось удалить несохранённый файл аудиокэша: {error}");
                }
            }
        }
        transaction.commit()?;
        self.clean_sound_cache()
    }

    pub(crate) fn clean_sound_cache(&self) -> Result<()> {
        let directory = self.audio_directory();
        let connection = self.connect()?;
        let files = {
            let mut queued = connection.prepare("SELECT file_name FROM sound_cache_garbage")?;
            queued
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for file in files {
            if valid_name(&file) {
                match fs::remove_file(directory.join(&file)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => continue,
                }
            }
            connection.execute("DELETE FROM sound_cache_garbage WHERE file_name=?1", [file])?;
        }
        Ok(())
    }
}

fn copy_to_stage(mut input: impl Read, destination: &Path, size: u64) -> Result<()> {
    let mut output = File::create_new(destination)?;
    let copied = io::copy(&mut input.by_ref().take(size), &mut output)?;
    if copied != size || input.read(&mut [0])? != 0 {
        return Err(StoreError::InvalidData);
    }
    output.sync_all()?;
    Ok(())
}

fn published_name(token: [u8; PUBLICATION_TOKEN_BYTES]) -> String {
    format!("{STAGED_PREFIX}{:032x}", u128::from_be_bytes(token))
}

fn move_publication(
    staging: &AudioStaging,
    directory: &Path,
    token: [u8; PUBLICATION_TOKEN_BYTES],
) -> io::Result<()> {
    let destination = directory.join(published_name(token));
    match destination.symlink_metadata() {
        Ok(_) => return Err(io::Error::from(io::ErrorKind::AlreadyExists)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut marker = File::create_new(staging.path().with_extension("move"))?;
    marker.write_all(&token)?;
    marker.sync_all()?;
    fs::rename(staging.path(), destination)
}

fn abandoned_publication(entry: &fs::DirEntry, name: &str, cutoff: SystemTime) -> bool {
    if let Some(suffix) = name.strip_prefix(STAGED_PREFIX) {
        return suffix.len() == 2 * PUBLICATION_TOKEN_BYTES
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase());
    }
    if name.starts_with(PUBLISHED_PREFIX) {
        return valid_name(name);
    }
    let legacy_name = name.strip_prefix("audio-").is_some_and(|suffix| {
        suffix.len() == LEGACY_NAME_LENGTH
            && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
    });
    legacy_name
        && entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified < cutoff)
}

#[cfg(test)]
mod staging_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        playlist::{Media, PlaylistKey, PlaylistTrack},
        providers::ProviderId,
    };

    pub(super) fn entry(id: &str, profile: Option<&str>) -> QueueEntry {
        QueueEntry {
            playlist: PlaylistKey::Source {
                provider: ProviderId::Jellyfin,
                profile: profile.map(str::to_owned),
                id: "playlist".into(),
            },
            playlist_revision: None,
            recommendations: Vec::new(),
            index: 0,
            track: PlaylistTrack {
                id: id.into(),
                title: id.into(),
                artist: "Artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: None,
                artwork: None,
                added: None,
                duration: Some(3),
                media: Some(Media::Provider {
                    provider: ProviderId::Jellyfin,
                    id: id.into(),
                }),
            },
        }
    }

    #[test]
    fn opening_the_profile_reclaims_an_interrupted_publication() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let fixture = directory.path().join("fixture.bin");
        fs::write(&fixture, b"audio").unwrap();
        let quality = AudioQuality::new("mp3".into(), Some(128_000), 44_100);
        let track = entry("kept", None);
        assert!(
            store
                .publish_cached_audio(&track, &fixture, &quality, None)
                .unwrap()
        );
        let audio_directory = store.audio_directory();
        let interrupted = audio_directory.join("audio-published-interrupted");
        fs::write(&interrupted, b"orphan").unwrap();
        let unmarked = audio_directory.join(published_name([42; PUBLICATION_TOKEN_BYTES]));
        fs::write(&unmarked, b"unmarked orphan").unwrap();
        let unrelated = audio_directory.join("audio-published-v1-unrelated");
        fs::write(&unrelated, b"unrelated").unwrap();
        let fresh_legacy = audio_directory.join("audio-legacy");
        fs::write(&fresh_legacy, b"legacy").unwrap();
        let stale_time = abandoned_sound_cutoff() - std::time::Duration::from_secs(60 * 60);
        let orphan = tempfile::Builder::new()
            .prefix("audio-")
            .tempfile_in(&audio_directory)
            .unwrap();
        orphan.as_file().set_modified(stale_time).unwrap();
        let (orphan_file, orphan_path) = orphan.keep().unwrap();
        drop(orphan_file);
        let unowned = audio_directory.join("audio-unrelated.txt");
        let unowned_file = File::create(&unowned).unwrap();
        unowned_file.set_modified(stale_time).unwrap();
        drop(unowned_file);
        fs::create_dir(audio_directory.join("audio-folder")).unwrap();
        let cached = store.cached_audio(&track).unwrap().unwrap();
        let indexed_legacy = audio_directory.join("audio-aB0123");
        fs::rename(&cached.path, &indexed_legacy).unwrap();
        File::options()
            .write(true)
            .open(&indexed_legacy)
            .unwrap()
            .set_modified(stale_time)
            .unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE sound_cache SET file_name=?1 WHERE file_name=?2",
                [
                    "audio-aB0123",
                    cached.path.file_name().unwrap().to_str().unwrap(),
                ],
            )
            .unwrap();

        let reopened = Store::open(directory.path()).unwrap();
        assert!(!interrupted.exists());
        assert!(!unmarked.exists());
        assert!(unrelated.is_file());
        assert!(!orphan_path.exists());
        assert!(fresh_legacy.is_file());
        assert!(unowned.is_file());
        assert!(audio_directory.join("audio-folder").is_dir());
        let cached = reopened.cached_audio(&track).unwrap().unwrap();
        assert_eq!(cached.path, indexed_legacy);
        assert_eq!(fs::read(cached.path).unwrap(), b"audio");
    }

    #[test]
    fn replacement_and_lru_are_atomic_and_retained_items_survive() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let file = directory.path().join("fixture.bin");
        fs::write(&file, b"12345678").unwrap();
        let low = AudioQuality::new("mp3".into(), Some(128_000), 44_100);
        let high = AudioQuality::new("flac".into(), Some(768_000), 48_000);
        let first = entry("first", None);
        let retained = entry("retained", None);
        let last = entry("last", None);
        assert!(
            store
                .publish_with_limit(&first, &file, &low, None, 16)
                .unwrap()
        );
        let old = store.cached_audio(&first).unwrap().unwrap().path;
        assert!(
            store
                .publish_with_limit(&first, &file, &high, None, 16)
                .unwrap()
        );
        assert!(!old.exists());
        assert!(
            !store
                .publish_with_limit(&first, &file, &low, None, 16)
                .unwrap()
        );
        assert!(
            store
                .publish_with_limit(&retained, &file, &low, None, 16)
                .unwrap()
        );
        store.connect().unwrap().execute(
            "UPDATE sound_cache SET retained=1,last_played=0 WHERE json_extract(identity,'$.id')='retained'",
            [],
        ).unwrap();
        assert!(
            store
                .publish_with_limit(&last, &file, &low, None, 16)
                .unwrap()
        );
        let reopened = Store::open(directory.path()).unwrap();
        assert!(reopened.cached_audio(&first).unwrap().is_none());
        assert_eq!(
            reopened.cached_audio(&retained).unwrap().unwrap().quality,
            low
        );
        assert!(reopened.cached_audio(&last).unwrap().is_some());
        assert_eq!(reopened.cached_recordings().unwrap().len(), 2);
    }

    #[test]
    fn disconnect_removes_owned_audio_and_rejects_late_publication() {
        use crate::providers::{Capabilities, Credentials, Profile, Session};

        let session = Session {
            provider: ProviderId::Jellyfin,
            profile: Profile {
                id: "profile".into(),
                name: "Account".into(),
            },
            credentials: Credentials::Jellyfin {
                server: "http://127.0.0.1:1/".into(),
                device: "test-device".into(),
                access_token: "test-token".into(),
            },
            capabilities: Capabilities {
                home: true,
                profile_selection: false,
                device_code: true,
            },
        };

        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert!(store.use_account(&session, || Some(()), || {}).unwrap());
        let file = directory.path().join("cached.bin");
        fs::write(&file, b"12345678").unwrap();
        let quality = AudioQuality::new("mp3".into(), Some(128_000), 44_100);
        let owned = entry("owned", Some("profile"));
        let shared = entry("shared", Some("profile"));
        let mut independent = entry("independent", None);
        independent.playlist = PlaylistKey::Local(0);
        for track in [&owned, &shared, &independent] {
            assert!(
                store
                    .publish_with_limit(track, &file, &quality, None, 1 << 20)
                    .unwrap()
            );
        }
        let owned_path = store.cached_audio(&owned).unwrap().unwrap().path;
        let shared_path = store.cached_audio(&shared).unwrap().unwrap().path;
        let independent_path = store.cached_audio(&independent).unwrap().unwrap().path;
        let connection = store.connect().unwrap();
        connection.execute(
            "INSERT INTO sound_cache_origin (identity, provider, profile_id, playlist_id)
             SELECT identity, 'soundcloud', 'other', 'playlist' FROM sound_cache WHERE file_name = ?1",
            [shared_path.file_name().unwrap().to_str().unwrap()],
        ).unwrap();
        connection
            .execute(
                "UPDATE sound_cache SET retained = 1 WHERE file_name = ?1",
                [independent_path.file_name().unwrap().to_str().unwrap()],
            )
            .unwrap();
        drop(connection);
        fs::remove_file(&owned_path).unwrap();
        fs::create_dir(&owned_path).unwrap();

        let late = entry("late", Some("profile"));
        let better = AudioQuality::new("flac".into(), Some(768_000), 48_000);
        let delayed_publication = || {
            (
                store
                    .publish_cached_audio(&late, &file, &better, None)
                    .unwrap(),
                store
                    .publish_cached_audio(&shared, &file, &better, None)
                    .unwrap(),
            )
        };
        let (late_published, shared_replaced) = std::thread::scope(|scope| {
            let (resume, wait) = std::sync::mpsc::sync_channel(0);
            let publisher = scope.spawn(move || {
                wait.recv().unwrap();
                delayed_publication()
            });
            let disconnected =
                store.disconnect_account(ProviderId::Jellyfin, "profile", || Some(()));
            resume.send(()).unwrap();
            let published = publisher.join().unwrap();
            assert!(disconnected.unwrap().is_some());
            published
        });
        assert!(!late_published);
        assert!(!shared_replaced);
        assert!(store.cached_audio(&late).unwrap().is_none());
        let saved_shared = store.cached_audio(&shared).unwrap().unwrap();
        assert_eq!(saved_shared.path, shared_path);
        assert_eq!(saved_shared.quality, quality);
        assert!(store.cached_audio(&owned).unwrap().is_none());
        assert!(shared_path.is_file());
        assert!(independent_path.is_file());
        assert!(
            store
                .publish_cached_audio(&entry("public", None), &file, &quality, None)
                .unwrap()
        );
        let mut local = entry("local-after-disconnect", None);
        local.playlist = PlaylistKey::Local(0);
        assert!(
            store
                .publish_cached_audio(&local, &file, &quality, None)
                .unwrap()
        );
        let connection = store.connect().unwrap();
        let disconnected_origins: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sound_cache_origin WHERE provider = 'jellyfin' AND profile_id = 'profile'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(disconnected_origins, 0);
        let queued: Vec<String> = connection
            .prepare("SELECT file_name FROM sound_cache_garbage")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(queued, [owned_path.file_name().unwrap().to_str().unwrap()]);
        drop(connection);
        fs::remove_dir(&owned_path).unwrap();
        let reopened = Store::open(directory.path()).unwrap();
        assert!(reopened.cached_audio(&owned).unwrap().is_none());
        assert!(reopened.cached_audio(&shared).unwrap().is_some());
        assert!(reopened.cached_audio(&independent).unwrap().is_some());
        let pending: i64 = reopened
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM sound_cache_garbage", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(pending, 0);
    }
}
