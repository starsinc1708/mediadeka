mod account;
#[cfg(windows)]
mod browser;
#[cfg(target_os = "linux")]
mod browser_linux;
#[cfg(target_os = "macos")]
mod browser_macos;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod browser_policy;
pub(super) mod catalog;
mod collection;
mod download;
mod feed;
mod home;
mod item;
pub(super) mod likes;
mod playlist;
mod radio;
mod stream;
pub(crate) use account::clear_browser_session;
#[cfg(all(test, windows))]
pub(super) use account::sign_in;
pub(super) use account::{browser_sign_in, restore, restore_in_profile};
#[cfg(target_os = "linux")]
pub(crate) use browser_linux::run_helper as run_browser_helper;
#[cfg(target_os = "macos")]
pub(crate) use browser_macos::{
    Action as BrowserAction, Job as BrowserJob, Response as BrowserResponse,
    StoreId as BrowserStoreId, jobs as browser_jobs,
};
#[cfg(target_os = "macos")]
pub(crate) use browser_policy::login_url as browser_login_url;
pub(super) use collection::read_collection;
pub(super) use download::original;

pub(crate) use home::SoundCloudUpdate;
#[cfg(all(test, windows))]
pub(crate) use home::load as load_soundcloud_home_for_test;
pub(crate) use playlist::{personal_playlist_id, system_playlist_id};
pub(super) use playlist::{playlist, playlist_with_progress};
pub(crate) use radio::track_radio;
pub(super) use stream::direct_stream;

use std::sync::atomic::AtomicBool;

use serde_json::Value;
use url::Url;

use super::{ErrorKind, ProviderError, ProviderId, transport::*};

const PROVIDER: ProviderId = ProviderId::SoundCloud;
pub(super) const API: &str = "https://api-v2.soundcloud.com";
const TOKEN_LIMIT: usize = 2048;

#[cfg(target_os = "macos")]
pub(crate) fn valid_browser_token(token: &str) -> bool {
    valid_token(token, TOKEN_LIMIT)
}

#[cfg(all(test, windows, feature = "capture"))]
static TEST_API: std::sync::OnceLock<std::net::SocketAddr> = std::sync::OnceLock::new();

#[cfg(all(test, windows, feature = "capture"))]
pub(crate) fn use_loopback_for_test(address: std::net::SocketAddr) {
    assert!(address.ip().is_loopback());
    TEST_API.set(address).expect("one SoundCloud test process");
}

pub(super) use crate::model::reference::soundcloud_valid_track_id as valid_track_id;

fn resolve(
    agent: &ureq::Agent,
    url: &Url,
    token: &str,
    client_id: &str,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, ProviderError> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("url", url.as_str())
        .finish();
    get_with_cancelled(
        agent,
        &format!("/resolve?{query}"),
        token,
        client_id,
        cancelled,
    )
}

pub(super) fn get_with_cancelled(
    agent: &ureq::Agent,
    path: &str,
    token: &str,
    client_id: &str,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, ProviderError> {
    if !valid_token(token, TOKEN_LIMIT) || !valid_client_id(client_id) {
        return Err(ProviderError::new(
            ErrorKind::Expired,
            crate::tr!("provider.soundcloud.connection-invalid"),
        ));
    }
    let url = format!("{API}{path}");
    #[cfg(all(test, windows, feature = "capture"))]
    let url = TEST_API
        .get()
        .map_or(url, |address| format!("http://{address}{path}"));
    fetch(PROVIDER, cancelled, || {
        agent
            .get(&url)
            .query("client_id", client_id)
            .header("Authorization", format!("OAuth {token}"))
            .header("Accept", "application/json")
            .call()
    })
    .map_err(|error| {
        if error.kind == ErrorKind::Expired {
            ProviderError::new(
                ErrorKind::Expired,
                crate::tr!("provider.soundcloud.session-expired"),
            )
        } else {
            error
        }
    })
}

pub(super) fn home(
    token: &str,
    client_id: &str,
    profile_id: &str,
    cancelled: &AtomicBool,
) -> Result<SoundCloudUpdate, ProviderError> {
    let agent = agent();
    home::load(profile_id, cancelled, |path| {
        get_with_cancelled(&agent, path, token, client_id, Some(cancelled))
    })
}

fn valid_client_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}
