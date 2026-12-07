use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::trf;

use super::{
    EpisodeId, ResumeKey, SeasonId, SourceId, TitleId, TitleKind, VideoId, file_resume_key,
};

const VIDEO_EXTENSIONS: [&str; 10] = [
    "mkv", "mp4", "m4v", "avi", "mov", "webm", "wmv", "ts", "m2ts", "flv",
];

const RELEASE_TAGS: [&str; 13] = [
    "2160p", "1080p", "720p", "480p", "4k", "bluray", "brrip", "webrip", "webdl", "web-dl", "x264",
    "x265", "hevc",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedName {
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<u16>,
    pub season: Option<u16>,
    pub episode: Option<u16>,
    pub episode_name: String,
}

#[derive(Clone, Debug)]
pub struct ScannedVideo {
    pub id: VideoId,
    pub title_id: TitleId,
    pub season_id: Option<SeasonId>,
    pub episode_id: Option<EpisodeId>,
    pub kind: TitleKind,
    pub title: String,
    pub year: Option<u16>,
    pub season: Option<u16>,
    pub episode: Option<u16>,
    pub episode_name: String,
    pub locator: String,
    pub size_bytes: u64,
    pub modified_at_ms: u64,
    pub resume_key: ResumeKey,
}

#[derive(Clone, Debug, Default)]
pub struct FolderScan {
    pub files: Vec<ScannedVideo>,
}

pub fn scan_folder(source: &SourceId, root: &Path) -> std::io::Result<FolderScan> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if directory != root => {
                let _ = error;
                continue;
            }
            Err(error) => return Err(error),
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
                continue;
            }
            if !kind.is_file() || !is_video(&entry.path()) {
                continue;
            }
            if let Some(video) = scanned_video(source, &entry.path()) {
                files.push(video);
            }
        }
    }
    files.sort_by(|left, right| left.locator.cmp(&right.locator));
    Ok(FolderScan { files })
}

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            VIDEO_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn scanned_video(source: &SourceId, path: &Path) -> Option<ScannedVideo> {
    let canonical = fs::canonicalize(path).ok()?;
    let metadata = fs::metadata(&canonical).ok()?;
    let modified = metadata.modified().ok()?;
    let modified_nanos = modified.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let locator = canonical.to_string_lossy().into_owned();
    let parsed = parse_name(path.file_stem()?.to_str()?);
    let title_id = TitleId::for_title(
        parsed.kind,
        &[&title_key(&parsed.title), &year_key(parsed.year)],
    );
    let (season_id, episode_id) = match (parsed.season, parsed.episode) {
        (Some(season), Some(episode)) => (
            Some(SeasonId::for_season(&title_id, season)),
            Some(EpisodeId::for_episode(&title_id, season, episode)),
        ),
        _ => (None, None),
    };
    Some(ScannedVideo {
        id: VideoId::for_video(source, &locator),
        title_id,
        season_id,
        episode_id,
        kind: parsed.kind,
        title: parsed.title,
        year: parsed.year,
        season: parsed.season,
        episode: parsed.episode,
        episode_name: parsed.episode_name,
        locator,
        size_bytes: metadata.len(),
        modified_at_ms: u64::try_from(modified_nanos / 1_000_000).unwrap_or(u64::MAX),
        resume_key: file_resume_key(&canonical, metadata.len(), modified_nanos),
    })
}

pub fn parse_name(stem: &str) -> ParsedName {
    if let Some((title, season, episode, remainder)) = episode_marker(stem) {
        let (mut title, year) = split_year(&title);
        if title.is_empty() {
            title = clean(stem).unwrap_or_else(|| stem.to_owned());
        }
        let fallback = trf!("video.episode-name", episode);
        let episode_name = clean(&remainder);
        return ParsedName {
            kind: TitleKind::Series,
            title,
            year,
            season: Some(season),
            episode: Some(episode),
            episode_name: episode_name.unwrap_or(fallback),
        };
    }
    let (mut title, year) = split_year(stem);
    if title.is_empty() {
        title = stem.to_owned();
    }
    ParsedName {
        kind: TitleKind::Movie,
        title,
        year,
        season: None,
        episode: None,
        episode_name: String::new(),
    }
}

fn episode_marker(stem: &str) -> Option<(String, u16, u16, String)> {
    let bytes = stem.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if matches!(bytes[index], b's' | b'S') {
            let mut cursor = index + 1;
            let season_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > season_start
                && cursor < bytes.len()
                && matches!(bytes[cursor], b'e' | b'E')
                && bytes.get(cursor + 1).is_some_and(u8::is_ascii_digit)
            {
                let season = stem[season_start..cursor].parse().ok()?;
                let episode_start = cursor + 1;
                let mut end = episode_start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                let episode = stem[episode_start..end].parse().ok()?;
                return Some((
                    stem[..index].to_owned(),
                    season,
                    episode,
                    stem[end..].to_owned(),
                ));
            }
        }
        if bytes[index].is_ascii_digit() {
            let mut cursor = index;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > index
                && cursor + 1 < bytes.len()
                && matches!(bytes[cursor], b'x' | b'X')
                && bytes[cursor + 1].is_ascii_digit()
            {
                let season = stem[index..cursor].parse().ok()?;
                let episode_start = cursor + 1;
                let mut end = episode_start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                let episode = stem[episode_start..end].parse().ok()?;
                return Some((
                    stem[..index].to_owned(),
                    season,
                    episode,
                    stem[end..].to_owned(),
                ));
            }
            index = cursor;
            continue;
        }
        index += 1;
    }
    None
}

fn split_year(value: &str) -> (String, Option<u16>) {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index + 4 <= bytes.len() {
        if bytes[index].is_ascii_digit() {
            let mut end = index;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end - index == 4
                && let Ok(year) = value[index..end].parse::<u16>()
                && (1870..=2200).contains(&year)
            {
                let mut title = String::with_capacity(value.len());
                title.push_str(&value[..index]);
                title.push(' ');
                title.push_str(&value[end..]);
                return (
                    clean(&title).unwrap_or_else(|| clean(value).unwrap_or_default()),
                    Some(year),
                );
            }
            index = end;
            continue;
        }
        index += 1;
    }
    (clean(value).unwrap_or_default(), None)
}

fn clean(value: &str) -> Option<String> {
    let words = value
        .split(|character: char| !(character.is_alphanumeric() || character == '\''))
        .filter(|word| !word.is_empty())
        .filter(|word| !RELEASE_TAGS.contains(&word.to_ascii_lowercase().as_str()))
        .collect::<Vec<_>>();
    let result = words.join(" ");
    (!result.is_empty()).then_some(result)
}

fn title_key(title: &str) -> String {
    title.to_lowercase()
}

fn year_key(year: Option<u16>) -> String {
    year.map_or_else(String::new, |year| year.to_string())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}
