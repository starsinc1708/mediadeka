use std::{
    fs,
    io::Write as _,
    path::{Component, Path},
};

use crate::playlist::{Media, Playlist, PlaylistTrack};

use super::{
    M3U_BYTES_LIMIT, M3U_TRACK_METADATA_PREFIX, M3uTrackMetadata, Result, Store, StoreError,
    imports::{display_path, is_audio_path},
};

impl Store {
    pub(crate) fn write_m3u8(playlist: &Playlist, destination: &Path) -> Result<()> {
        if !destination
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("m3u8"))
        {
            return Err(export_error("Выберите имя файла с расширением M3U8."));
        }
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let directory = fs::canonicalize(parent)?;
        let name = destination.file_name().ok_or(StoreError::InvalidData)?;
        let mut output = tempfile::NamedTempFile::new_in(&directory)?;
        let mut bytes = b"#EXTM3U\n".len();
        output.write_all(b"#EXTM3U\n")?;
        let base = display_path(&directory);
        for track in &playlist.tracks {
            let entry = export_entry(&base, track)?;
            bytes += entry.len();
            if bytes > M3U_BYTES_LIMIT {
                return Err(export_error("Размер плейлиста M3U8 превышает 8 МБ."));
            }
            output.write_all(entry.as_bytes())?;
        }
        output.as_file().sync_all()?;
        output
            .persist(directory.join(name))
            .map_err(|error| error.error)?;
        Ok(())
    }
}

fn export_entry(base: &Path, track: &PlaylistTrack) -> Result<String> {
    let Some(Media::File(path)) = &track.media else {
        return Err(export_error(
            "Плейлист содержит запись без локального файла.",
        ));
    };
    if !is_audio_path(path) {
        return Err(export_error(
            "Расширение аудиофайла не поддерживается при импорте M3U8.",
        ));
    }
    let path = relative_m3u_path(base, &display_path(path))?;
    let metadata = serde_json::to_string(&M3uTrackMetadata {
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        duration: track.duration,
    })?;
    let duration = track.duration.map_or(-1, i64::from);
    let title = track.title.replace(['\r', '\n'], " ");
    Ok(format!(
        "#EXTINF:{duration},{title}\n{M3U_TRACK_METADATA_PREFIX}{metadata}\n{path}\n"
    ))
}

fn relative_m3u_path(base: &Path, path: &Path) -> Result<String> {
    let mut base_components = base.components().peekable();
    let mut path_components = path.components().peekable();
    if let Some(Component::Prefix(base_prefix)) = base_components.peek().copied() {
        match path_components.next() {
            Some(Component::Prefix(path_prefix))
                if base_prefix == path_prefix
                    || base_prefix
                        .as_os_str()
                        .eq_ignore_ascii_case(path_prefix.as_os_str()) =>
            {
                base_components.next();
            }
            _ => {
                return Err(export_error(
                    "Для файлов на другом диске или сетевом ресурсе нельзя записать относительный путь.",
                ));
            }
        }
    }
    if base_components.next() != Some(Component::RootDir)
        || path_components.next() != Some(Component::RootDir)
    {
        return Err(export_error(
            "Не удалось построить относительный путь к файлу.",
        ));
    }
    while let (Some(base), Some(path)) = (base_components.peek(), path_components.peek()) {
        if base != path {
            break;
        }
        base_components.next();
        path_components.next();
    }
    let up = base_components.count();
    let mut relative = if up == 0 {
        "./".to_owned()
    } else {
        "../".repeat(up)
    };
    let mut separator = "";
    for component in path_components {
        let element = component
            .as_os_str()
            .to_str()
            .ok_or_else(|| export_error("Путь к файлу не представим в UTF-8."))?;
        relative.push_str(separator);
        relative.push_str(element);
        separator = "/";
    }
    if separator.is_empty() || relative.contains(['\r', '\n']) || relative.trim_end() != relative {
        return Err(export_error("Путь к файлу не представим строкой M3U8."));
    }
    Ok(relative)
}

fn export_error(message: &str) -> StoreError {
    StoreError::PlaylistInput(message.into())
}
