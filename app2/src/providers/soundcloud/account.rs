#[cfg(test)]
mod tests;

use std::{
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use serde_json::Value;
use url::Url;

#[cfg(windows)]
use super::browser;
#[cfg(target_os = "linux")]
use super::browser_linux as browser;
#[cfg(target_os = "macos")]
use super::browser_macos as browser;
use super::{PROVIDER, TOKEN_LIMIT, get_with_cancelled, valid_client_id};
use crate::providers::{
    Credentials, ErrorKind, LoginPrompt, Profile, ProviderError, Session,
    transport::{
        agent, check_cancelled, field, http_error, invalid_response, network, valid_token,
    },
};

const PUBLIC_PAGE: &str = "https://soundcloud.com/";
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(18);
const MAX_SCRIPTS: usize = 12;
const RESPONSE_LIMIT: u64 = 4 * 1024 * 1024;

pub(in crate::providers) fn browser_sign_in(
    owner: isize,
    cancelled: &AtomicBool,
    prompt: impl Fn(LoginPrompt),
) -> Result<Session, ProviderError> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        prompt(LoginPrompt::Waiting {
            message: crate::tr!("provider.soundcloud.start-instructions").into(),
        });
        let profile = crate::profile::directory().ok_or_else(|| {
            ProviderError::new(
                ErrorKind::Unavailable,
                crate::tr!("provider.soundcloud.profile-directory"),
            )
        })?;
        browser::sign_in(&profile, owner, cancelled, |token| {
            prompt(LoginPrompt::Waiting {
                message: crate::tr!("provider.soundcloud.checking-account").into(),
            });
            sign_in(token, cancelled)
        })
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (owner, prompt);
        check_cancelled(cancelled)?;
        Err(ProviderError::new(
            ErrorKind::Unavailable,
            crate::tr!("provider.soundcloud.platform-unavailable"),
        ))
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(in crate::providers) fn sign_in(
    token: String,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    check_cancelled(cancelled)?;
    if !valid_token(&token, TOKEN_LIMIT) {
        return Err(ProviderError::new(
            ErrorKind::InvalidResponse,
            crate::tr!("provider.soundcloud.invalid-session"),
        ));
    }
    let client_id = discover_client_id(cancelled)?;
    check_cancelled(cancelled)?;
    let response = get_with_cancelled(&agent(), "/me", &token, &client_id, Some(cancelled));
    check_cancelled(cancelled)?;
    profile(response.map_err(profile_error)?, token, client_id).map_err(profile_error)
}

pub(in crate::providers) fn restore(
    credentials: &mut Credentials,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    restore_credentials(credentials, None, cancelled, |_| Ok(None))
}

pub(in crate::providers) fn restore_in_profile(
    credentials: &mut Credentials,
    previous: &Profile,
    directory: &Path,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError> {
    restore_credentials(credentials, Some(previous), cancelled, |expired| {
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        return browser::renew(directory, expired, cancelled);
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        {
            let _ = (directory, expired);
            Ok(None)
        }
    })
}

fn confirm_restored_profile(
    session: Session,
    previous: &Profile,
) -> Result<Session, ProviderError> {
    if session.profile.id != previous.id {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.soundcloud.different-profile"),
        ));
    }
    Ok(session)
}

pub(crate) fn clear_browser_session(
    directory: &Path,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    return browser::clear_browser_session(directory, cancelled);
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = directory;
        check_cancelled(cancelled)
    }
}

fn restore_credentials(
    credentials: &mut Credentials,
    previous: Option<&Profile>,
    cancelled: &AtomicBool,
    renew: impl FnOnce(&str) -> Result<Option<String>, ProviderError>,
) -> Result<Session, ProviderError> {
    let agent = agent();
    restore_with(
        credentials,
        previous,
        cancelled,
        |token, client_id, cancelled| {
            get_with_cancelled(&agent, "/me", token, client_id, Some(cancelled))
        },
        || discover_client_id(cancelled),
        renew,
    )
}

fn restore_with(
    credentials: &mut Credentials,
    previous: Option<&Profile>,
    cancelled: &AtomicBool,
    mut verify: impl FnMut(&str, &str, &AtomicBool) -> Result<Value, ProviderError>,
    discover: impl FnOnce() -> Result<String, ProviderError>,
    renew: impl FnOnce(&str) -> Result<Option<String>, ProviderError>,
) -> Result<Session, ProviderError> {
    let Credentials::SoundCloud { token, client_id } = &*credentials else {
        unreachable!()
    };
    check_cancelled(cancelled)?;
    if !valid_token(token, TOKEN_LIMIT) {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.soundcloud.invalid-credentials"),
        ));
    }

    let mut verified_client = client_id.clone();
    let mut response = verify(token, client_id, cancelled);
    check_cancelled(cancelled)?;
    if response
        .as_ref()
        .is_err_and(|error| matches!(error.kind, ErrorKind::Rejected | ErrorKind::Expired))
    {
        let discovered = discover();
        check_cancelled(cancelled)?;
        let current_client = discovered?;
        if current_client != *client_id {
            response = verify(token, &current_client, cancelled);
            check_cancelled(cancelled)?;
            verified_client = current_client;
        }
    }

    let mut verified_token = token.clone();
    if previous.is_some()
        && response
            .as_ref()
            .is_err_and(|error| error.kind == ErrorKind::Expired)
    {
        match renew(token) {
            Ok(Some(candidate)) if candidate != *token => {
                response = verify(&candidate, &verified_client, &AtomicBool::new(false));
                verified_token = candidate;
            }
            result => {
                check_cancelled(cancelled)?;
                result?;
            }
        }
    }
    let session = profile(
        response.map_err(profile_error)?,
        verified_token,
        verified_client,
    )
    .map_err(profile_error)?;
    let session = match previous {
        Some(previous) => confirm_restored_profile(session, previous)?,
        None => session,
    };
    *credentials = session.credentials.clone();
    check_cancelled(cancelled)?;
    Ok(session)
}

fn profile_error(error: ProviderError) -> ProviderError {
    match error.kind {
        ErrorKind::Rejected => ProviderError::new(
            ErrorKind::Unavailable,
            crate::tr!("provider.soundcloud.profile-forbidden"),
        ),
        ErrorKind::InvalidResponse => ProviderError::new(
            ErrorKind::Unavailable,
            crate::tr!("provider.soundcloud.profile-unavailable"),
        ),
        _ => error,
    }
}

fn profile(response: Value, token: String, client_id: String) -> Result<Session, ProviderError> {
    let id = response["id"]
        .as_u64()
        .map(|id| id.to_string())
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let name = field(&response, "username").ok_or_else(|| invalid_response(PROVIDER))?;
    Ok(Session::new(
        Profile { id, name },
        Credentials::SoundCloud { token, client_id },
    ))
}

fn discover_client_id(cancelled: &AtomicBool) -> Result<String, ProviderError> {
    check_cancelled(cancelled)?;
    let deadline = Instant::now() + DISCOVERY_TIMEOUT;
    let agent = agent();
    let page = fetch_text(&agent, PUBLIC_PAGE)?;
    check_cancelled(cancelled)?;
    if let Some(id) = hydrated_client_id(&page) {
        return Ok(id);
    }
    for url in script_urls(&page).into_iter().rev().take(MAX_SCRIPTS) {
        check_cancelled(cancelled)?;
        if Instant::now() >= deadline {
            break;
        }
        if let Ok(script) = fetch_text(&agent, url.as_str())
            && let Some(id) = inline_client_id(&script)
        {
            return Ok(id.to_owned());
        }
    }
    Err(configuration_unavailable())
}

fn hydrated_client_id(page: &str) -> Option<String> {
    page.split("window.__sc_hydration")
        .skip(1)
        .find_map(|assignment| {
            let data = assignment.trim_start().strip_prefix('=')?.trim_start();
            let entries = serde_json::Deserializer::from_str(data)
                .into_iter::<Vec<Value>>()
                .next()?
                .ok()?;
            let client = entries
                .iter()
                .find(|entry| entry["hydratable"] == "apiClient")?;
            let id = client["data"]["id"].as_str()?;
            valid_client_id(id).then(|| id.to_owned())
        })
}

fn script_urls(page: &str) -> Vec<Url> {
    page.split("<script")
        .skip(1)
        .filter_map(|tag| {
            let (attributes, _) = tag.split_once('>')?;
            let (_, value) = attributes.split_once(" src=")?;
            let quote = value
                .chars()
                .next()
                .filter(|quote| matches!(quote, '"' | '\''))?;
            let url = Url::parse(value.get(1..)?.split_once(quote)?.0).ok()?;
            let host = url.host_str()?;
            (url.scheme() == "https"
                && host.ends_with(".sndcdn.com")
                && url.path().ends_with(".js")
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none())
            .then_some(url)
        })
        .collect()
}

fn inline_client_id(script: &str) -> Option<&str> {
    script.match_indices("client_id").find_map(|(index, name)| {
        let value = script
            .get(index + name.len()..)?
            .trim_start()
            .strip_prefix(':')?
            .trim_start();
        let quote = value
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''))?;
        let id = value.get(1..)?.split_once(quote)?.0;
        valid_client_id(id).then_some(id)
    })
}

fn fetch_text(agent: &ureq::Agent, url: &str) -> Result<String, ProviderError> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| network(PROVIDER, error))?;
    if !response.status().is_success() {
        let mut error = http_error(PROVIDER, &response);
        if matches!(error.kind, ErrorKind::Expired | ErrorKind::Rejected) {
            error.kind = ErrorKind::Unavailable;
        }
        return Err(error);
    }
    response
        .body_mut()
        .with_config()
        .limit(RESPONSE_LIMIT)
        .read_to_string()
        .map_err(|_| configuration_unavailable())
}

fn configuration_unavailable() -> ProviderError {
    ProviderError::new(
        ErrorKind::Unavailable,
        crate::tr!("provider.soundcloud.public-config-unavailable"),
    )
}
