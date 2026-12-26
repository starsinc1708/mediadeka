pub(crate) mod catalog;
pub(crate) mod collections;
pub(crate) mod downloads;
pub(crate) mod genius;
mod jellyfin;
pub(crate) use jellyfin::video as jellyfin_video;
pub(crate) mod lidarr;
pub(crate) mod likes;
#[cfg(test)]
pub(crate) mod live_tests;
pub(crate) mod lrclib;
pub(crate) mod lyrics;
mod opensubsonic;
pub(crate) mod playlist_edit;
mod playlists;
pub(crate) mod services;
pub(crate) use services::sign_in_available;
pub use services::{set_service_override, sign_in_configured};
mod soundcloud;
#[cfg(target_os = "linux")]
pub(crate) use soundcloud::run_browser_helper as run_linux_soundcloud_browser_helper;
pub(crate) use soundcloud::track_radio as soundcloud_track_radio;
#[cfg(all(test, windows, feature = "capture"))]
pub(crate) use soundcloud::use_loopback_for_test as use_soundcloud_loopback_for_test;
#[cfg(target_os = "macos")]
pub(crate) use soundcloud::{
    BrowserAction, BrowserJob, BrowserResponse, BrowserStoreId, browser_jobs, browser_login_url,
    valid_browser_token,
};
pub(crate) use spotify::artist_radio as spotify_artist_radio;
pub(crate) use spotify::track_radio as spotify_track_radio;
#[cfg(all(test, windows, feature = "capture"))]
pub(crate) use spotify::use_loopback_for_test as use_spotify_loopback_for_test;
mod spotify;
pub(crate) use spotify::PlaylistAdapter as SpotifyPlaylistAdapter;
pub(crate) use spotify::connect as spotify_connect;
mod streams;
pub(crate) mod torrserver;
pub(crate) mod transfer;
pub(crate) use transport::{playback_priority, transfer_priority, yield_to_playback};
mod transport;
pub(crate) use transport::{
    catalog_get, check_cancelled, header_retry_after as diagnostic_retry_after, http_cooldown_for,
};

#[cfg(target_os = "macos")]
pub(crate) use transport::LOGIN_TIMEOUT;
pub(crate) mod yandex;

pub(crate) use soundcloud::system_playlist_id as soundcloud_station_id;
mod youtube;

use std::{fmt, path::Path, sync::atomic::AtomicBool};

use serde::{Deserialize, Serialize};

pub(crate) use opensubsonic::OpenSubsonicStream;
pub(crate) use playlists::{read_playlist, read_playlist_with_progress};
pub(crate) use soundcloud::SoundCloudUpdate;
#[cfg(all(test, windows))]
pub(crate) use soundcloud::load_soundcloud_home_for_test;
pub(crate) use spotify::refresh_library_access as refresh_spotify_library_access;
pub(crate) use streams::{StreamOffer, direct_stream};
pub(crate) use transport::{artwork_provider, is_public_artwork_url, soundcloud_card_artwork};
pub(crate) use youtube::artwork::row_artwork as youtube_row_artwork;
pub use youtube::{YouTubeChoices, youtube_profiles};

pub use crate::model::{
    Home, HomeItem, HomeSection, HomeSectionPage, HomeSectionStyle, HomeTab, ProviderId,
    SoundCloudShelf,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    pub home: bool,
    pub profile_selection: bool,
    pub device_code: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SpotifySessionCredentials {
    pub username: String,
    pub auth_data: Vec<u8>,
    #[serde(skip)]
    pub(crate) binding: Option<std::sync::Arc<SpotifyCatalogBinding>>,
}

impl PartialEq for SpotifySessionCredentials {
    fn eq(&self, other: &Self) -> bool {
        self.username == other.username && self.auth_data == other.auth_data
    }
}

impl Eq for SpotifySessionCredentials {}

pub(crate) use spotify::catalog_session::{
    Binding as SpotifyCatalogBinding, refresh_bindings as refresh_spotify_catalog_bindings,
    shutdown as shutdown_spotify_catalog,
};

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum OpenSubsonicAuth {
    Password { password: String },
    ApiKey { key: String },
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub struct SpotifyPlaylistGrants {
    read_private: bool,
    modify_private: bool,
    modify_public: bool,
    upload_image: bool,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "kebab-case")]
pub enum Credentials {
    Spotify {
        client_id: String,
        access_token: String,
        refresh_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        access_expires_at: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<SpotifyPlaylistGrants>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        librespot: Option<SpotifySessionCredentials>,
    },
    YouTubeMusic {
        cookies: String,
        index: usize,
        page_id: Option<String>,
    },
    YandexMusic {
        access_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh_token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        access_expires_at: Option<u64>,
    },
    #[serde(rename = "soundcloud")]
    SoundCloud { token: String, client_id: String },
    Jellyfin {
        server: String,
        device: String,
        access_token: String,
    },
    #[serde(rename = "opensubsonic")]
    OpenSubsonic {
        server: String,
        username: String,
        auth: OpenSubsonicAuth,
    },
}

impl Credentials {
    pub(crate) fn renewal_deadline(&self) -> Option<u64> {
        match self {
            Self::YandexMusic { .. } if !sign_in_available(ProviderId::YandexMusic) => None,
            Self::Spotify {
                refresh_token,
                access_expires_at,
                librespot: Some(_),
                ..
            }
            | Self::YandexMusic {
                refresh_token: Some(refresh_token),
                access_expires_at,
                ..
            } if transport::valid_token(refresh_token, 4096) => *access_expires_at,
            _ => None,
        }
    }
    pub fn provider(&self) -> ProviderId {
        match self {
            Self::Spotify { .. } => ProviderId::Spotify,
            Self::YouTubeMusic { .. } => ProviderId::YouTubeMusic,
            Self::YandexMusic { .. } => ProviderId::YandexMusic,
            Self::SoundCloud { .. } => ProviderId::SoundCloud,
            Self::Jellyfin { .. } => ProviderId::Jellyfin,
            Self::OpenSubsonic { .. } => ProviderId::OpenSubsonic,
        }
    }
}

#[derive(Clone)]
pub struct Session {
    pub provider: ProviderId,
    pub profile: Profile,
    pub credentials: Credentials,
    pub capabilities: Capabilities,
}

impl Session {
    fn new(profile: Profile, credentials: Credentials) -> Self {
        let provider = credentials.provider();
        let capabilities = provider.capabilities();
        Self {
            provider,
            profile,
            credentials,
            capabilities: Capabilities {
                home: capabilities.home,
                profile_selection: capabilities.profile_selection,
                device_code: capabilities.device_code,
            },
        }
    }
}

pub(crate) fn personal_mix(home: &Home, provider: ProviderId, index: usize) -> bool {
    use ProviderId as P;
    if !provider.capabilities().recommendations {
        return false;
    }
    home.items.get(index).is_some_and(|item| match provider {
        P::Spotify | P::YouTubeMusic => home.sections.iter().any(|section| {
            (section.personal
                || (provider == P::YouTubeMusic && youtube::is_mix_shelf(&section.title)))
                && (section.start..section.start.saturating_add(section.len)).contains(&index)
        }),
        P::SoundCloud => soundcloud::personal_playlist_id(&item.id),
        P::YandexMusic => {
            matches!(
                item.title.to_lowercase().as_str(),
                "плейлист дня" | "дежавю" | "премьера" | "тайник"
            ) && crate::model::playlist_id(provider, item).is_some()
        }
        P::Jellyfin | P::OpenSubsonic => false,
    })
}

#[cfg(test)]
mod personal_mix_tests {
    use super::*;

    #[test]
    fn yandex_mix_names_do_not_hide_non_playlist_home_items() {
        let home = Home {
            title: "Яндекс Музыка".into(),
            items: [
                ("playlist:11:1003", "Плейлист дня"),
                ("album:42", "Премьера"),
                ("artist:7", "Дежавю"),
                ("wave:mood:calm", "Тайник"),
                ("playlist:invalid", "Премьера"),
                ("playlist:11:1004", "Избранное"),
            ]
            .into_iter()
            .map(|(id, title)| HomeItem {
                id: id.into(),
                title: title.into(),
                subtitle: String::new(),
                url: None,
                artwork: None,
            })
            .collect(),
            sections: Vec::new(),
        };
        let mixes: Vec<_> = (0..home.items.len())
            .filter(|&index| personal_mix(&home, ProviderId::YandexMusic, index))
            .collect();
        assert_eq!(mixes, [0]);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    QuotaExceeded,
    Network,
    RateLimited { retry_at: std::time::Instant },
    Rejected,
    Expired,
    Revoked,
    Cancelled,
    InvalidInput,
    InvalidResponse,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProviderError {
    pub kind: ErrorKind,
    pub message: String,
}

/// A scoped provider worker panicked. Callers turn this into a normal error
/// instead of re-panicking on the UI executor.
pub(crate) fn worker_stopped() -> ProviderError {
    ProviderError::new(
        ErrorKind::Unavailable,
        crate::tr!("provider.worker-stopped"),
    )
}

impl ProviderError {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub(crate) fn needs_sign_in(&self) -> bool {
        matches!(self.kind, ErrorKind::Expired | ErrorKind::Revoked)
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ProviderError {}

pub enum LoginInput {
    Spotify,
    YouTubeMusic {
        cookies: String,
    },
    ChooseYouTube {
        choices: YouTubeChoices,
        id: String,
    },
    YandexDevice,
    SoundCloudBrowser {
        owner: isize,
    },
    JellyfinPassword {
        server: String,
        username: String,
        password: String,
    },
    JellyfinQuickConnect {
        server: String,
    },
    OpenSubsonic {
        server: String,
        username: String,
        auth: OpenSubsonicAuth,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoginPrompt {
    Browser { url: String },
    Code { code: String, url: String },
    Waiting { message: String },
}

pub fn sign_in(
    provider: ProviderId,
    input: LoginInput,
    cancelled: &AtomicBool,
    prompt: impl Fn(LoginPrompt),
) -> Result<Session, ProviderError> {
    transport::check_cancelled(cancelled)?;
    let epoch = services::auth_epoch(provider);
    let result = match (provider, input) {
        (ProviderId::Spotify, LoginInput::Spotify) => spotify::sign_in(cancelled, prompt),
        (ProviderId::YouTubeMusic, LoginInput::YouTubeMusic { cookies }) => {
            youtube::sign_in(cookies, cancelled)
        }
        (ProviderId::YouTubeMusic, LoginInput::ChooseYouTube { choices, id }) => {
            choices.choose(&id, cancelled)
        }
        (ProviderId::YandexMusic, LoginInput::YandexDevice) => yandex::sign_in(cancelled, prompt),
        (ProviderId::SoundCloud, LoginInput::SoundCloudBrowser { owner }) => {
            soundcloud::browser_sign_in(owner, cancelled, prompt)
        }
        (
            ProviderId::Jellyfin,
            LoginInput::JellyfinPassword {
                server,
                username,
                password,
            },
        ) => jellyfin::sign_in(&server, &username, &password),
        (ProviderId::Jellyfin, LoginInput::JellyfinQuickConnect { server }) => {
            jellyfin::quick_connect(&server, cancelled, prompt)
        }
        (
            ProviderId::OpenSubsonic,
            LoginInput::OpenSubsonic {
                server,
                username,
                auth,
            },
        ) => opensubsonic::sign_in(&server, &username, auth, cancelled),
        _ => Err(ProviderError::new(
            ErrorKind::InvalidInput,
            crate::tr!("provider.unsupported-sign-in"),
        )),
    };
    transport::check_cancelled(cancelled)?;
    ensure_current(provider, epoch)?;
    result
}

fn ensure_current(provider: ProviderId, epoch: u64) -> Result<(), ProviderError> {
    if services::auth_epoch(provider) != epoch {
        return Err(ProviderError::new(
            ErrorKind::Cancelled,
            crate::tr!("provider.request-cancelled"),
        ));
    }
    Ok(())
}

pub fn guest_home(cancelled: &AtomicBool) -> Result<Home, ProviderError> {
    #[cfg(all(windows, feature = "capture"))]
    if std::env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref() == Ok("1") {
        transport::check_cancelled(cancelled)?;
        return Ok(Home {
            title: "Mediadeka".into(),
            items: Vec::new(),
            sections: Vec::new(),
        });
    }
    youtube::home(None, cancelled)
}

pub fn restore(
    provider: ProviderId,
    previous_profile: &Profile,
    credentials: &mut Credentials,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    if provider != credentials.provider() {
        return Err(ProviderError::new(
            ErrorKind::InvalidInput,
            crate::tr!("provider.wrong-service"),
        ));
    }
    match provider {
        ProviderId::Spotify => spotify::restore(credentials, previous_profile, cancelled),
        ProviderId::YouTubeMusic => youtube::restore(credentials, previous_profile, cancelled),
        ProviderId::YandexMusic => yandex::restore(credentials, cancelled),
        ProviderId::SoundCloud => soundcloud::restore(credentials, cancelled),
        ProviderId::Jellyfin => jellyfin::restore(credentials, cancelled),
        ProviderId::OpenSubsonic => opensubsonic::restore(credentials, cancelled),
    }
}

pub(crate) fn restore_in_profile(
    provider: ProviderId,
    previous: &Profile,
    credentials: &mut Credentials,
    directory: &Path,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    if provider == ProviderId::SoundCloud && provider == credentials.provider() {
        return soundcloud::restore_in_profile(credentials, previous, directory, cancelled);
    }
    restore(provider, previous, credentials, cancelled)
}

pub(crate) use soundcloud::clear_browser_session as clear_soundcloud_browser_session;

const RENEWAL_REUSE: std::time::Duration = std::time::Duration::from_secs(60);

struct RenewalGate {
    locks:
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Weak<std::sync::Mutex<()>>>>,
    recent: std::sync::Mutex<std::collections::HashMap<String, (Credentials, std::time::Instant)>>,
}

fn renewal_gate() -> &'static RenewalGate {
    static GATE: std::sync::OnceLock<RenewalGate> = std::sync::OnceLock::new();
    GATE.get_or_init(|| RenewalGate {
        locks: std::sync::Mutex::new(std::collections::HashMap::new()),
        recent: std::sync::Mutex::new(std::collections::HashMap::new()),
    })
}

fn renewal_key(credentials: &Credentials) -> Option<String> {
    use sha2::{Digest, Sha256};

    let (client, token) = match credentials {
        Credentials::Spotify {
            client_id,
            refresh_token,
            ..
        } => (client_id.as_str(), refresh_token),
        Credentials::YandexMusic {
            refresh_token: Some(token),
            ..
        } => ("", token),
        _ => return None,
    };
    let provider = credentials.provider();
    let mut digest = Sha256::new();
    digest.update(provider.as_str());
    digest.update(services::auth_epoch(provider).to_be_bytes());
    digest.update(client.len().to_be_bytes());
    digest.update(client);
    digest.update(token);
    Some(format!("{:x}", digest.finalize()))
}

fn renewal_lock(key: &str) -> std::sync::Arc<std::sync::Mutex<()>> {
    let mut locks = renewal_gate()
        .locks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(key).and_then(|lock| lock.upgrade()) {
        return lock;
    }
    let lock = std::sync::Arc::new(std::sync::Mutex::new(()));
    locks.insert(key.to_owned(), std::sync::Arc::downgrade(&lock));
    lock
}

fn recent_renewal(key: &str) -> Option<Credentials> {
    let mut recent = renewal_gate()
        .recent
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    recent.retain(|_, (_, at)| at.elapsed() < RENEWAL_REUSE);
    recent.get(key).map(|(credentials, _)| credentials.clone())
}

fn remember_renewal(key: String, credentials: &Credentials) {
    let mut recent = renewal_gate()
        .recent
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    recent.retain(|_, (_, at)| at.elapsed() < RENEWAL_REUSE);
    recent.insert(key, (credentials.clone(), std::time::Instant::now()));
}

fn exchange_credentials(
    session: &mut Session,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    match session.provider {
        ProviderId::Spotify => spotify::refresh_access_token(&mut session.credentials),
        ProviderId::YandexMusic => {
            let mut credentials = session.credentials.clone();
            let verified = yandex::renew(&mut credentials, cancelled);
            if verified
                .as_ref()
                .is_ok_and(|verified| verified.profile.id != session.profile.id)
            {
                return Err(ProviderError::new(
                    ErrorKind::Expired,
                    crate::tr!("session.unexpected-account"),
                ));
            }
            session.credentials = credentials;
            verified.map(|_| ())
        }
        _ => Ok(()),
    }
}

pub(crate) fn renew(session: &mut Session, cancelled: &AtomicBool) -> Result<(), ProviderError> {
    transport::check_cancelled(cancelled)?;
    let epoch = services::auth_epoch(session.provider);
    let Some(key) = renewal_key(&session.credentials) else {
        return exchange_credentials(session, cancelled);
    };
    let lock = renewal_lock(&key);
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    transport::check_cancelled(cancelled)?;
    ensure_current(session.provider, epoch)?;
    if let Some(credentials) = recent_renewal(&key) {
        session.credentials = credentials;
        return Ok(());
    }
    let mut updated = session.clone();
    let result = exchange_credentials(&mut updated, cancelled);
    ensure_current(session.provider, epoch)?;
    session.credentials = updated.credentials;
    result?;
    remember_renewal(key, &session.credentials);
    Ok(())
}

pub(crate) use transport::agent as http_agent;
pub(crate) use transport::epoch_seconds;
pub(crate) use transport::{
    Idempotency, Service, request_external, request_external_until, request_limit, response_limit,
    retry_delay, with_service_budget,
};

pub fn home(session: &Session, cancelled: &AtomicBool) -> Result<Home, ProviderError> {
    Ok(match load_home(session, cancelled)? {
        HomeUpdate::Complete(home) => home,
        HomeUpdate::SoundCloud(update) => update.apply(None).0,
    })
}

pub(crate) enum HomeUpdate {
    Complete(Home),
    SoundCloud(Box<SoundCloudUpdate>),
}

pub(crate) fn load_home(
    session: &Session,
    cancelled: &AtomicBool,
) -> Result<HomeUpdate, ProviderError> {
    transport::check_cancelled(cancelled)?;
    match &session.credentials {
        Credentials::Spotify { .. } => spotify::home(session, cancelled),
        Credentials::YouTubeMusic { .. } => youtube::home(Some(&session.credentials), cancelled),
        Credentials::YandexMusic { access_token, .. } => {
            yandex::home(access_token, &session.profile.id, cancelled)
        }
        Credentials::SoundCloud { token, client_id } => {
            return soundcloud::home(token, client_id, &session.profile.id, cancelled)
                .map(Box::new)
                .map(HomeUpdate::SoundCloud);
        }
        Credentials::Jellyfin {
            server,
            device,
            access_token,
        } => jellyfin::home(server, device, access_token, &session.profile.id, cancelled),
        Credentials::OpenSubsonic { .. } => opensubsonic::home(&session.credentials, cancelled),
    }
    .map(HomeUpdate::Complete)
}

#[cfg(test)]
mod renewal_tests {
    use super::*;

    #[test]
    fn a_recent_exchange_is_reused_for_the_same_refresh_token() {
        let cached = Credentials::Spotify {
            client_id: "client".into(),
            access_token: "cached-access".into(),
            refresh_token: "concurrent-refresh".into(),
            access_expires_at: Some(epoch_seconds().unwrap_or_default() + 3600),
            scope: None,
            librespot: None,
        };
        remember_renewal(renewal_key(&cached).unwrap(), &cached);
        let mut session = Session {
            provider: ProviderId::Spotify,
            profile: Profile {
                id: "profile".into(),
                name: "Profile".into(),
            },
            credentials: Credentials::Spotify {
                client_id: "client".into(),
                access_token: "stale-access".into(),
                refresh_token: "concurrent-refresh".into(),
                access_expires_at: Some(0),
                scope: None,
                librespot: None,
            },
            capabilities: Capabilities {
                home: true,
                profile_selection: false,
                device_code: false,
            },
        };
        renew(&mut session, &AtomicBool::new(false)).unwrap();
        assert!(session.credentials == cached);
    }

    #[test]
    fn completed_renewal_locks_are_released() {
        let first = "released-refresh-token";
        drop(renewal_lock(first));
        let probe = renewal_lock("renewal-lock-prune-probe");
        assert!(
            !renewal_gate()
                .locks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains_key(first)
        );
        drop(probe);
    }
}
