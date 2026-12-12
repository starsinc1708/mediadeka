mod choices;
mod matching;
mod preview;
#[cfg(test)]
mod tests;
mod write;

use crate::{
    music::likes::remote_account_access,
    providers::{
        ProviderId, Session,
        transfer::{
            TransferPlaylist, TransferProvider, TransferTrack, cooldown_seconds, native_cooldown,
            restore_native_cooldown, restore_spotify_cooldown,
            spotify_cooldown_seconds as web_cooldown_seconds,
        },
    },
    storage::{Account, Store, transfer::Journal},
};
use serde::{Deserialize, Serialize};

pub(crate) use choices::{Choice, save_choice};
use std::{
    fs::{File, OpenOptions},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
type Progress<'a> = &'a dyn Fn(usize, usize);
const SP: ProviderId = ProviderId::Spotify;
const YA: ProviderId = ProviderId::YandexMusic;
const NATIVE_RESUME: &str = "spotify-native-resume";
const WEB_RESUME: &str = "spotify-web-resume";
static TRANSFER_NATIVE_SPOTIFY_PROFILE: Mutex<Option<String>> = Mutex::new(None);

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
    #[serde(default)]
    pub album: Option<String>,
    pub duration_ms: u64,
    pub cover: Option<String>,
    pub explicit: Option<bool>,
    #[serde(default)]
    isrc: Option<String>,
    #[serde(default)]
    mbid: Option<String>,
}

impl From<&TransferTrack> for Track {
    fn from(t: &TransferTrack) -> Self {
        Self {
            id: t.id.clone().unwrap_or_default(),
            title: t.title.clone(),
            artist: t.artists.join(", "),
            album: t.album.clone(),
            duration_ms: t.duration_ms.unwrap_or_default(),
            cover: t.artwork.clone(),
            explicit: t.explicit,
            isrc: t.isrc.clone(),
            mbid: t.mbid.clone(),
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
    pub skipped: bool,
    context: String,
}

impl Row {
    fn choice(&self) -> Option<&Track> {
        if self.skipped {
            return None;
        }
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
    pub playlist_names: Vec<String>,
    profiles: [String; 2],
    groups: Vec<Group>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Report {
    pub added: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HistoryEntry {
    pub request: Request,
    pub report: Report,
    pub timestamp: i64,
    pub automatic: bool,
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

fn accounts(store: &Store, expected: Expected<'_>) -> Result<Option<[Account; 2]>> {
    match (
        store.account(SP, &expected.0).map_err(message)?,
        store.account(YA, &expected.1).map_err(message)?,
    ) {
        (Some(sp), Some(ya)) => Ok(Some([sp, ya])),
        _ => Ok(None),
    }
}

static ACTIVE_GRANTS: AtomicUsize = AtomicUsize::new(0);

struct GrantGuard;

impl GrantGuard {
    fn begin(cancel: &AtomicBool) -> Result<Self> {
        ACTIVE_GRANTS.fetch_add(1, Ordering::SeqCst);
        let guard = Self;
        if cancel.load(Ordering::SeqCst) {
            return Err(crate::tr!("storage.import-canceled").to_owned());
        }
        Ok(guard)
    }
}

impl Drop for GrantGuard {
    fn drop(&mut self) {
        ACTIVE_GRANTS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) fn saving_grant() -> bool {
    ACTIVE_GRANTS.load(Ordering::SeqCst) > 0
}

fn save_renewal(store: &Store, session: &Session, previous: &Account) -> Result<Account> {
    let mut delay = std::time::Duration::from_millis(25);
    loop {
        let session = session.clone();
        let previous = previous.clone();
        let saved = crate::music::likes::database(store, move |store| {
            store.update_account_with_receipt(&session, &previous, || Some(()))
        });
        match saved {
            Err(error) if error.contended() => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(std::time::Duration::from_secs(1));
            }
            result => {
                return result
                    .map_err(message)?
                    .ok_or_else(|| crate::tr!("playlist-backend.account-changed").to_owned());
            }
        }
    }
}

struct Engine<'a> {
    store: Store,
    accounts: [Account; 2],
    api: [TransferProvider; 2],
    journal: Journal,
    cancel: &'a AtomicBool,
    _cooldown_origin: ActiveSpotifyCooldown,
    _lock: File,
    renew_at: Option<u64>,
}

impl<'a> Engine<'a> {
    fn new(store: Store, cancel: &'a AtomicBool, expected: Expected<'_>) -> Result<Self> {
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
            accounts(&store, expected)?.ok_or_else(|| crate::tr!("transfer.connect").to_owned())?;
        let (accounts, api, renew_at) = Self::prepare(&store, &sp, &ya, cancel)?;
        let journal = Journal::open(&store, accounts.clone()).map_err(message)?;
        restore_cooldown(&journal, &accounts[0].profile.id)?;
        let cooldown_origin = ActiveSpotifyCooldown::new(&api[0]);
        Ok(Self {
            store,
            accounts,
            api,
            journal,
            cancel,
            _cooldown_origin: cooldown_origin,
            _lock: lock,
            renew_at,
        })
    }

    fn prepare(
        store: &Store,
        sp: &Account,
        ya: &Account,
        cancel: &AtomicBool,
    ) -> Result<([Account; 2], [TransferProvider; 2], Option<u64>)> {
        let _grant = GrantGuard::begin(cancel)?;
        let (sp, access) =
            crate::music::spotify_access::playlist_access(store, sp, cancel).map_err(message)?;
        let (mut ya, yandex) = remote_account_access(store, ya, cancel).map_err(message)?;
        let mut session = Session {
            provider: YA,
            profile: ya.profile.clone(),
            capabilities: ya.capabilities,
            credentials: yandex,
        };
        if session
            .credentials
            .renewal_deadline()
            .zip(crate::providers::epoch_seconds())
            .is_some_and(|(expiry, now)| expiry <= now.saturating_add(60))
        {
            let _guard = store
                .lock_connection(YA, cancel)
                .map_err(message)?
                .ok_or_else(|| crate::tr!("transfer.busy").to_owned())?;
            if !store.account_binding_is_current(&ya).map_err(message)? {
                return Err(crate::tr!("playlist-backend.account-changed").into());
            }
            let original = session.credentials.clone();
            let renewal = crate::providers::renew(&mut session, cancel);
            if session.credentials != original {
                ya = save_renewal(store, &session, &ya)?;
            }
            renewal.map_err(message)?;
        }
        let yandex = session.credentials;
        let renew_at = access
            .renewal_deadline()
            .filter(|_| !crate::providers::SpotifyPlaylistAdapter::native(&access))
            .into_iter()
            .chain(yandex.renewal_deadline())
            .min()
            .map(|expiration| expiration.saturating_sub(25));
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
        Ok((accounts, api, renew_at))
    }

    fn refresh_access(&mut self) -> Result<()> {
        if self
            .renew_at
            .zip(crate::providers::epoch_seconds())
            .is_some_and(|(expiry, now)| now >= expiry)
        {
            self.guard()?;
            let [sp, ya] = &self.accounts;
            let (pair, api, renew_at) = Self::prepare(&self.store, sp, ya, self.cancel)?;
            self.journal = Journal::open(&self.store, pair.clone()).map_err(message)?;
            ActiveSpotifyCooldown::select(&api[0]);
            self.accounts = pair;
            self.api = api;
            self.renew_at = renew_at;
        }
        Ok(())
    }

    fn profiles(&self) -> [String; 2] {
        self.accounts.each_ref().map(|a| a.profile.id.clone())
    }

    fn guard(&self) -> Result<()> {
        crate::providers::yield_to_playback(self.cancel).map_err(message)?;
        check(self.cancel)?;
        self.journal.check().map_err(message)
    }
}

struct ActiveSpotifyCooldown;

impl ActiveSpotifyCooldown {
    fn new(api: &TransferProvider) -> Self {
        Self::select(api);
        Self
    }

    fn select(api: &TransferProvider) {
        *TRANSFER_NATIVE_SPOTIFY_PROFILE
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            api.native_spotify_cooldown_profile().map(str::to_owned);
    }
}

impl Drop for ActiveSpotifyCooldown {
    fn drop(&mut self) {
        *TRANSFER_NATIVE_SPOTIFY_PROFILE
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }
}

pub(crate) fn spotify_cooldown_seconds() -> Option<u64> {
    match active_native_cooldown() {
        Some(limit) => limit.map(|(remaining, _)| cooldown_seconds(remaining)),
        None => web_cooldown_seconds(),
    }
}

fn active_native_cooldown() -> Option<Option<(Duration, bool)>> {
    TRANSFER_NATIVE_SPOTIFY_PROFILE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_deref()
        .map(native_cooldown)
}

fn restore_cooldown(journal: &Journal, spotify_profile: &str) -> Result<()> {
    if let Some(deadline) = journal.get::<i64>(WEB_RESUME, "").map_err(message)? {
        let remaining = deadline.saturating_sub(chrono::Utc::now().timestamp());
        if remaining > 0 && web_cooldown_seconds().unwrap_or_default() < remaining as u64 {
            restore_spotify_cooldown(Duration::from_secs(remaining as u64));
        }
    }
    if let Some(deadline) = journal.get::<i64>(NATIVE_RESUME, "").map_err(message)? {
        let now = chrono::Utc::now().timestamp_millis();
        let remaining = deadline.saturating_sub(now);
        if remaining > 0 {
            let quota = journal
                .get::<i64>(NATIVE_RESUME, "quota")
                .map_err(message)?
                .is_some_and(|deadline| deadline > now);
            restore_native_cooldown(
                spotify_profile,
                Duration::from_millis(remaining as u64),
                quota,
            );
        }
    }
    Ok(())
}

fn finish_request<T>(journal: &Journal, result: Result<T>) -> Result<T> {
    if let Some(native) = active_native_cooldown() {
        if let Some((remaining, quota)) = native {
            let deadline = chrono::Utc::now()
                .timestamp_millis()
                .saturating_add(i64::try_from(remaining.as_millis()).unwrap_or(i64::MAX))
                .saturating_add(1);
            let mut values = vec![("", deadline.to_string())];
            if quota {
                values.push(("quota", deadline.to_string()));
            }
            journal.save(NATIVE_RESUME, values).map_err(message)?;
        }
    } else if let Some(seconds) = web_cooldown_seconds() {
        let deadline = chrono::Utc::now()
            .timestamp()
            .saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX))
            .saturating_add(1);
        let previous = journal
            .get::<i64>(WEB_RESUME, "")
            .map_err(message)?
            .unwrap_or_default();
        if deadline > previous.saturating_add(2) {
            journal.put(WEB_RESUME, "", &deadline).map_err(message)?;
        }
    }
    result
}

pub(crate) fn playlists(
    direction: Direction,
    cancel: &AtomicBool,
    expected: Expected<'_>,
) -> Result<Vec<Playlist>> {
    let engine = Engine::new(Store::open_default().map_err(message)?, cancel, expected)?;
    let source = usize::from(direction == Direction::YandexToSpotify);
    let lists = finish_request(
        &engine.journal,
        engine.api[source].playlists(cancel).map_err(message),
    )?;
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
    expected: Expected<'_>,
    cancel: &AtomicBool,
    progress: Progress<'_>,
) -> Result<Plan> {
    let mut engine = Engine::new(Store::open_default().map_err(message)?, cancel, expected)?;
    if engine
        .journal
        .get::<Option<Request>>("pending", "")
        .map_err(message)?
        .flatten()
        .is_none()
    {
        engine
            .journal
            .put("pending", "", &request)
            .map_err(message)?;
    }
    let result = crate::providers::transfer_priority(|| engine.preview(request, progress));
    finish_request(&engine.journal, result)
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
    let [spotify, yandex] = plan.profiles.clone();
    let pair = (spotify, yandex);
    let mut engine = Engine::new(Store::open_default().map_err(message)?, cancel, &pair)?;
    let result = crate::providers::transfer_priority(|| engine.apply(plan, progress, false));
    finish_request(&engine.journal, result)
}

pub(crate) type Expected<'a> = &'a (String, String);

fn settings(expected: Expected<'_>) -> Result<Option<Journal>> {
    let store = Store::open_default().map_err(message)?;
    accounts(&store, expected)?
        .map(|pair| Journal::open(&store, pair).map_err(message))
        .transpose()
}

pub(crate) fn history(expected: Expected<'_>) -> Result<Vec<HistoryEntry>> {
    let Some(journal) = settings(expected)? else {
        return Ok(Vec::new());
    };
    journal.records("history").map_err(message)
}

pub(crate) fn pending(expected: Expected<'_>) -> Result<Option<Request>> {
    let Some(journal) = settings(expected)? else {
        return Ok(None);
    };
    restore_cooldown(&journal, &expected.0)?;
    Ok(journal
        .get::<Option<Request>>("pending", "")
        .map_err(message)?
        .flatten())
}

pub(crate) fn sync_setting(expected: Expected<'_>) -> Result<Option<Direction>> {
    let Some(journal) = settings(expected)? else {
        return Ok(None);
    };
    Ok(journal
        .get::<Option<Direction>>("sync", "")
        .map_err(message)?
        .flatten())
}

pub(crate) fn set_sync(direction: Option<Direction>, expected: Expected<'_>) -> Result<()> {
    settings(expected)?
        .ok_or_else(|| crate::tr!("transfer.connect").to_owned())?
        .put("sync", "", &direction)
        .map_err(message)
}

pub(crate) fn sync(
    cancel: &AtomicBool,
    expected: Expected<'_>,
    progress: Progress<'_>,
) -> Result<Option<Report>> {
    crate::providers::transfer_priority(|| sync_background(cancel, expected, progress))
}

fn sync_background(
    cancel: &AtomicBool,
    expected: Expected<'_>,
    progress: Progress<'_>,
) -> Result<Option<Report>> {
    crate::providers::yield_to_playback(cancel).map_err(message)?;
    if sync_setting(expected)?.is_none() {
        return Ok(None);
    }
    let mut engine = Engine::new(Store::open_default().map_err(message)?, cancel, expected)?;
    let Some(direction) = engine
        .journal
        .get::<Option<Direction>>("sync", "")
        .map_err(message)?
        .flatten()
    else {
        return Ok(None);
    };
    let request = Request {
        direction,
        likes: true,
        playlists: vec![],
    };
    let result = engine.preview_for_sync(request.clone(), progress);
    let plan = match finish_request(&engine.journal, result) {
        Ok(plan) => plan,
        Err(error) => {
            let report = Report {
                errors: vec![error.clone()],
                ..Report::default()
            };
            engine.record_history(&request, &report, true, false)?;
            return Err(error);
        }
    };
    let result = engine.apply(&plan, progress, true).map(Some);
    finish_request(&engine.journal, result)
}

#[cfg(any(test, feature = "capture"))]
pub(crate) fn fixture() -> Plan {
    let track = |index: usize| Track {
        id: index.to_string(),
        title: format!("Northern Lights {index}"),
        artist: "Test Ensemble".into(),
        album: Some("Northern Lights".into()),
        duration_ms: 194000,
        cover: None,
        explicit: Some(false),
        isrc: None,
        mbid: None,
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
        skipped: false,
        context: format!("fixture:{i}"),
    })
    .collect();
    Plan {
        rows,
        request: Request {
            direction: Direction::SpotifyToYandex,
            likes: true,
            playlists: vec![],
        },
        accounts: "Spotify · Demo A ↔ Яндекс Музыка · Demo B".into(),
        playlist_names: Vec::new(),
        profiles: Default::default(),
        groups: vec![],
    }
}
