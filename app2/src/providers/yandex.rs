mod ai_credits;
mod auth;
pub(super) mod catalog;
mod collection;
mod editorial;
pub(super) mod likes;
pub(super) use collection::read_collection;
mod landing;
pub(super) mod lyrics;
mod playlist_visibility;
mod playlists;
pub(crate) mod station;
mod streams;
pub(crate) mod suppression;
#[cfg(all(test, windows))]
pub(crate) mod test_server;
pub(super) mod transfer;
mod uncensored;
#[cfg(all(test, windows))]
mod user_preferences_tests;

pub(crate) use ai_credits::confirmed_ai_generation;
pub(super) use auth::{renew, restore, sign_in};
pub(crate) use playlist_visibility::{
    PlaylistVisibility, playlist_visibility, set_playlist_visibility,
};
pub(super) use playlists::playlist;
pub(super) use streams::direct_stream;
pub(crate) use streams::uncensored_stream;
pub(crate) use uncensored::uncensored_track_id;

use std::sync::atomic::AtomicBool;

use serde_json::Value;

use super::{Credentials, ErrorKind, Home, Profile, ProviderError, ProviderId, transport::*};

const PROVIDER: ProviderId = ProviderId::YandexMusic;
const API: &str = "https://api.music.yandex.net";
const TOKEN_LIMIT: usize = 4096;

pub(super) fn api_endpoint(path: &str) -> String {
    endpoint(API, path)
}

fn endpoint(origin: &str, path: &str) -> String {
    #[cfg(all(test, windows))]
    if let Some(endpoint) = test_server::endpoint(path) {
        return endpoint;
    }
    format!("{origin}{path}")
}

pub(super) fn get(
    agent: &ureq::Agent,
    path: &str,
    token: &str,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, ProviderError> {
    check_access(token)?;
    fetch(PROVIDER, cancelled, || {
        agent
            .get(&api_endpoint(path))
            .header("Authorization", format!("OAuth {token}"))
            .call()
    })
}

fn check_access(token: &str) -> Result<(), ProviderError> {
    if !valid_token(token, TOKEN_LIMIT) {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.yandex.connection-invalid"),
        ));
    }
    Ok(())
}

fn confirmed_account<'a>(
    agent: &ureq::Agent,
    credentials: &'a Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
) -> Result<&'a str, ProviderError> {
    check_cancelled(cancelled)?;
    let Credentials::YandexMusic { access_token, .. } = credentials else {
        return Err(invalid_response(PROVIDER));
    };
    if profile.id.is_empty() || !profile.id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_response(PROVIDER));
    }
    if auth::confirm_profile(agent, access_token, Some(cancelled))?.id != profile.id {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.yandex.other-profile"),
        ));
    }
    check_cancelled(cancelled)?;
    Ok(access_token)
}

pub fn home(token: &str, user: &str, cancelled: &AtomicBool) -> Result<Home, ProviderError> {
    if user.is_empty() || !user.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_response(PROVIDER));
    }
    check_cancelled(cancelled)?;
    check_access(token)?;
    let agent = agent();
    let (playlists, wheel, editorial) = std::thread::scope(|scope| {
        let playlists = crate::telemetry::diagnostics::spawn_with_action(scope, || {
            get(
                &agent,
                &format!("/users/{user}/playlists/list"),
                token,
                Some(cancelled),
            )
        });
        let wheel = crate::telemetry::diagnostics::spawn_with_action(scope, || {
            fetch_once(PROVIDER, Some(cancelled), || {
                agent
                    .post(&format!("{API}/wheel/new"))
                    .header("Authorization", format!("OAuth {token}"))
                    .header("Content-Type", "application/json")
                    .send("{}")
            })
        });
        let editorial = editorial::Editorial::fetch(&agent, token, cancelled);
        (
            playlists
                .join()
                .unwrap_or_else(|_| Err(super::worker_stopped())),
            wheel
                .join()
                .unwrap_or_else(|_| Err(super::worker_stopped())),
            editorial,
        )
    });
    check_cancelled(cancelled)?;
    let legacy = landing::parse(
        user,
        playlists.as_ref().unwrap_or(&Value::Null),
        wheel.as_ref().unwrap_or(&Value::Null),
        !editorial.has_waves(),
    );
    let legacy_available = legacy.is_some();
    let mut home = legacy.unwrap_or_else(|| Home {
        title: PROVIDER.display_name().into(),
        items: Vec::new(),
        sections: Vec::new(),
    });
    editorial.append(&mut home);
    if !legacy_available && home.items.is_empty() {
        return Err(playlists
            .err()
            .or_else(|| wheel.err())
            .unwrap_or_else(|| invalid_response(PROVIDER)));
    }
    Ok(home)
}

pub(super) fn numeric_id(value: &Value) -> Option<String> {
    value.as_u64().map(|id| id.to_string()).or_else(|| {
        value
            .as_str()
            .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
            .map(str::to_owned)
    })
}
