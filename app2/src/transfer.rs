mod matching;
mod preview;
#[cfg(test)]
mod tests;
mod write;

use crate::{
    music::spotify_access,
    providers::{
        ProviderId, Session,
        transfer::{TransferPlaylist, TransferProvider, TransferTrack},
    },
    storage::{Account, Store, transfer::Journal},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    sync::atomic::{AtomicBool, Ordering},
};

type Result<T> = std::result::Result<T, String>;
type Progress<'a> = &'a dyn Fn(usize, usize);
const SP: ProviderId = ProviderId::Spotify;
const YA: ProviderId = ProviderId::YandexMusic;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) enum Direction {
    SpotifyToYandex,
    YandexToSpotify,
    Both,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Request {
    pub direction: Direction,
    pub likes: bool,
    pub playlists: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Playlist {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub cover: Option<String>,
    pub explicit: Option<bool>,
}

impl From<&TransferTrack> for Track {
    fn from(t: &TransferTrack) -> Self {
        Self {
            id: t.id.clone().unwrap_or_default(),
            title: t.title.clone(),
            artist: t.artists.join(", "),
            duration_ms: t.duration_ms.unwrap_or_default(),
            cover: t.artwork.clone(),
            explicit: t.explicit,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status {
    Exact,
    Ambiguous,
    Missing,
    Present,
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub collection: String,
    pub source: Track,
    pub candidates: Vec<Track>,
    pub status: Status,
    pub selected: Option<usize>,
}

impl Row {
    fn choice(&self) -> Option<&Track> {
        self.candidates.get(self.selected?)
    }
}

#[derive(Clone, Debug)]
struct Group {
    from: usize,
    playlist: Option<TransferPlaylist>,
    rows: std::ops::Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub request: Request,
    pub rows: Vec<Row>,
    pub accounts: String,
    profiles: [String; 2],
    groups: Vec<Group>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Report {
    pub added: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(crate::tr!("storage.import-canceled").to_owned())
    } else {
        Ok(())
    }
}

fn accounts(store: &Store) -> Result<Option<[Account; 2]>> {
    match (
        store.preferred_account(SP).map_err(message)?,
        store.preferred_account(YA).map_err(message)?,
    ) {
        (Some(sp), Some(ya)) => Ok(Some([sp, ya])),
        _ => Ok(None),
    }
}

struct Engine<'a> {
    store: Store,
    accounts: [Account; 2],
    api: [TransferProvider; 2],
    journal: Journal,
    cancel: &'a AtomicBool,
    _lock: File,
}

impl<'a> Engine<'a> {
    fn new(store: Store, cancel: &'a AtomicBool) -> Result<Self> {
        check(cancel)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(store.directory().join("transfer.lock"))
            .map_err(message)?;
        lock.try_lock()
            .map_err(|_| crate::tr!("transfer.busy").to_owned())?;
        let [sp, ya] =
            accounts(&store)?.ok_or_else(|| crate::tr!("transfer.connect").to_owned())?;
        let (sp, access) =
            spotify_access::prepare_for_account(&store, &sp, cancel, None).map_err(message)?;
        let yandex = store
            .credentials(&ya)
            .map_err(message)?
            .ok_or_else(|| crate::tr!("transfer.connect").to_owned())?;
        let client = |account: &Account, credentials| {
            TransferProvider::new(&Session {
                provider: account.provider,
                profile: account.profile.clone(),
                capabilities: account.capabilities,
                credentials,
            })
            .map_err(message)
        };
        let api = [client(&sp, access)?, client(&ya, yandex)?];
        let accounts = [sp, ya];
        let journal = Journal::open(&store, accounts.clone()).map_err(message)?;
        Ok(Self {
            store,
            accounts,
            api,
            journal,
            cancel,
            _lock: lock,
        })
    }

    fn profiles(&self) -> [String; 2] {
        self.accounts.each_ref().map(|a| a.profile.id.clone())
    }

    fn guard(&self) -> Result<()> {
        check(self.cancel)?;
        self.journal.check().map_err(message)
    }
}

pub(crate) fn playlists(direction: Direction, cancel: &AtomicBool) -> Result<Vec<Playlist>> {
    let engine = Engine::new(Store::open_default().map_err(message)?, cancel)?;
    let source = usize::from(direction == Direction::YandexToSpotify);
    let lists = engine.api[source].playlists(cancel).map_err(message)?;
    engine.guard()?;
    Ok(lists
        .into_iter()
        .map(|p| Playlist {
            id: p.id,
            title: p.title,
        })
        .collect())
}

pub(crate) fn preview(
    request: Request,
    cancel: &AtomicBool,
    progress: Progress<'_>,
) -> Result<Plan> {
    Engine::new(Store::open_default().map_err(message)?, cancel)?.preview(request, progress)
}

pub(crate) fn apply(plan: &Plan, cancel: &AtomicBool, progress: Progress<'_>) -> Result<Report> {
    #[cfg(any(test, feature = "capture"))]
    if plan.profiles == [String::new(), String::new()] {
        return Ok(Report {
            added: 1,
            skipped: 2,
            errors: vec![crate::tr!("transfer.incomplete").into()],
        });
    }
    Engine::new(Store::open_default().map_err(message)?, cancel)?.apply(plan, progress, false)
}

fn settings() -> Result<Option<Journal>> {
    let store = Store::open_default().map_err(message)?;
    accounts(&store)?
        .map(|pair| Journal::open(&store, pair).map_err(message))
        .transpose()
}

pub(crate) fn pending() -> Result<Option<Request>> {
    let Some(journal) = settings()? else {
        return Ok(None);
    };
    Ok(journal
        .get::<Option<Request>>("pending", "")
        .map_err(message)?
        .flatten())
}

pub(crate) fn sync_setting() -> Result<Option<Direction>> {
    let Some(journal) = settings()? else {
        return Ok(None);
    };
    Ok(journal
        .get::<Option<Direction>>("sync", "")
        .map_err(message)?
        .flatten())
}

pub(crate) fn set_sync(direction: Option<Direction>) -> Result<()> {
    settings()?
        .ok_or_else(|| crate::tr!("transfer.connect").to_owned())?
        .put("sync", "", &direction)
        .map_err(message)
}

pub(crate) fn sync(cancel: &AtomicBool) -> Result<Option<Report>> {
    if sync_setting()?.is_none() {
        return Ok(None);
    }
    let mut engine = Engine::new(Store::open_default().map_err(message)?, cancel)?;
    let Some(direction) = engine
        .journal
        .get::<Option<Direction>>("sync", "")
        .map_err(message)?
        .flatten()
    else {
        return Ok(None);
    };
    let plan = engine.preview(
        Request {
            direction,
            likes: true,
            playlists: vec![],
        },
        &|_, _| {},
    )?;
    engine.apply(&plan, &|_, _| {}, true).map(Some)
}

#[cfg(any(test, feature = "capture"))]
pub(crate) fn fixture() -> Plan {
    let track = |index: usize| Track {
        id: index.to_string(),
        title: format!("Northern Lights {index}"),
        artist: "Test Ensemble".into(),
        duration_ms: 194000,
        cover: None,
        explicit: Some(false),
    };
    let rows = [
        Status::Exact,
        Status::Ambiguous,
        Status::Missing,
        Status::Present,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, status)| Row {
        collection: "Demo".into(),
        source: track(i),
        candidates: match status {
            Status::Missing => vec![],
            Status::Ambiguous => vec![track(4), track(5)],
            _ => vec![track(i)],
        },
        status,
        selected: matches!(status, Status::Exact | Status::Present).then_some(0),
    })
    .collect();
    Plan {
        rows,
        request: Request {
            direction: Direction::SpotifyToYandex,
            likes: true,
            playlists: vec![],
        },
        accounts: "Spotify ↔ Яндекс Музыка".into(),
        profiles: Default::default(),
        groups: vec![],
    }
}
