use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{BufReader, Cursor, Read, Seek},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use lofty::{
    config::ParseOptions,
    file::{TaggedFile, TaggedFileExt as _},
    picture::PictureType,
    probe::Probe,
};
use sha2::{Digest, Sha256};

use crate::{
    playlist::PlaylistTrack,
    storage::{Store, StoreError},
};

const COVER_SCHEME: &str = "mediadeka-original-cover:";
const MAX_COVER_BYTES: usize = 1024 * 1024;

pub(crate) fn cover_locator(path: &Path, digest: &str) -> Option<String> {
    if !path.is_absolute() || !looks_like_managed_library_file(path) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let locator = format!("{COVER_SCHEME}{name}@{digest}");
    cover_file_name(&locator)?;
    Some(locator)
}

pub(crate) fn cover_file_name(locator: &str) -> Option<&str> {
    let (name, cover_hash) = locator.strip_prefix(COVER_SCHEME)?.split_once('@')?;
    super::decode_hash::<32>(cover_hash).ok()?;
    let (hash, extension) = name.split_once('.')?;
    super::decode_hash::<32>(hash).ok()?;
    (!hash
        .bytes()
        .chain(cover_hash.bytes())
        .any(|byte| byte.is_ascii_uppercase())
        && matches!(
            extension,
            "flac" | "wav" | "aiff" | "mp3" | "aac" | "opus" | "ogg"
        ))
    .then_some(name)
}

pub(crate) fn embedded_cover(
    profile: &Path,
    locator: &str,
    stopped: &AtomicBool,
) -> Option<Vec<u8>> {
    if stopped.load(Ordering::Acquire) {
        return None;
    }
    let name = cover_file_name(locator)?;
    let store = Store::open(profile).ok()?;
    let root = store.acquired_library_root().ok()?;
    let path = root.join(name);
    let (_, _, track) = store.acquired_playlist_track(&path).ok()??;
    if track.artwork.as_deref() != Some(locator) {
        return None;
    }
    let expected = super::decode_hash::<32>(locator.split_once('@')?.1).ok()?;
    let file = open_published(&root, &path).ok()?;
    let before = file.metadata().ok()?;
    if before.len() > 512 * 1024 * 1024 {
        return None;
    }
    let mut reader = BufReader::new(&file);
    reader.rewind().ok()?;
    let tagged = Probe::new(reader)
        .guess_file_type()
        .ok()?
        .options(ParseOptions::new().read_properties(false))
        .read()
        .ok()?;
    let cover = supported_covers(&tagged)
        .map(|(bytes, _)| bytes)
        .find(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)) == expected)?;
    check_current(&root, &path, &file, &before).ok()?;
    (!stopped.load(Ordering::Acquire)).then(|| cover.to_vec())
}

pub(crate) fn cover_digest(tagged: &TaggedFile) -> Option<String> {
    for (bytes, format) in supported_covers(tagged) {
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        if reader.decode().is_ok() {
            return Some(format!("{:x}", Sha256::digest(bytes)));
        }
    }
    None
}

fn supported_covers(tagged: &TaggedFile) -> impl Iterator<Item = (&[u8], image::ImageFormat)> {
    let pictures = tagged.tags().iter().flat_map(|tag| tag.pictures());
    pictures
        .clone()
        .filter(|picture| picture.pic_type() == PictureType::CoverFront)
        .chain(pictures.filter(|picture| picture.pic_type() != PictureType::CoverFront))
        .filter_map(|picture| {
            let bytes = picture.data();
            if !(1..=MAX_COVER_BYTES).contains(&bytes.len()) {
                return None;
            }
            let format = image::guess_format(bytes).ok()?;
            matches!(
                format,
                image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
            )
            .then_some((bytes, format))
        })
}

#[cfg(test)]
pub(crate) fn import_published(
    store: &Store,
    library_root: &Path,
    path: &Path,
    expected_sha256: &[u8; 32],
    fallback_title: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<(i64, PlaylistTrack), StoreError> {
    import_published_checked(
        store,
        library_root,
        path,
        expected_sha256,
        fallback_title,
        cancelled,
        || Ok(()),
    )
}

pub(crate) fn import_published_checked(
    store: &Store,
    library_root: &Path,
    path: &Path,
    expected_sha256: &[u8; 32],
    fallback_title: Option<&str>,
    cancelled: &AtomicBool,
    check_authorized: impl Fn() -> Result<(), StoreError>,
) -> Result<(i64, PlaylistTrack), StoreError> {
    let root = store.acquired_library_root()?;
    if root != library_root {
        return Err(StoreError::LocalChangeRejected);
    }
    let (file, before) = verified_file(&root, path, expected_sha256, cancelled)?;
    store.index_acquired_file(path, &file, fallback_title, cancelled, || {
        check_current(&root, path, &file, &before)?;
        check_authorized()
    })
}

pub(crate) fn find_playable(
    store: &Store,
    path: &Path,
    expected_sha256: &[u8; 32],
) -> Result<(i64, usize, PlaylistTrack), StoreError> {
    find_playable_checked(store, path, expected_sha256, &AtomicBool::new(false))
}

pub(crate) struct OriginalEvidence {
    root: PathBuf,
    path: PathBuf,
    hash: [u8; 32],
}

impl OriginalEvidence {
    pub(crate) fn verify(self, cancelled: &AtomicBool) -> bool {
        self.verify_file(cancelled, |_| true)
    }

    #[cfg(windows)]
    pub(crate) fn verify_bound(self, path: &Path, cancelled: &AtomicBool) -> bool {
        let Ok(bound) = File::open(path) else {
            return false;
        };
        self.verify_file(cancelled, |original| {
            native_file_id(original)
                .ok()
                .zip(native_file_id(&bound).ok())
                .is_some_and(|(original, bound)| original == bound)
        })
    }

    fn verify_file(self, cancelled: &AtomicBool, same_file: impl FnOnce(&File) -> bool) -> bool {
        verified_file(&self.root, &self.path, &self.hash, cancelled).is_ok_and(|(file, before)| {
            same_file(&file)
                && check_current(&self.root, &self.path, &file, &before).is_ok()
                && !cancelled.load(Ordering::Acquire)
        })
    }

    pub(crate) fn declared_version(&self, store: &Store) -> Option<crate::model::ContentVersion> {
        let journal = super::jobs::offline::OfflineJournal::open(store.directory()).ok()??;
        journal.imported_version(&self.hash).ok().flatten()
    }
}

pub(crate) fn looks_like_managed_library_file(path: &Path) -> bool {
    fn has_acquisition_library(path: &Path) -> bool {
        path.ancestors().skip(1).any(|parent| {
            parent
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.eq_ignore_ascii_case("library")
                        && parent
                            .parent()
                            .and_then(Path::file_name)
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.eq_ignore_ascii_case("torrent-acquisition"))
                })
        })
    }

    fn has_digest_name(path: &Path) -> bool {
        path.file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    }

    has_digest_name(path) && has_acquisition_library(path)
}

pub(crate) fn original_evidence(store: &Store, path: &Path) -> Option<OriginalEvidence> {
    if !path.is_absolute() {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let hash = super::decode_hash::<32>(stem).ok()?;
    let named = fs::symlink_metadata(path).ok()?;
    if !named.is_file() || redirected(&named) {
        return None;
    }
    let path = path.canonicalize().ok()?;
    let root = store.acquired_library_root().ok()?;
    verify_path(&root, &path).ok()?;
    store.acquired_playlist_track(&path).ok()??;
    Some(OriginalEvidence { root, path, hash })
}

#[cfg(test)]
pub(crate) fn has_verified_original(store: &Store, path: &Path, cancelled: &AtomicBool) -> bool {
    !cancelled.load(Ordering::Acquire)
        && original_evidence(store, path).is_some_and(|evidence| evidence.verify(cancelled))
}

pub(crate) fn offline_collection_local(
    profile_dir: &Path,
    path: &Path,
    stop: &AtomicBool,
) -> Option<std::path::PathBuf> {
    if stop.load(Ordering::Acquire) || !path.is_absolute() {
        return None;
    }
    let named = fs::symlink_metadata(path).ok()?;
    if !named.is_file() || redirected(&named) || named.len() == 0 {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    let profile = profile_dir.canonicalize().ok()?;
    let acquisition = profile.join("torrent-acquisition");
    let library = acquisition.join("library");
    let managed = canonical.starts_with(&acquisition);
    let names = |target: &str| {
        canonical.ancestors().skip(1).any(|ancestor| {
            ancestor
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(target))
        })
    };
    if names("sound-cache")
        || (!managed && names("torrent-acquisition"))
        || (managed && canonical.parent() != Some(library.as_path()))
        || !Store::indexed_offline_path(
            &profile,
            &canonical,
            path,
            managed.then_some(library.as_path()),
        )
        .ok()?
    {
        return None;
    }
    if managed {
        let hash = super::decode_hash::<32>(canonical.file_stem()?.to_str()?).ok()?;
        let evidence = OriginalEvidence {
            root: library,
            path: canonical.clone(),
            hash,
        };
        if !evidence.verify(stop) {
            return None;
        }
    } else {
        let file = File::open(&canonical).ok()?;
        let held = file.metadata().ok()?;
        if !held.is_file()
            || held.len() != named.len()
            || held.modified().ok()? != named.modified().ok()?
        {
            return None;
        }
    }
    (!stop.load(Ordering::Acquire)).then_some(canonical)
}

fn find_playable_checked(
    store: &Store,
    path: &Path,
    expected_sha256: &[u8; 32],
    cancelled: &AtomicBool,
) -> Result<(i64, usize, PlaylistTrack), StoreError> {
    let root = store.acquired_library_root()?;
    let track = store
        .acquired_playlist_track(path)?
        .ok_or(StoreError::LocalChangeRejected)?;
    let (file, before) = verified_file(&root, path, expected_sha256, cancelled)?;
    check_current(&root, path, &file, &before)?;
    Ok(track)
}

fn verified_file(
    root: &Path,
    path: &Path,
    expected_sha256: &[u8; 32],
    cancelled: &AtomicBool,
) -> Result<(File, Metadata), StoreError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(StoreError::ImportCancelled);
    }
    let digest_stem = format!(
        "{:x}",
        sha2::digest::Output::<Sha256>::from(*expected_sha256)
    );
    if path.file_stem().and_then(|part| part.to_str()) != Some(digest_stem.as_str()) {
        return Err(StoreError::LocalChangeRejected);
    }
    let file = open_published(root, path)?;
    let before = file.metadata()?;
    if before.len() > 512 * 1024 * 1024 {
        return Err(StoreError::LocalChangeRejected);
    }
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    let mut reader = &file;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(StoreError::ImportCancelled);
        }
        let length = reader.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        size += length as u64;
        if size > before.len() {
            return Err(StoreError::LocalChangeRejected);
        }
        digest.update(&buffer[..length]);
    }
    if size != before.len() || <[u8; 32]>::from(digest.finalize()) != *expected_sha256 {
        return Err(StoreError::LocalChangeRejected);
    }
    Ok((file, before))
}

fn check_current(
    root: &Path,
    path: &Path,
    file: &File,
    before: &Metadata,
) -> Result<(), StoreError> {
    verify_path(root, path)?;
    if !same_original(before, &fs::symlink_metadata(path)?)
        || !same_original(before, &file.metadata()?)
    {
        return Err(StoreError::LocalChangeRejected);
    }
    #[cfg(windows)]
    {
        let pinned = native_file_id(file)?;
        if pinned != native_file_id(&open_published(root, path)?)? {
            return Err(StoreError::LocalChangeRejected);
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn native_file_id(file: &File) -> Result<(u32, u64), StoreError> {
    use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if info.nNumberOfLinks != 1 || index == 0 {
        return Err(StoreError::LocalChangeRejected);
    }
    Ok((info.dwVolumeSerialNumber, index))
}

fn open_published(root: &Path, path: &Path) -> Result<File, StoreError> {
    verify_path(root, path)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path)?;
    let actual = file.metadata()?;
    if !same_original(&actual, &fs::symlink_metadata(path)?) {
        return Err(StoreError::LocalChangeRejected);
    }
    Ok(file)
}

fn verify_path(root: &Path, path: &Path) -> Result<(), StoreError> {
    if path.parent() != Some(root)
        || !root.is_absolute()
        || !path.file_stem().and_then(|v| v.to_str()).is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err(StoreError::LocalChangeRejected);
    }
    let owner = root.parent().ok_or(StoreError::LocalChangeRejected)?;
    for directory in [owner, root] {
        let metadata = fs::symlink_metadata(directory)?;
        if !metadata.is_dir() || redirected(&metadata) || directory.canonicalize()? != directory {
            return Err(StoreError::LocalChangeRejected);
        }
    }
    let leaf = fs::symlink_metadata(path)?;
    if !leaf.is_file() || redirected(&leaf) || leaf.len() == 0 || path.canonicalize()? != path {
        return Err(StoreError::LocalChangeRejected);
    }
    Ok(())
}

fn redirected(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

fn same_original(original: &Metadata, current: &Metadata) -> bool {
    if !current.is_file()
        || redirected(current)
        || !original.is_file()
        || redirected(original)
        || original.len() != current.len()
        || original
            .modified()
            .ok()
            .zip(current.modified().ok())
            .is_none_or(|(a, b)| a != b)
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        original.dev() == current.dev()
            && original.ino() == current.ino()
            && original.nlink() == 1
            && current.nlink() == 1
            && original.ctime() == current.ctime()
            && original.ctime_nsec() == current.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        original
            .created()
            .ok()
            .zip(current.created().ok())
            .is_some_and(|(a, b)| a == b)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, io::Cursor};

    use lofty::{config::WriteOptions, picture::Picture, tag::TagExt as _};

    use super::*;

    #[test]
    fn indexed_album_uses_the_second_tracks_embedded_cover_after_reopen() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let root = store.acquired_library_root().unwrap();
        fs::create_dir_all(&root).unwrap();
        let stop = AtomicBool::new(false);
        let first = include_bytes!("../../tests/torrent_acquisition_chain/one.flac");
        let first_hash = Sha256::digest(first);
        let first_path = root.join(format!("{first_hash:x}.flac"));
        fs::write(&first_path, first).unwrap();
        assert!(
            import_published(&store, &root, &first_path, &first_hash.into(), None, &stop)
                .unwrap()
                .1
                .artwork
                .is_none()
        );
        let audio = profile.path().join("source.flac");
        fs::write(
            &audio,
            include_bytes!("../../tests/torrent_acquisition_chain/two.flac"),
        )
        .unwrap();
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(8, 8)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.rewind().unwrap();
        let mut cover = Picture::from_reader(&mut png).unwrap();
        cover.set_pic_type(PictureType::CoverFront);
        let file = Probe::open(&audio).unwrap().read().unwrap();
        let mut tag = file.primary_tag().unwrap().clone();
        tag.push_picture(cover);
        tag.save_to_path(&audio, WriteOptions::default()).unwrap();

        let hash = Sha256::digest(fs::read(&audio).unwrap());
        let dest = root.join(format!("{hash:x}.flac"));
        fs::rename(audio, &dest).unwrap();
        let hash = hash.into();
        let png = png.into_inner();
        let cover_hash = format!("{:x}", Sha256::digest(&png));
        let locator = cover_locator(&dest, &cover_hash).unwrap();
        assert!(embedded_cover(profile.path(), &locator, &stop).is_none());
        let (_, track) = import_published(&store, &root, &dest, &hash, None, &stop).unwrap();
        assert_eq!(track.artwork.as_deref(), Some(locator.as_str()));
        assert_eq!(track.title, "Fixture two");
        assert_eq!(track.artist, "Generated tones");
        assert_eq!(track.album.as_deref(), Some("Mediadeka loopback"));
        drop(store);
        let reopened = Store::open(profile.path()).unwrap();
        let indexed = reopened.local_library_tracks().unwrap();
        assert_eq!(indexed.len(), 2);
        assert_eq!(indexed[0].1.title, "Fixture one");
        assert!(indexed[0].1.artwork.is_none());
        let albums = crate::music::library::read_local_library(
            &reopened,
            crate::providers::collections::CollectionKind::Albums,
        )
        .unwrap();
        let [album] = albums.as_slice() else {
            panic!("both tracks should group into the same local album")
        };
        assert_eq!(album.artwork.as_deref(), Some(locator.as_str()));
        assert_eq!(embedded_cover(profile.path(), &locator, &stop), Some(png));
        let backup_bytes = reopened.export_profile_backup().unwrap();
        let backup: serde_json::Value = serde_json::from_slice(&backup_bytes).unwrap();
        let rows = backup["sections"]["playlists"]["playlists"][0]["tracks"]
            .as_array()
            .unwrap();
        assert!(rows[0].get("embedded_cover_sha256").is_none());
        assert_eq!(rows[1]["embedded_cover_sha256"], cover_hash);
        reopened
            .import_profile_backup(&backup_bytes, crate::storage::ImportPolicy::Replace)
            .unwrap();
        assert_eq!(
            reopened.local_library_tracks().unwrap()[1]
                .1
                .artwork
                .as_deref(),
            Some(locator.as_str())
        );
        let false_locator = cover_locator(&first_path, &cover_hash).unwrap();
        assert!(embedded_cover(profile.path(), &false_locator, &stop).is_none());
        assert!(
            cover_file_name(&format!(
                "{COVER_SCHEME}../{}@{cover_hash}",
                dest.file_name().unwrap().to_string_lossy()
            ))
            .is_none()
        );
        fs::write(&dest, b"changed").unwrap();
        assert!(embedded_cover(profile.path(), &locator, &stop).is_none());
    }

    #[test]
    fn withdrawn_authority_rolls_back_library_index_at_final_validation() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let root = store.acquired_library_root().unwrap();
        fs::create_dir_all(&root).unwrap();
        let bytes = include_bytes!("../../tests/torrent_acquisition_chain/one.flac");
        let digest = Sha256::digest(bytes);
        let path = root.join(format!("{digest:x}.flac"));
        fs::write(&path, bytes).unwrap();
        let digest = digest.into();
        let cancelled = AtomicBool::new(false);
        let checks = Cell::new(0);
        let run = import_published_checked(
            &store,
            &root,
            &path,
            &digest,
            Some("Read-only verification fixture"),
            &cancelled,
            || {
                let at = checks.get() + 1;
                checks.set(at);
                if at >= 3 {
                    Err(StoreError::LocalChangeRejected)
                } else {
                    Ok(())
                }
            },
        );
        assert!(matches!(run, Err(StoreError::LocalChangeRejected)));
        assert_eq!(checks.get(), 3);
        assert!(store.local_playlists().unwrap().is_empty());
        assert!(store.acquired_playlist_track(&path).unwrap().is_none());
        assert_eq!(fs::read(&path).unwrap(), bytes);

        let (id, track) =
            import_published(&store, &root, &path, &digest, None, &cancelled).unwrap();
        assert!(matches!(
            import_published_checked(&store, &root, &path, &digest, None, &cancelled, || Err(
                StoreError::LocalChangeRejected
            )),
            Err(StoreError::LocalChangeRejected)
        ));
        assert_eq!(store.local_library_tracks().unwrap(), vec![(id, track)]);
    }
}
