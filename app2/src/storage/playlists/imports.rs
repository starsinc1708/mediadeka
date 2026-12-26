mod cache;

pub(in crate::storage) use cache::{
    BUDGET_MIGRATION as TAG_CACHE_BUDGET_MIGRATION, MAX_CACHE_BYTES as TAG_CACHE_MAX_BYTES,
    install_budget as install_tag_cache_budget,
};

use crate::{
    storage::native_metadata::{self, NativeTrackMetadata},
    tr, trf,
};

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, hash_map::Entry},
    fs::{self, File},
    io::{self, BufReader, Read, Seek},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use lofty::{
    file::{AudioFile as _, TaggedFileExt as _},
    tag::Accessor as _,
};
use rusqlite::{Connection, params};

use super::{
    M3U_BYTES_LIMIT, M3U_TRACK_METADATA_PREFIX, M3uTrackMetadata, PlaylistOriginal, Result,
    StoreError,
};

const BATCH_SIZE: usize = 64;
const PREVIEW_TITLES: usize = 3;
/// A junction or directory symlink may point back to an ancestor. Canonical
/// paths are visited once, and this cap stops pathological trees as well.
const MAX_FOLDER_DEPTH: usize = 64;
const AUDIO_EXTENSIONS: &[&str] = &[
    "aac", "aif", "aiff", "flac", "m4a", "mka", "mp3", "ogg", "opus", "wav", "wma",
];

#[derive(Clone)]
struct Track {
    path: String,
    title: String,
    artist: String,
    album: Option<String>,
    duration: Option<u32>,
}

pub(super) const TAG_CACHE_MIGRATION: &str = cache::MIGRATION;

#[derive(Clone, Default)]
struct Metadata {
    native: Option<NativeTrackMetadata>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration: Option<u32>,
}

#[derive(Debug)]
pub(crate) enum ImportProgress {
    Discovering {
        found: usize,
    },
    Reading {
        processed: usize,
        reused: usize,
        unreadable: usize,
        titles: Vec<String>,
    },
    Appending {
        count: usize,
        titles: Vec<String>,
    },
}

#[derive(Default)]
pub(super) struct Staged {
    pub(super) count: usize,
    pub(super) preview: Vec<String>,
    pub(super) incomplete: bool,
}

pub(super) fn check_cancelled(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(StoreError::ImportCancelled);
    }
    Ok(())
}

pub(super) fn stage_tracks(
    connection: &mut Connection,
    files: &[PathBuf],
    cancelled: &AtomicBool,
    progress: &mut impl FnMut(ImportProgress),
) -> Result<Staged> {
    if files.is_empty() {
        return Ok(Staged::default());
    }
    stage(connection, cancelled, progress, |scan| {
        for file in files {
            check_cancelled(cancelled)?;
            if file.is_dir() {
                scan.read_folder(file, false)?;
            } else if is_m3u_path(file) {
                import_m3u(file, scan, inspect_exported_audio)?;
            } else {
                let track = scan.read_track(file, false, false)?;
                scan.push(track, file, None)?;
            }
        }
        Ok(())
    })
}

pub(in crate::storage) fn stage_manifest(
    connection: &mut Connection,
    files: &[&Path],
    cancelled: &AtomicBool,
) -> Result<()> {
    stage(connection, cancelled, &mut |_| {}, |scan| {
        for path in files {
            check_cancelled(cancelled)?;
            let track = scan.read_track(path, false, false)?;
            if Path::new(&track.path) != *path {
                return Err(StoreError::LocalChangeRejected);
            }
            scan.push(track, path, None)?;
        }
        Ok(())
    })?;
    Ok(())
}

pub(super) fn stage_original_tracks(
    connection: &mut Connection,
    files: &[PlaylistOriginal],
    cancelled: &AtomicBool,
    progress: &mut impl FnMut(ImportProgress),
    original: impl Fn(&Path) -> Option<PlaylistOriginal>,
) -> Result<Staged> {
    stage(connection, cancelled, progress, |scan| {
        for file in files {
            check_cancelled(cancelled)?;
            let path = file.path.as_path();
            if original(path).as_ref() != Some(file) {
                return Err(input_error(path, tr!("smart-playlist.freeze-file-changed")));
            }
            let track = scan.read_track(path, false, false)?;
            if Path::new(&track.path) != path || original(path).as_ref() != Some(file) {
                return Err(input_error(path, tr!("smart-playlist.freeze-file-changed")));
            }
            scan.push(track, path, None)?;
        }
        Ok(())
    })
}

pub(super) fn stage_acquired_track(
    connection: &mut Connection,
    path: &Path,
    file: &File,
    fallback_title: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Option<String>> {
    let path = display_path(path);
    let name = path.to_str().ok_or(StoreError::InvalidData)?;
    let stamp = cache::FileStamp::handle(file);
    let mut reader = BufReader::new(file);
    reader.rewind()?;
    let (parsed, codec) = native_metadata::parser::probe_reader(reader, true)
        .map_err(|error| StoreError::Io(io::Error::new(io::ErrorKind::InvalidData, error)))?;
    let metadata = metadata(&parsed, codec);
    let cover = crate::acquisition::import::cover_digest(&parsed);
    stage(connection, cancelled, &mut |_| {}, |scan| {
        if let Some(stamp) = stamp
            && cache::FileStamp::handle(file).as_ref() == Some(&stamp)
        {
            scan.cache_writes.push(cache::Record {
                path: name.to_owned(),
                stamp,
                tags: metadata.clone(),
            });
        }
        scan.push(
            Track {
                path: name.to_owned(),
                title: metadata
                    .title
                    .or_else(|| {
                        fallback_title
                            .map(str::trim)
                            .filter(|title| {
                                !title.is_empty()
                                    && title.len() <= 512
                                    && !title.chars().any(char::is_control)
                            })
                            .map(str::to_owned)
                    })
                    .unwrap_or_default(),
                artist: metadata.artist.unwrap_or_default(),
                album: metadata.album,
                duration: metadata.duration,
            },
            &path,
            None,
        )
    })?;
    Ok(cover)
}

pub(super) fn stage_changes(
    connection: &mut Connection,
    _playlist: i64,
    dirs: &[PathBuf],
    files: &[PathBuf],
    cancelled: &AtomicBool,
) -> Result<bool> {
    let staged = stage(connection, cancelled, &mut |_| {}, |scan| {
        #[cfg(target_os = "linux")]
        {
            scan.playlist = Some(_playlist);
        }
        let stored_root = scan.connection.query_row(
            "SELECT path FROM local_playlist_folder WHERE playlist_id=?1",
            [_playlist],
            |r| r.get::<_, String>(0),
        )?;
        scan.boundary = Some(fs::canonicalize(stored_root)?);
        for dir in dirs {
            check_cancelled(cancelled)?;
            scan.read_folder(dir, true)?;
        }
        for file in files {
            check_cancelled(cancelled)?;
            if !is_audio_path(file) {
                continue;
            }
            match scan.read_track(file, false, true) {
                Ok(track) => scan.push(track, file, None)?,
                Err(StoreError::LocalChangeRejected) => (),
                Err(StoreError::ImportCancelled) => return Err(StoreError::ImportCancelled),
                Err(_) => scan.incomplete = true,
            }
        }
        Ok(())
    })?;
    Ok(!staged.incomplete)
}

pub(super) fn stage_folder(
    connection: &mut Connection,
    _playlist: Option<i64>,
    folder: &Path,
    cancelled: &AtomicBool,
    progress: &mut impl FnMut(ImportProgress),
) -> Result<bool> {
    let staged = stage(connection, cancelled, progress, |scan| {
        #[cfg(target_os = "linux")]
        {
            scan.playlist = _playlist;
        }
        scan.boundary = Some(fs::canonicalize(folder)?);
        scan.read_folder(folder, true)
    })?;
    Ok(!staged.incomplete)
}

fn stage(
    connection: &mut Connection,
    cancelled: &AtomicBool,
    progress: &mut impl FnMut(ImportProgress),
    read: impl FnOnce(&mut Scan<'_>) -> Result<()>,
) -> Result<Staged> {
    // This connection owns the staged occurrences until publication or cancellation.
    connection.execute_batch(super::folders::folder_path_sql!(
        "CREATE TEMP TABLE import_track AS
         SELECT ordinal, path, title, artist, album, duration FROM local_playlist_track WHERE 0;
         CREATE INDEX temp.import_track_path ON import_track(path"
            + ");",
    ))?;
    let protected = connection
        .path()
        .and_then(|path| Path::new(path).parent())
        .and_then(|profile| profile.canonicalize().ok())
        .map(|profile| profile.join("torrent-acquisition"));
    let mut scan = Scan {
        #[cfg(target_os = "linux")]
        playlist: None,
        protected,
        boundary: None,
        connection,
        cancelled,
        progress,
        batch: Vec::with_capacity(BATCH_SIZE),
        cache_writes: Vec::with_capacity(BATCH_SIZE),
        processed: 0,
        reused: 0,
        unreadable: 0,
        incomplete: false,
        preview: Vec::with_capacity(PREVIEW_TITLES),
    };
    read(&mut scan)?;
    scan.flush()?;
    Ok(Staged {
        count: scan.processed,
        incomplete: scan.incomplete,
        preview: scan.preview,
    })
}

struct Scan<'a> {
    #[cfg(target_os = "linux")]
    playlist: Option<i64>,
    protected: Option<PathBuf>,
    boundary: Option<PathBuf>,
    connection: &'a mut Connection,
    cancelled: &'a AtomicBool,
    progress: &'a mut dyn FnMut(ImportProgress),
    batch: Vec<Track>,
    cache_writes: Vec<cache::Record>,
    processed: usize,
    reused: usize,
    unreadable: usize,
    incomplete: bool,
    preview: Vec<String>,
}

pub(super) fn managed_path(path: &Path, acquisition: &Path) -> bool {
    path.starts_with(acquisition) || path.starts_with(acquisition.with_file_name("downloads"))
}

impl Scan<'_> {
    fn is_protected(&self, path: &Path) -> bool {
        self.protected
            .as_ref()
            .is_some_and(|root| managed_path(path, root))
    }

    fn read_folder(&mut self, root: &Path, connected: bool) -> Result<()> {
        let boundary = self.boundary.clone();
        let mut files = Vec::new();
        let mut aliases = HashMap::<PathBuf, PathBuf>::new();
        let mut directories = vec![(root.to_path_buf(), 0usize)];
        let mut visited = HashSet::new();
        while let Some((directory, depth)) = directories.pop() {
            check_cancelled(self.cancelled)?;
            if self.is_protected(&directory) {
                continue;
            }
            let directory = fs::canonicalize(&directory).unwrap_or(directory);
            if depth >= MAX_FOLDER_DEPTH {
                self.incomplete |= connected;
                continue;
            }
            if self.is_protected(&directory)
                || boundary
                    .as_ref()
                    .is_some_and(|root| !directory.starts_with(root))
                || !visited.insert(directory.clone())
            {
                continue;
            }
            // A media root may contain protected system folders or a share
            // that drops mid-walk. Only the root itself is required; an
            // unreadable subtree is skipped instead of aborting the library.
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(_) if depth == 0 => {
                    return Err(input_error(
                        root,
                        tr!("playlist-backend.import.folder-unreadable"),
                    ));
                }
                Err(_) => {
                    self.incomplete |= connected;
                    continue;
                }
            };
            for entry in entries {
                check_cancelled(self.cancelled)?;
                let Ok(entry) = entry else {
                    self.incomplete |= connected;
                    continue;
                };
                let Ok(kind) = entry.file_type() else {
                    self.incomplete |= connected;
                    continue;
                };
                let path = entry.path();
                // Follow file and directory links; the canonical-path set
                // above breaks directory cycles such as junctions.
                let followed = if kind.is_symlink() {
                    match fs::metadata(&path) {
                        Ok(metadata) => Some(metadata),
                        Err(error) => {
                            self.incomplete |= connected && error.kind() != io::ErrorKind::NotFound;
                            continue;
                        }
                    }
                } else {
                    None
                };
                let is_dir = kind.is_dir() || followed.as_ref().is_some_and(fs::Metadata::is_dir);
                let is_file =
                    kind.is_file() || followed.as_ref().is_some_and(fs::Metadata::is_file);
                if is_dir {
                    directories.push((path, depth + 1));
                } else if is_file && is_audio_path(&path) {
                    if connected && kind.is_symlink() {
                        let Ok(target) = fs::canonicalize(&path) else {
                            continue;
                        };
                        if boundary
                            .as_ref()
                            .is_some_and(|root| !target.starts_with(root))
                        {
                            continue;
                        }
                        match aliases.entry(target) {
                            Entry::Occupied(mut entry) => {
                                if &path < entry.get() {
                                    entry.insert(path);
                                }
                                continue;
                            }
                            Entry::Vacant(entry) => {
                                entry.insert(path);
                            }
                        }
                    } else {
                        files.push(path);
                    }
                    let found = files.len() + aliases.len();
                    if found.is_multiple_of(BATCH_SIZE) {
                        (self.progress)(ImportProgress::Discovering { found });
                    }
                }
            }
        }
        if !aliases.is_empty() {
            for path in &files {
                aliases.remove(path);
            }
            files.extend(aliases.into_values());
        }
        if files.is_empty() && !connected {
            return Err(input_error(
                root,
                tr!("playlist-backend.import.folder-empty"),
            ));
        }
        files.sort_unstable();
        for path in files {
            check_cancelled(self.cancelled)?;
            // One file that vanished or cannot be opened must not discard the
            // rest of the folder.
            match self.read_track(&path, false, true) {
                Ok(track) => self.push(track, &path, None)?,
                Err(StoreError::LocalChangeRejected) => (),
                Err(StoreError::ImportCancelled) => return Err(StoreError::ImportCancelled),
                Err(_) => self.incomplete |= connected,
            }
        }
        Ok(())
    }

    fn read_track(&mut self, path: &Path, allow_missing: bool, folder_scan: bool) -> Result<Track> {
        if folder_scan && self.is_protected(path) {
            return Err(StoreError::LocalChangeRejected);
        }
        if !is_audio_path(path) {
            return Err(input_error(path, tr!("playlist-backend.import.format")));
        }
        let (absolute, file) = match fs::canonicalize(path) {
            Ok(absolute) => {
                if folder_scan
                    && (self.is_protected(&absolute)
                        || self
                            .boundary
                            .as_ref()
                            .is_some_and(|root| !absolute.starts_with(root)))
                {
                    return Err(StoreError::LocalChangeRejected);
                }
                let file = fs::metadata(&absolute)?;
                if !file.is_file() {
                    return Err(input_error(
                        path,
                        tr!("playlist-backend.import.audio-required"),
                    ));
                }
                (absolute, Some(file))
            }
            Err(error) if allow_missing && error.kind() == io::ErrorKind::NotFound => {
                // Keep the original occurrence so playback can retry after the file returns.
                (std::path::absolute(path)?, None)
            }
            Err(error) => return Err(input_error(path, &error.to_string())),
        };
        let display = display_path(&absolute);
        let normalized = display
            .to_str()
            .ok_or_else(|| input_error(path, tr!("playlist-backend.import.path-encoding")))?;
        #[cfg(target_os = "linux")]
        let previous;
        #[cfg(target_os = "linux")]
        let normalized = if let Some(playlist) = self.playlist {
            previous =
                super::folders::linux_paths::stored_track(self.connection, playlist, normalized)
                    .inspect_err(|_| self.incomplete = true)?;
            previous.as_str()
        } else {
            normalized
        };
        let metadata = match &file {
            Some(file) => self.tags(&absolute, normalized, file)?,
            None => Metadata::default(),
        };
        Ok(Track {
            path: normalized.to_owned(),
            title: metadata.title.unwrap_or_default(),
            artist: metadata.artist.unwrap_or_default(),
            album: metadata.album,
            duration: metadata.duration,
        })
    }

    fn tags(&mut self, path: &Path, key: &str, file: &fs::Metadata) -> Result<Metadata> {
        let stamp = cache::FileStamp::path(path, file);
        if let Some(stamp) = &stamp
            && let Some(metadata) = cache::lookup_complete(self.connection, key, stamp)?
        {
            self.reused += 1;
            return Ok(metadata);
        }
        let result = inspect_tags(path);
        if let Some((observed, tags)) = result {
            if let Some(stamp) = observed {
                self.cache_writes.push(cache::Record {
                    path: key.to_owned(),
                    stamp,
                    tags: tags.clone(),
                });
            } else {
                self.connection
                    .execute("DELETE FROM local_tag_cache WHERE path=?1", [key])?;
            }
            return Ok(tags);
        }
        self.unreadable += 1;
        self.connection
            .execute("DELETE FROM local_tag_cache WHERE path=?1", [key])?;
        Ok(Metadata::default())
    }

    fn push(&mut self, mut track: Track, path: &Path, history: Option<Metadata>) -> Result<()> {
        if let Some(history) = history {
            track.duration = track.duration.or(history.duration);
            if track.title.is_empty() {
                track.title = history.title.unwrap_or_default();
            }
        }
        if track.title.is_empty() {
            track.title = path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
        }
        self.batch.push(track);
        if self.batch.len() == BATCH_SIZE {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        check_cancelled(self.cancelled)?;
        if self.batch.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        cache::write(&transaction, &self.cache_writes)?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO temp.import_track (ordinal, path, title, artist, album, duration)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (index, track) in self.batch.iter().enumerate() {
                check_cancelled(self.cancelled)?;
                let ordinal =
                    i64::try_from(self.processed + index).map_err(|_| StoreError::InvalidData)?;
                insert.execute(params![
                    ordinal,
                    track.path,
                    track.title,
                    track.artist,
                    track.album,
                    track.duration
                ])?;
            }
        }
        transaction.commit()?;
        self.cache_writes.clear();
        self.preview.extend(
            self.batch
                .iter()
                .take(PREVIEW_TITLES - self.preview.len())
                .map(|track| track.title.clone()),
        );
        self.processed += self.batch.len();
        let preview_start = self.batch.len().saturating_sub(PREVIEW_TITLES);
        (self.progress)(ImportProgress::Reading {
            processed: self.processed,
            reused: self.reused,
            unreadable: self.unreadable,
            titles: self.batch[preview_start..]
                .iter()
                .map(|track| track.title.clone())
                .collect(),
        });
        self.batch.clear();
        Ok(())
    }
}

fn import_m3u(
    playlist: &Path,
    scan: &mut Scan<'_>,
    inspect_exported: impl Fn(&Path) -> io::Result<(PathBuf, bool)>,
) -> Result<()> {
    let absolute = fs::canonicalize(playlist)?;
    let playlist = display_path(&absolute);
    let parent = playlist.parent().ok_or(StoreError::InvalidData)?;
    let mut bytes = Vec::new();
    File::open(&absolute)?
        .take(M3U_BYTES_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > M3U_BYTES_LIMIT {
        return Err(input_error(
            &playlist,
            tr!("playlist-backend.import.m3u-size"),
        ));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| input_error(&playlist, tr!("playlist-backend.import.m3u-encoding")))?;
    let text = text.trim_start_matches('\u{feff}');
    if text
        .lines()
        .any(|line| line.trim_start().starts_with("#EXT-X-"))
    {
        return Err(input_error(&playlist, tr!("playlist-backend.import.hls")));
    }
    let mut metadata = Metadata::default();
    let mut exported_metadata: Option<M3uTrackMetadata> = None;
    let mut loaded = HashMap::<PathBuf, Track>::new();
    let mut exported_paths = HashMap::<PathBuf, String>::new();
    for line in text.lines() {
        check_cancelled(scan.cancelled)?;
        let token = line.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(extinf) = token.strip_prefix("#EXTINF:")
            && let Some((duration, title)) = extinf.split_once(',')
        {
            metadata.duration = duration
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|duration| *duration > 0);
            metadata.title = (!title.trim().is_empty()).then(|| title.trim().to_owned());
        }
        if let Some(value) = token.strip_prefix(M3U_TRACK_METADATA_PREFIX) {
            exported_metadata = serde_json::from_str(value).ok();
        }
        if token.starts_with('#') {
            continue;
        }
        let path = if token.starts_with("file://") {
            url::Url::parse(token)
                .ok()
                .and_then(|url| url.to_file_path().ok())
                .ok_or_else(|| {
                    input_error(&playlist, tr!("playlist-backend.import.invalid-file-url"))
                })?
        } else if token.contains("://") {
            return Err(input_error(
                &playlist,
                tr!("playlist-backend.import.local-files"),
            ));
        } else if exported_metadata.is_some() {
            exported_m3u_path(parent, line)
        } else {
            parent.join(line)
        };
        let track = if let Some(exported) = exported_metadata.take() {
            let normalized = match exported_paths.entry(path.clone()) {
                Entry::Occupied(entry) => entry.get().clone(),
                Entry::Vacant(entry) => entry
                    .insert(resolve_exported_audio(&path, &inspect_exported)?)
                    .clone(),
            };
            Track {
                path: normalized,
                title: exported.title,
                artist: exported.artist,
                album: exported.album,
                duration: exported.duration.filter(|duration| *duration > 0),
            }
        } else {
            match loaded.entry(path.clone()) {
                Entry::Occupied(track) => track.get().clone(),
                Entry::Vacant(entry) => entry.insert(scan.read_track(&path, true, false)?).clone(),
            }
        };
        scan.push(track, &path, Some(std::mem::take(&mut metadata)))?;
    }
    Ok(())
}

fn exported_m3u_path(mut parent: &Path, mut line: &str) -> PathBuf {
    while let Some(rest) = line.strip_prefix("../") {
        parent = parent.parent().unwrap_or(parent);
        line = rest;
    }
    parent.join(line)
}

fn inspect_exported_audio(path: &Path) -> io::Result<(PathBuf, bool)> {
    let absolute = fs::canonicalize(path)?;
    let is_file = fs::metadata(&absolute)?.is_file();
    Ok((absolute, is_file))
}

fn resolve_exported_audio(
    path: &Path,
    inspect: impl FnOnce(&Path) -> io::Result<(PathBuf, bool)>,
) -> Result<String> {
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(input_error(
            path,
            tr!("playlist-backend.import.invalid-file-path"),
        ));
    }
    if !is_audio_path(path) {
        return Err(input_error(path, tr!("playlist-backend.import.format")));
    }
    let absolute = match inspect(path) {
        Ok((absolute, true)) => absolute,
        Ok((_, false)) => {
            return Err(input_error(
                path,
                tr!("playlist-backend.import.audio-required"),
            ));
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidInput
                    | io::ErrorKind::InvalidData
                    | io::ErrorKind::InvalidFilename
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::IsADirectory
            ) =>
        {
            return Err(input_error(path, &error.to_string()));
        }
        Err(_) => std::path::absolute(path)?,
    };
    display_path(&absolute)
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| input_error(path, tr!("playlist-backend.import.path-encoding")))
}

fn inspect_tags(path: &Path) -> Option<(Option<cache::FileStamp>, Metadata)> {
    let source = File::open(path).ok()?;
    let before = cache::FileStamp::handle(&source);
    let (file, codec) =
        native_metadata::parser::probe_reader(BufReader::new(&source), false).ok()?;
    let after = cache::FileStamp::handle(&source);
    (before == after).then(|| (after, metadata(&file, codec)))
}

fn metadata(file: &lofty::file::TaggedFile, codec: Option<&str>) -> Metadata {
    let tags = file.primary_tag().into_iter().chain(file.tags());
    let duration = u32::try_from(file.properties().duration().as_secs())
        .ok()
        .filter(|seconds| *seconds > 0);
    Metadata {
        native: Some(native_metadata::parser::extract(file, codec)),
        title: tags.clone().find_map(|tag| nonempty(tag.title())),
        artist: tags.clone().find_map(|tag| nonempty(tag.artist())),
        album: tags.clone().find_map(|tag| nonempty(tag.album())),
        duration,
    }
}

fn nonempty(value: Option<Cow<'_, str>>) -> Option<String> {
    let value = value?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(crate) fn is_m3u_path(path: &Path) -> bool {
    has_extension(path, &["m3u", "m3u8"])
}

pub(in crate::storage) fn is_audio_path(path: &Path) -> bool {
    has_extension(path, AUDIO_EXTENSIONS)
}

fn has_extension(path: &Path, choices: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            choices
                .iter()
                .any(|choice| choice.eq_ignore_ascii_case(extension))
        })
}

pub(in crate::storage) fn display_path(path: &Path) -> Cow<'_, Path> {
    if let Some(unc) = path
        .to_str()
        .and_then(|path| path.strip_prefix(r"\\?\UNC\"))
    {
        Cow::Owned(PathBuf::from(format!(r"\\{unc}")))
    } else if let Some(drive) = path.to_str().and_then(|path| path.strip_prefix(r"\\?\"))
        && drive.as_bytes().get(1) == Some(&b':')
    {
        Cow::Borrowed(Path::new(drive))
    } else {
        Cow::Borrowed(path)
    }
}

fn input_error(path: &Path, issue: &str) -> StoreError {
    let name = path.file_name().unwrap_or(path.as_os_str());
    StoreError::PlaylistInput(trf!(
        "playlist-backend.import.path-error",
        name = name.to_string_lossy(),
        issue
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_metadata_first_import_reuses_measured_tags_and_invalidates_changed_bytes() {
        let home = tempfile::tempdir().unwrap();
        let music = tempfile::tempdir().unwrap();
        let path = music.path().join("sample.wav");
        super::super::tests::write_wave(&path);
        let store = crate::storage::Store::open(home.path()).unwrap();
        let mut connection = store.connect().unwrap();
        let mut reused = 0;
        let scan = |connection: &mut Connection, reused: &mut usize| {
            let staged = stage_tracks(
                connection,
                std::slice::from_ref(&path),
                &AtomicBool::new(false),
                &mut |p| {
                    if let ImportProgress::Reading { reused: n, .. } = p {
                        *reused = n;
                    }
                },
            )
            .unwrap();
            assert_eq!(staged.count, 1);
            connection
                .execute_batch("DROP TABLE temp.import_track")
                .unwrap();
        };
        scan(&mut connection, &mut reused);
        assert_eq!(reused, 0);
        let key = fs::canonicalize(&path).unwrap();
        let display = display_path(&key);
        let key = display.to_str().unwrap();
        assert_eq!(
            native_metadata::read(&connection, key)
                .unwrap()
                .unwrap()
                .codec
                .as_deref(),
            Some("pcm")
        );
        scan(&mut connection, &mut reused);
        assert_eq!(reused, 1);
        let stamp = crate::storage::native_inventory::stamp::path(&path)
            .unwrap()
            .0;
        connection
            .execute(
                "INSERT INTO native_file(path,stamp,fingerprint,available) VALUES (?1,?2,'test',1)",
                params![key, stamp],
            )
            .unwrap();
        assert_eq!(native_metadata::read_all(&connection).unwrap().len(), 1);
        let before = fs::metadata(&path).unwrap();
        let replacement_path = music.path().join("replacement.wav");
        let mut bytes = fs::read(&path).unwrap();
        let title = bytes.windows(5).position(|w| w == b"Tones").unwrap();
        bytes[title..title + 5].copy_from_slice(b"Other");
        fs::write(&replacement_path, bytes).unwrap();
        File::options()
            .write(true)
            .open(&replacement_path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(before.modified().unwrap()))
            .unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(&replacement_path, &path).unwrap();
        let after = fs::metadata(&path).unwrap();
        assert_eq!(
            (after.len(), after.modified().unwrap()),
            (before.len(), before.modified().unwrap())
        );
        assert!(native_metadata::read(&connection, key).unwrap().is_none());
        let new_stamp = crate::storage::native_inventory::stamp::path(&path)
            .unwrap()
            .0;
        assert_ne!(stamp, new_stamp);
        connection
            .execute(
                "UPDATE native_file SET stamp=?1 WHERE path=?2",
                params![new_stamp, key],
            )
            .unwrap();
        assert!(native_metadata::read_all(&connection).unwrap().is_empty());
        scan(&mut connection, &mut reused);
        assert_eq!(reused, 0);
        let evidence = native_metadata::read_all(&connection).unwrap();
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].1.title.as_deref(), Some("Other"));
        fs::write(&path, b"not readable by Lofty").unwrap();
        scan(&mut connection, &mut reused);
        assert_eq!(reused, 0);
        assert!(native_metadata::read(&connection, key).unwrap().is_none());
    }

    #[test]
    fn m3u8_exported_metadata_survives_file_access_errors_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let root = display_path(&root);
        super::super::tests::write_wave(&root.join("healthy.wav"));
        let entries = [
            ("denied.wav", "Доступ закрыт"),
            ("healthy.wav", "Из снимка"),
            ("network.wav", "Нет связи"),
            ("raced.wav", "Файл исчез"),
            ("denied.wav", "Повтор"),
        ];
        let mut manifest = String::from("#EXTM3U\n");
        for (file, title) in entries {
            let metadata = serde_json::to_string(&M3uTrackMetadata {
                title: title.into(),
                artist: "Исполнитель".into(),
                album: Some("Альбом".into()),
                duration: Some(12),
            })
            .unwrap();
            manifest.push_str(&format!(
                "{M3U_TRACK_METADATA_PREFIX}{metadata}\n./{file}\n"
            ));
        }
        let playlist = root.join("test.m3u8");
        fs::write(&playlist, manifest).unwrap();
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::super::MIGRATION).unwrap();
        let staged = stage(
            &mut connection,
            &AtomicBool::new(false),
            &mut |_| {},
            |scan| {
                import_m3u(&playlist, scan, |path| {
                    match path.file_name().unwrap().to_str().unwrap() {
                        "denied.wav" => Err(io::ErrorKind::PermissionDenied.into()),
                        "network.wav" => Err(io::ErrorKind::NetworkUnreachable.into()),
                        "raced.wav" => Err(io::ErrorKind::NotFound.into()),
                        _ => inspect_exported_audio(path),
                    }
                })
            },
        )
        .unwrap();
        assert_eq!(staged.count, entries.len());

        let mut statement = connection
            .prepare("SELECT path, title, artist, album, duration FROM temp.import_track ORDER BY ordinal")
            .unwrap();
        let mut rows = statement.query([]).unwrap();
        for (file, title) in entries {
            let row = rows.next().unwrap().unwrap();
            let path: String = row.get(0).unwrap();
            assert_eq!(Path::new(&path), root.join(file));
            assert_eq!(row.get::<_, String>(1).unwrap(), title);
            assert_eq!(row.get::<_, String>(2).unwrap(), "Исполнитель");
            assert_eq!(row.get::<_, String>(3).unwrap(), "Альбом");
            assert_eq!(row.get::<_, u32>(4).unwrap(), 12);
        }
        assert!(rows.next().unwrap().is_none());
    }

    #[test]
    fn m3u8_exported_metadata_rejects_invalid_paths_and_directories() {
        let folder = tempfile::tempdir().unwrap();
        let directory = folder.path().join("folder.wav");
        fs::create_dir(&directory).unwrap();
        for path in [
            directory,
            folder.path().join("missing.txt"),
            folder.path().join("bad\0.wav"),
        ] {
            assert!(matches!(
                resolve_exported_audio(&path, inspect_exported_audio),
                Err(StoreError::PlaylistInput(_))
            ));
        }
        let invalid = folder.path().join("invalid.wav");
        for error in [io::ErrorKind::InvalidInput, io::ErrorKind::InvalidFilename] {
            assert!(matches!(
                resolve_exported_audio(&invalid, |_| Err(error.into())),
                Err(StoreError::PlaylistInput(_))
            ));
        }
    }
}
