use std::{
    collections::BTreeMap,
    sync::{
        LazyLock, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{ErrorKind, ProviderError, ProviderId};
use crate::model::provider_index;

type Manifest = BTreeMap<String, SharedServiceConfig>;
pub(crate) struct OverrideVault {
    pub(crate) read: fn(&str) -> Option<String>,
    pub(crate) set: fn(&str, Option<&str>) -> std::io::Result<()>,
}

static CAN_SIGN_IN: [AtomicBool; ProviderId::ALL.len()] =
    [const { AtomicBool::new(false) }; ProviderId::ALL.len()];
static VAULT: OnceLock<OverrideVault> = OnceLock::new();
static SERVICES: LazyLock<Manifest> = LazyLock::new(|| {
    parse(option_env!("MEDIADEKA_SERVICES_JSON").unwrap_or(include_str!("services.json")))
});
static GENERATIONS: [AtomicU64; ProviderId::ALL.len()] =
    [const { AtomicU64::new(0) }; ProviderId::ALL.len()];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SharedServiceConfig {
    endpoint: String,
    auth_mode: String,
    capability: String,
    public_client_id: Option<String>,
    contact: Option<String>,
    rate_budget: RateBudget,
    revision: u32,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RateBudget {
    pub(super) concurrent: u8,
    pub(super) per_second: u8,
}

fn parse(input: &str) -> Manifest {
    let entries =
        serde_json::from_str::<BTreeMap<String, serde_json::Value>>(input).unwrap_or_default();
    entries
        .into_iter()
        .filter_map(|(id, value)| {
            let config: SharedServiceConfig = serde_json::from_value(value).ok()?;
            let (endpoint, mode, capability) = match id.as_str() {
                "spotify" => ("https://accounts.spotify.com", "pkce", "sign-in"),
                "yandex-music" => ("https://oauth.yandex.ru", "device", "sign-in"),
                "musicbrainz" => ("https://musicbrainz.org", "guest", "catalog"),
                "deezer" => ("https://api.deezer.com", "guest", "catalog"),
                "itunes" => ("https://itunes.apple.com", "guest", "catalog"),
                _ => return None,
            };
            (config.endpoint == endpoint
                && config.auth_mode == mode
                && config.capability == capability
                && config.revision > 0
                && (1..=4).contains(&config.rate_budget.concurrent)
                && (1..=8).contains(&config.rate_budget.per_second)
                && config
                    .public_client_id
                    .as_deref()
                    .is_none_or(|value| mode != "guest" && valid_id(value))
                && (config.contact.is_none() || id == "musicbrainz"))
                .then_some((id, config))
        })
        .collect()
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn register_vault(vault: OverrideVault) {
    if VAULT.set(vault).is_ok() {
        refresh_availability(ProviderId::Spotify);
        refresh_availability(ProviderId::YandexMusic);
    }
}

fn refresh_availability(provider: ProviderId) {
    CAN_SIGN_IN[provider_index(provider)].store(sign_in_configured(provider), Ordering::Release);
}

pub(crate) fn sign_in_available(provider: ProviderId) -> bool {
    match provider {
        ProviderId::YandexMusic | ProviderId::Spotify => {
            CAN_SIGN_IN[provider_index(provider)].load(Ordering::Acquire)
        }
        _ => true,
    }
}

fn valid_secret(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| b.is_ascii_graphic())
}

pub fn set_service_override(key: &str, value: Option<&str>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let (provider, valid): (ProviderId, fn(&str) -> bool) = match key {
        "spotify" => (ProviderId::Spotify, valid_id),
        "yandex-music" => (ProviderId::YandexMusic, valid_id),
        "yandex-music-secret" => (ProviderId::YandexMusic, valid_secret),
        _ => return Err(ErrorKind::InvalidInput.into()),
    };
    if value.is_some_and(|v| !valid(v)) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let vault = VAULT
        .get()
        .ok_or_else(|| Error::from(ErrorKind::NotConnected))?;
    (vault.set)(key, value)?;
    refresh_availability(provider);
    invalidate(provider.as_str());
    Ok(())
}

pub fn sign_in_configured(provider: ProviderId) -> bool {
    match provider {
        ProviderId::Spotify => spotify_client_id().is_ok(),
        ProviderId::YandexMusic => yandex_client().is_ok(),
        _ => true,
    }
}

fn advanced(key: &str, variable: &str, valid: fn(&str) -> bool) -> Option<String> {
    VAULT
        .get()
        .and_then(|vault| (vault.read)(key))
        .filter(|value| valid(value))
        .or_else(|| std::env::var(variable).ok().filter(|value| valid(value)))
}

fn unavailable() -> ProviderError {
    ProviderError::new(
        ErrorKind::Unavailable,
        crate::tr!("provider.service-unconfigured"),
    )
}

fn client_id(id: &str, variable: &str) -> Result<String, ProviderError> {
    advanced(id, variable, valid_id)
        .or_else(|| SERVICES.get(id)?.public_client_id.clone())
        .ok_or_else(unavailable)
}

pub(super) fn spotify_client_id() -> Result<String, ProviderError> {
    client_id("spotify", "MEDIADEKA_SPOTIFY_CLIENT_ID")
}

pub(super) struct DeviceClient {
    pub(super) id: String,
    pub(super) secret: String,
}

pub(super) fn yandex_client() -> Result<DeviceClient, ProviderError> {
    let id = client_id("yandex-music", "MEDIADEKA_YANDEX_CLIENT_ID")?;
    let secret = advanced(
        "yandex-music-secret",
        "MEDIADEKA_YANDEX_CLIENT_SECRET",
        valid_secret,
    )
    .ok_or_else(unavailable)?;
    Ok(DeviceClient { id, secret })
}

pub(crate) fn musicbrainz_contact() -> Option<String> {
    std::env::var("MEDIADEKA_MUSICBRAINZ_CONTACT")
        .ok()
        .or_else(|| SERVICES.get("musicbrainz")?.contact.clone())
}

pub(super) fn budget(id: &str) -> Option<RateBudget> {
    Some(SERVICES.get(id)?.rate_budget)
}

pub(crate) fn invalidate(id: &str) {
    if let Some(provider) = ProviderId::ALL
        .into_iter()
        .find(|provider| provider.as_str() == id)
    {
        GENERATIONS[provider_index(provider)].fetch_add(1, Ordering::AcqRel);
    }
}

pub(super) fn auth_epoch(provider: ProviderId) -> u64 {
    GENERATIONS[provider_index(provider)].load(Ordering::Acquire)
}

pub(crate) fn epoch() -> u64 {
    static REVISION: LazyLock<u64> = LazyLock::new(|| {
        let mut digest = Sha256::new();
        for (id, service) in SERVICES.iter().filter(|(_, s)| s.auth_mode == "guest") {
            digest.update(id);
            digest.update(service.revision.to_be_bytes());
        }
        let bytes = digest.finalize();
        u64::from_be_bytes(std::array::from_fn(|i| bytes[i]))
    });
    *REVISION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_manifest_and_cancelled_guest_dispatch_require_no_keys() {
        for input in ["", "{}", "null", "{"] {
            assert!(parse(input).is_empty());
        }
        let manifest = parse(include_str!("services.json"));
        assert_eq!(manifest.len(), 5);
        assert!(manifest["musicbrainz"].public_client_id.is_none());
        assert_eq!(manifest["musicbrainz"].rate_budget.per_second, 1);
        assert!(
            super::super::transport::catalog_get(
                "musicbrainz.org",
                &std::sync::atomic::AtomicBool::new(true),
                std::time::Instant::now() + std::time::Duration::from_secs(2),
                || panic!("cancelled before dispatch")
            )
            .is_err_and(|error| error.kind == ErrorKind::Cancelled)
        );
    }

    #[test]
    fn rejects_secrets_unsafe_origins_and_invalid_limits_per_service() {
        let mut config: serde_json::Value =
            serde_json::from_str(include_str!("services.json")).unwrap();
        config["spotify"]["clientSecret"] = "fixture-secret".into();
        config["yandex-music"]["endpoint"] = "https://example.invalid".into();
        config["deezer"]["rateBudget"]["perSecond"] = 0.into();
        let parsed = parse(&config.to_string());
        assert_eq!(
            parsed.keys().map(String::as_str).collect::<Vec<_>>(),
            ["itunes", "musicbrainz"]
        );
        assert!(set_service_override("spotify", Some("malformed\nvalue")).is_err());
        assert!(set_service_override("unsupported", None).is_err());
    }
}
