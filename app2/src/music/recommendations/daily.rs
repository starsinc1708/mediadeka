use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{
    music::{library::Scope, likes::LikeIdentity, normalized},
    playback::QueueEntry,
    playlist::{Media, PlaylistKey, PlaylistTrack},
    storage::{FavoriteScope, SpaceKind, Store, StoreError},
};

use super::{Mode, Reaction, home_snapshot, hybrid::Basis, ranking::MIX_LENGTH, wave::Access};

const VERSION: u8 = 1;
const SLOT_BYTES: usize = 512 * 1024;
const DAY: i64 = 86_400;
const RECENT_WINDOW_DAYS: i64 = 30;
const RECENT_CANDIDATES: usize = 96;
const REPEAT_CANDIDATES: usize = 96;
const FORGOTTEN_CANDIDATES: usize = 96;
const FAVORITE_ARTIST_CANDIDATES: usize = 96;
const WEEKLY_OBSERVED_DAYS: i64 = 30;
const WEEKLY_CANDIDATE_DAYS: i64 = 90;
const WEEKLY_CANDIDATES: usize = 192;
const WEEKLY_MIN_ARTISTS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    All,
    Local,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Category {
    Daily,
    RecentlyAdded,
    OnRepeat,
    ForgottenFavorites,
    FavoriteArtists,
    WeeklyDiscoveries,
}

impl Category {
    pub(crate) const ALL: [Self; 6] = [
        Self::Daily,
        Self::RecentlyAdded,
        Self::OnRepeat,
        Self::ForgottenFavorites,
        Self::FavoriteArtists,
        Self::WeeklyDiscoveries,
    ];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Daily => 0,
            Self::RecentlyAdded => 1,
            Self::OnRepeat => 2,
            Self::ForgottenFavorites => 3,
            Self::FavoriteArtists => 4,
            Self::WeeklyDiscoveries => 5,
        }
    }

    pub(crate) fn today(self) -> i64 {
        match self {
            Self::OnRepeat | Self::ForgottenFavorites => chrono::Local::now()
                .date_naive()
                .signed_duration_since(chrono::DateTime::UNIX_EPOCH.date_naive())
                .num_days(),
            Self::Daily | Self::RecentlyAdded | Self::FavoriteArtists => today(),
            Self::WeeklyDiscoveries => {
                let day = today();
                day - (day + 3).rem_euclid(7)
            }
        }
    }

    pub(crate) fn next_day_delay() -> std::time::Duration {
        let now = chrono::Utc::now();
        let utc = DAY - now.timestamp().rem_euclid(DAY);
        let local = DAY
            - now
                .with_timezone(&chrono::Local)
                .naive_local()
                .and_utc()
                .timestamp()
                .rem_euclid(DAY);
        std::time::Duration::from_secs(utc.min(local) as u64)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) category: Category,
    pub(crate) space: Space,
    pub(crate) mode: Mode,
}

impl Key {
    fn slot(self) -> &'static str {
        match (self.category, self.space, self.mode) {
            (Category::Daily, Space::All, Mode::Familiar) => "all-familiar",
            (Category::Daily, Space::All, Mode::Discoveries) => "all-discoveries",
            (Category::Daily, Space::Local, Mode::Familiar) => "local-familiar",
            (Category::Daily, Space::Local, Mode::Discoveries) => "local-discoveries",
            (Category::RecentlyAdded, Space::All, _) => "all-recently-added",
            (Category::RecentlyAdded, Space::Local, _) => "local-recently-added",
            (Category::OnRepeat, Space::All, _) => "all-on-repeat",
            (Category::OnRepeat, Space::Local, _) => "local-on-repeat",
            (Category::ForgottenFavorites, Space::All, _) => "all-forgotten-favorites",
            (Category::ForgottenFavorites, Space::Local, _) => "local-forgotten-favorites",
            (Category::FavoriteArtists, Space::All, _) => "all-favorite-artists",
            (Category::FavoriteArtists, Space::Local, _) => "local-favorite-artists",
            (Category::WeeklyDiscoveries, Space::All, _) => "all-weekly-discoveries",
            (Category::WeeklyDiscoveries, Space::Local, _) => "local-weekly-discoveries",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DailyTrack {
    pub(crate) entry: QueueEntry,
    pub(crate) reasons: Vec<Basis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repeat_plays: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) favorite_artist: Option<String>,
}

impl DailyTrack {
    pub(crate) fn local_recommendation_id(&self) -> Option<String> {
        self.entry.library_file()?;
        let identity = LikeIdentity::from_track(&self.entry.playlist, &self.entry.track)?;
        (identity.provider.is_none() && identity.profile.is_none()).then_some(identity.id)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DailyMix {
    version: u8,
    slot: String,
    pub(crate) day: i64,
    pub(crate) generated_at: u64,
    pub(crate) tracks: Vec<DailyTrack>,
}

fn today() -> i64 {
    chrono::Utc::now().timestamp().div_euclid(DAY)
}

pub(crate) fn load(
    store: &Store,
    key: Key,
    day: i64,
    cancelled: &AtomicBool,
) -> Result<Option<DailyMix>, StoreError> {
    let path = store.directory().join("daily-mixes").join(key.slot());
    let Some(mix) = read(&path, key).filter(|mix| mix.day <= day) else {
        return Ok(None);
    };
    available_mix(store, key, day, mix, cancelled)
}

fn available_mix(
    store: &Store,
    key: Key,
    day: i64,
    mut mix: DailyMix,
    cancelled: &AtomicBool,
) -> Result<Option<DailyMix>, StoreError> {
    mix.tracks = available_tracks(store, key.category, day, mix.tracks, cancelled)?;
    Ok((!mix.tracks.is_empty()).then_some(mix))
}

fn available_library_track(
    store: &Store,
    entry: &QueueEntry,
) -> Result<Option<PlaylistTrack>, StoreError> {
    let Some(path) = entry.library_file() else {
        return Ok(None);
    };
    if !Path::new(path).is_file() {
        return Ok(None);
    }
    let Some((_, current)) = store.local_library_track(path)? else {
        return Ok(None);
    };
    let cached = &entry.track;
    Ok((current.title == cached.title
        && current.artist == cached.artist
        && current.album == cached.album
        && current.duration == cached.duration)
        .then_some(current))
}

pub(crate) fn save_local_mix(
    store: &Store,
    name: &str,
    entries: &[QueueEntry],
) -> Result<(i64, usize), StoreError> {
    let check_original = store.playlist_original_checker();
    let mut originals = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(path) = entry.library_file().map(Path::new) else {
            continue;
        };
        if let Some(original) = check_original(path)
            && original.matches_path(path)
            && available_library_track(store, entry)?.is_some()
        {
            originals.push(original);
        }
    }
    if originals.is_empty() {
        return Err(StoreError::InvalidData);
    }
    let id = store.freeze_local_playlist(name, &originals, &AtomicBool::new(false))?;
    Ok((id, originals.len()))
}

pub(crate) fn available_tracks(
    store: &Store,
    category: Category,
    day: i64,
    tracks: Vec<DailyTrack>,
    cancelled: &AtomicBool,
) -> Result<Vec<DailyTrack>, StoreError> {
    let hidden = (category == Category::Daily)
        .then(|| store.locally_hidden_recording_ids())
        .transpose()?;
    let dates = match category {
        Category::RecentlyAdded => Some(recent_dates(day, RECENT_WINDOW_DAYS)?),
        Category::WeeklyDiscoveries => Some(recent_dates(day, WEEKLY_CANDIDATE_DAYS)?),
        _ => None,
    };
    let repeat_candidates = (category == Category::OnRepeat)
        .then(|| repeat_candidates(store, day))
        .transpose()?;
    let forgotten_candidates = (category == Category::ForgottenFavorites)
        .then(|| forgotten_candidates(store, day))
        .transpose()?;
    let artist_candidates = (category == Category::FavoriteArtists)
        .then(|| store.local_favorite_artist_files(FAVORITE_ARTIST_CANDIDATES))
        .transpose()?;
    let weekly = if category == Category::WeeklyDiscoveries {
        let Some(evidence) = WeeklyEvidence::load(store, cancelled)? else {
            return Ok(Vec::new());
        };
        Some(evidence)
    } else {
        None
    };
    let mut available = Vec::with_capacity(tracks.len());
    for track in tracks {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if let Some(hidden) = &hidden
            && track
                .local_recommendation_id()
                .is_some_and(|id| hidden.contains(&id))
        {
            continue;
        }
        let Some(current) = available_library_track(store, &track.entry)? else {
            continue;
        };
        if let Some(candidates) = &repeat_candidates
            && !candidates.iter().any(|(_, _, fresh, plays)| {
                fresh.id == track.entry.track.id
                    && track
                        .repeat_plays
                        .is_some_and(|cached| cached >= 2 && *plays >= cached)
                    && fresh.duration == track.entry.track.duration
            })
        {
            continue;
        }
        if let Some(candidates) = &forgotten_candidates
            && !candidates.iter().any(|(_, _, fresh, date)| {
                fresh.id == track.entry.track.id
                    && track
                        .last_played
                        .as_deref()
                        .and_then(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
                        == Some(*date)
                    && fresh.duration == track.entry.track.duration
            })
        {
            continue;
        }
        if let Some(candidates) = &artist_candidates
            && !candidates.iter().any(|(_, _, fresh, artist)| {
                fresh.id == track.entry.track.id
                    && track.favorite_artist.as_deref() == Some(artist.as_str())
            })
        {
            continue;
        }
        if let Some(evidence) = &weekly
            && (!evidence.accepts(&current) || current.artist != track.entry.track.artist)
        {
            continue;
        }
        if let Some((oldest, newest)) = dates
            && (!recent_date(current.added.as_deref(), oldest, newest)
                || (category == Category::RecentlyAdded
                    && current.added != track.entry.track.added))
        {
            continue;
        }
        available.push(track);
    }
    Ok(available)
}

pub(crate) fn generate(
    store: &Store,
    key: Key,
    day: i64,
    requested_at: u64,
    refresh: bool,
    cancelled: &AtomicBool,
) -> Result<Option<DailyMix>, StoreError> {
    let tracks = match key.category {
        Category::Daily => {
            let (picks, _) = home_snapshot(
                store,
                Vec::new(),
                key.mode,
                Some(Scope::Local),
                Access::Live,
                cancelled,
            )?;
            picks
                .into_iter()
                .map(|pick| DailyTrack {
                    entry: pick.entry,
                    reasons: pick.reasons,
                    repeat_plays: None,
                    last_played: None,
                    favorite_artist: None,
                })
                .collect()
        }
        Category::RecentlyAdded => recently_added(store, day, cancelled)?,
        Category::OnRepeat => on_repeat(store, day, cancelled)?,
        Category::ForgottenFavorites => forgotten_favorites(store, day, cancelled)?,
        Category::FavoriteArtists => favorite_artists(store, cancelled)?,
        Category::WeeklyDiscoveries => weekly_discoveries(store, day, cancelled)?,
    };
    if cancelled.load(Ordering::Acquire) || key.category.today() != day || tracks.is_empty() {
        return Ok(None);
    }
    let mix = DailyMix {
        version: VERSION,
        slot: key.slot().to_owned(),
        day,
        generated_at: requested_at,
        tracks,
    };
    let directory = store.directory().join("daily-mixes");
    fs::create_dir_all(&directory)?;
    let path = directory.join(key.slot());
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join("write.lock"))?;
    lock.lock()?;
    if cancelled.load(Ordering::Acquire) || key.category.today() != day {
        return Ok(None);
    }
    if let Some(previous) = read(&path, key).filter(|previous| previous.day == day) {
        let superseded = previous.generated_at >= requested_at;
        if !refresh || superseded {
            let available = available_mix(store, key, day, previous, cancelled)?;
            if available.is_some() || superseded {
                return Ok(available);
            }
        }
    }
    let bytes = serde_json::to_vec(&mix)?;
    if bytes.len() > SLOT_BYTES {
        return Err(StoreError::InvalidData);
    }
    let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
    temp.write_all(&bytes)?;
    if cancelled.load(Ordering::Acquire) || key.category.today() != day {
        return Ok(None);
    }
    temp.persist(&path).map_err(|error| error.error)?;
    Ok(Some(mix))
}

fn recent_dates(
    day: i64,
    window: i64,
) -> Result<(chrono::NaiveDate, chrono::NaiveDate), StoreError> {
    let date = |day: i64| {
        chrono::DateTime::from_timestamp(day * DAY, 0)
            .map(|date| date.date_naive())
            .ok_or(StoreError::InvalidData)
    };
    Ok((date(day - window + 1)?, date(day)?))
}

fn recent_date(date: Option<&str>, oldest: chrono::NaiveDate, newest: chrono::NaiveDate) -> bool {
    date.and_then(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        .is_some_and(|date| (oldest..=newest).contains(&date))
}

fn recently_added(
    store: &Store,
    day: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<DailyTrack>, StoreError> {
    let (oldest, newest) = recent_dates(day, RECENT_WINDOW_DAYS)?;
    let mut tracks = Vec::new();
    for (playlist, index, track) in store.recently_added_library_files(
        &oldest.to_string(),
        &newest.to_string(),
        RECENT_CANDIDATES,
    )? {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if !recent_date(track.added.as_deref(), oldest, newest) || !Path::new(&track.id).is_file() {
            continue;
        }
        tracks.push(DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: vec![Basis::LocalLibrary],
            repeat_plays: None,
            last_played: None,
            favorite_artist: None,
        });
        if tracks.len() == MIX_LENGTH {
            break;
        }
    }
    Ok(tracks)
}

fn repeat_candidates(
    store: &Store,
    day: i64,
) -> Result<Vec<(i64, usize, crate::playlist::PlaylistTrack, u32)>, StoreError> {
    let date = chrono::DateTime::from_timestamp(day * DAY, 0)
        .map(|date| date.date_naive())
        .ok_or(StoreError::InvalidData)?;
    store.local_repeat_candidates(date, REPEAT_CANDIDATES)
}

fn on_repeat(
    store: &Store,
    day: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<DailyTrack>, StoreError> {
    let mut tracks = Vec::new();
    for (playlist, index, track, plays) in repeat_candidates(store, day)? {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if !Path::new(&track.id).is_file() {
            continue;
        }
        tracks.push(DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: vec![Basis::LocalLibrary],
            repeat_plays: Some(plays),
            last_played: None,
            favorite_artist: None,
        });
        if tracks.len() == MIX_LENGTH {
            break;
        }
    }
    Ok(tracks)
}

fn forgotten_candidates(
    store: &Store,
    day: i64,
) -> Result<
    Vec<(
        i64,
        usize,
        crate::playlist::PlaylistTrack,
        chrono::NaiveDate,
    )>,
    StoreError,
> {
    let date = chrono::DateTime::from_timestamp(day * DAY, 0)
        .map(|date| date.date_naive())
        .ok_or(StoreError::InvalidData)?;
    store.forgotten_local_candidates(date, FORGOTTEN_CANDIDATES)
}

fn forgotten_favorites(
    store: &Store,
    day: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<DailyTrack>, StoreError> {
    let mut tracks = Vec::new();
    for (playlist, index, track, date) in forgotten_candidates(store, day)? {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if !Path::new(&track.id).is_file() {
            continue;
        }
        tracks.push(DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: vec![
                Basis::Taste(super::taste::Reason::LikedRecording),
                Basis::LocalLibrary,
            ],
            repeat_plays: None,
            last_played: Some(date.to_string()),
            favorite_artist: None,
        });
        if tracks.len() == MIX_LENGTH {
            break;
        }
    }
    Ok(tracks)
}

fn favorite_artists(store: &Store, cancelled: &AtomicBool) -> Result<Vec<DailyTrack>, StoreError> {
    let mut tracks = Vec::new();
    for (playlist, index, track, artist) in
        store.local_favorite_artist_files(FAVORITE_ARTIST_CANDIDATES)?
    {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if !Path::new(&track.id).is_file() {
            continue;
        }
        tracks.push(DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: vec![
                Basis::Taste(super::taste::Reason::LikedArtist(artist.clone())),
                Basis::LocalLibrary,
            ],
            repeat_plays: None,
            last_played: None,
            favorite_artist: Some(artist),
        });
        if tracks.len() == MIX_LENGTH {
            break;
        }
    }
    Ok(tracks)
}

struct WeeklyEvidence {
    known_artists: HashSet<String>,
    observed_paths: HashSet<String>,
    blocked: HashSet<String>,
}

impl WeeklyEvidence {
    fn load(store: &Store, cancelled: &AtomicBool) -> Result<Option<Self>, StoreError> {
        let now = chrono::Utc::now().timestamp();
        let cutoff = now.saturating_sub(WEEKLY_OBSERVED_DAYS * DAY);
        let history = store.listening_history_in(SpaceKind::Local, "", "", 0)?;
        let mut spans_window = false;
        let mut known_artists = HashSet::new();
        let mut observed_paths = HashSet::new();
        let mut recent_artists = HashSet::new();
        for row in history {
            if cancelled.load(Ordering::Acquire) {
                return Ok(None);
            }
            let Some(Media::File(path)) = &row.track.media else {
                continue;
            };
            if row.source != crate::playback::SoundSource::LocalFile || row.started > now {
                continue;
            }
            spans_window |= row.started <= cutoff;
            if let Some(path) = path.to_str() {
                observed_paths.insert(path.to_owned());
            }
            let artist = normalized(row.track.artist.trim());
            if !artist.is_empty() {
                if row.started >= cutoff {
                    recent_artists.insert(artist.clone());
                }
                known_artists.insert(artist);
            }
        }
        if !spans_window || recent_artists.len() < WEEKLY_MIN_ARTISTS {
            return Ok(None);
        }
        let mut blocked = store.local_like_ids(FavoriteScope::Local)?;
        blocked.extend(store.recommendation_reactions()?.into_iter().filter_map(
            |(id, reaction, _)| {
                (id.provider.is_none() && id.profile.is_none() && reaction == Reaction::Hide)
                    .then_some(id.id)
            },
        ));
        Ok(Some(Self {
            known_artists,
            observed_paths,
            blocked,
        }))
    }

    fn accepts(&self, track: &crate::playlist::PlaylistTrack) -> bool {
        let artist = normalized(track.artist.trim());
        !artist.is_empty()
            && !self.known_artists.contains(&artist)
            && !self.observed_paths.contains(&track.id)
            && !self.blocked.contains(&track.id)
    }
}

fn weekly_discoveries(
    store: &Store,
    week: i64,
    cancelled: &AtomicBool,
) -> Result<Vec<DailyTrack>, StoreError> {
    let Some(evidence) = WeeklyEvidence::load(store, cancelled)? else {
        return Ok(Vec::new());
    };
    let (oldest, newest) = recent_dates(week, WEEKLY_CANDIDATE_DAYS)?;
    let mut artists = HashSet::new();
    let mut tracks = Vec::new();
    for (playlist, index, track) in store.recently_added_library_files(
        &oldest.to_string(),
        &newest.to_string(),
        WEEKLY_CANDIDATES,
    )? {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        if !recent_date(track.added.as_deref(), oldest, newest)
            || !evidence.accepts(&track)
            || !Path::new(&track.id).is_file()
            || !artists.insert(normalized(track.artist.trim()))
        {
            continue;
        }
        tracks.push(DailyTrack {
            entry: QueueEntry {
                playlist: PlaylistKey::Local(playlist),
                playlist_revision: None,
                index,
                track,
                recommendations: Vec::new(),
            },
            reasons: vec![Basis::LocalLibrary],
            repeat_plays: None,
            last_played: None,
            favorite_artist: None,
        });
        if tracks.len() == MIX_LENGTH {
            break;
        }
    }
    Ok(tracks)
}

fn read(path: &Path, key: Key) -> Option<DailyMix> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(SLOT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > SLOT_BYTES {
        return None;
    }
    let mix: DailyMix = serde_json::from_slice(&bytes).ok()?;
    (mix.version == VERSION
        && mix.slot == key.slot()
        && mix.tracks.len() <= MIX_LENGTH
        && mix
            .tracks
            .iter()
            .all(|track| track.entry.library_file().is_some()))
    .then_some(mix)
}

#[cfg(test)]
mod tests;
