use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{
    music::library::Scope,
    playback::QueueEntry,
    storage::{Store, StoreError},
};

use super::{Mode, home_snapshot, hybrid::Basis, ranking::MIX_LENGTH, wave::Access};

const VERSION: u8 = 1;
const SLOT_BYTES: usize = 512 * 1024;
const DAY: i64 = 86_400;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    All,
    Local,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) space: Space,
    pub(crate) mode: Mode,
}

impl Key {
    fn slot(self) -> &'static str {
        match (self.space, self.mode) {
            (Space::All, Mode::Familiar) => "all-familiar",
            (Space::All, Mode::Discoveries) => "all-discoveries",
            (Space::Local, Mode::Familiar) => "local-familiar",
            (Space::Local, Mode::Discoveries) => "local-discoveries",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DailyTrack {
    pub(crate) entry: QueueEntry,
    pub(crate) reasons: Vec<Basis>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DailyMix {
    version: u8,
    slot: String,
    pub(crate) day: i64,
    pub(crate) generated_at: u64,
    pub(crate) tracks: Vec<DailyTrack>,
}

pub(crate) fn today() -> i64 {
    chrono::Utc::now().timestamp().div_euclid(DAY)
}

pub(crate) fn load(store: &Store, key: Key, day: i64, cancelled: &AtomicBool) -> Result<Option<DailyMix>, StoreError> {
    let path = store.directory().join("daily-mixes").join(key.slot());
    let Some(mut mix) = read(&path, key).filter(|mix| mix.day <= day) else {
        return Ok(None);
    };
    mix.tracks = available_tracks(store, mix.tracks, cancelled)?;
    Ok((!mix.tracks.is_empty()).then_some(mix))
}

pub(crate) fn available_tracks(
    store: &Store,
    tracks: Vec<DailyTrack>,
    cancelled: &AtomicBool,
) -> Result<Vec<DailyTrack>, StoreError> {
    let mut available = Vec::with_capacity(tracks.len());
    for track in tracks {
        if cancelled.load(Ordering::Acquire) {
            return Ok(Vec::new());
        }
        let Some(path) = track.entry.library_file() else { continue };
        if Path::new(path).is_file() && store.local_library_track(path)?.is_some() {
            available.push(track);
        }
    }
    Ok(available)
}

pub(crate) fn generate(
    store: &Store,
    key: Key,
    day: i64,
    requested_at: u64,
    cancelled: &AtomicBool,
) -> Result<Option<DailyMix>, StoreError> {
    let (picks, _) = home_snapshot(
        store,
        Vec::new(),
        key.mode,
        Some(Scope::Local),
        Access::Live,
        cancelled,
    )?;
    if cancelled.load(Ordering::Acquire) || today() != day || picks.is_empty() {
        return Ok(None);
    }
    let mix = DailyMix {
        version: VERSION,
        slot: key.slot().to_owned(),
        day,
        generated_at: requested_at,
        tracks: picks.into_iter().map(|pick| DailyTrack { entry: pick.entry, reasons: pick.reasons }).collect(),
    };
    let directory = store.directory().join("daily-mixes");
    fs::create_dir_all(&directory)?;
    let path = directory.join(key.slot());
    let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(directory.join("write.lock"))?;
    lock.lock()?;
    if cancelled.load(Ordering::Acquire) || today() != day {
        return Ok(None);
    }
    if read(&path, key).is_some_and(|previous| (previous.day, previous.generated_at) >= (day, requested_at)) {
        return load(store, key, day, cancelled);
    }
    let bytes = serde_json::to_vec(&mix)?;
    if bytes.len() > SLOT_BYTES {
        return Err(StoreError::InvalidData);
    }
    let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
    temp.write_all(&bytes)?;
    if cancelled.load(Ordering::Acquire) || today() != day {
        return Ok(None);
    }
    temp.persist(&path).map_err(|error| error.error)?;
    Ok(Some(mix))
}

fn read(path: &Path, key: Key) -> Option<DailyMix> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(SLOT_BYTES as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > SLOT_BYTES {
        return None;
    }
    let mix: DailyMix = serde_json::from_slice(&bytes).ok()?;
    (mix.version == VERSION && mix.slot == key.slot() && mix.tracks.len() <= MIX_LENGTH
        && mix.tracks.iter().all(|track| track.entry.library_file().is_some()))
        .then_some(mix)
}
