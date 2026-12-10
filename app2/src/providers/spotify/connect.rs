mod selection;

pub(crate) use selection::{active_target, confirms_transfer, confirms_volume, unique_target};

use std::sync::atomic::AtomicBool;

use serde::Deserialize;
use serde_json::json;
use ureq::{Agent, Body, http::Response};

use crate::providers::{
    Credentials, ErrorKind, Profile, ProviderError,
    transport::{
        Idempotency, agent, check_cancelled, current_priority, decode_body, http_error,
        invalid_response, network, request, with_budget,
    },
};

use super::{PROVIDER, api_url, library_access_token};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Device {
    profile_id: String,
    id: Option<String>,
    pub(crate) name: String,
    pub(crate) device_type: String,
    pub(crate) is_active: bool,
    pub(crate) volume_percent: Option<u8>,
    restricted: bool,
    supports_volume: bool,
}

impl Device {
    pub(crate) fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    pub(crate) fn can_transfer(&self) -> bool {
        !self.restricted && self.id().is_some()
    }

    pub(crate) fn can_set_volume(&self) -> bool {
        self.can_transfer() && self.is_active && self.supports_volume
    }
}

pub(crate) fn list(
    credentials: &Credentials,
    profile: &Profile,
    cancelled: &AtomicBool,
) -> Result<Vec<Device>, ProviderError> {
    Client::new(credentials, profile, cancelled, api_url("/v1/me/player"))?.list()
}

pub(crate) fn transfer(
    credentials: &Credentials,
    profile: &Profile,
    device: &Device,
    cancelled: &AtomicBool,
    ensure_current: impl FnOnce() -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    Client::new(credentials, profile, cancelled, api_url("/v1/me/player"))?
        .transfer(device, ensure_current)
}

pub(crate) fn set_volume(
    credentials: &Credentials,
    profile: &Profile,
    device: &Device,
    volume: u8,
    cancelled: &AtomicBool,
    ensure_current: impl FnOnce() -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    Client::new(credentials, profile, cancelled, api_url("/v1/me/player"))?.set_volume(
        device,
        volume,
        ensure_current,
    )
}

#[derive(Deserialize)]
struct DeviceList {
    devices: Vec<WebDevice>,
}

#[derive(Deserialize)]
struct WebDevice {
    id: Option<String>,
    name: String,
    #[serde(rename = "type")]
    device_type: String,
    is_active: bool,
    is_restricted: bool,
    volume_percent: Option<i64>,
    #[serde(default)]
    supports_volume: bool,
}

impl WebDevice {
    fn into_device(self, profile: &Profile) -> Device {
        Device {
            profile_id: profile.id.clone(),
            id: self.id.filter(|id| {
                id.len() <= 1024 && !id.trim().is_empty() && !id.chars().any(char::is_control)
            }),
            name: self.name,
            device_type: self.device_type,
            is_active: self.is_active,
            volume_percent: self
                .volume_percent
                .and_then(|value| u8::try_from(value).ok())
                .filter(|&value| value <= 100),
            restricted: self.is_restricted,
            supports_volume: self.supports_volume,
        }
    }
}

struct Client<'a> {
    agent: Agent,
    endpoint: String,
    authorization: String,
    profile: &'a Profile,
    cancelled: &'a AtomicBool,
}

impl<'a> Client<'a> {
    fn new(
        credentials: &Credentials,
        profile: &'a Profile,
        cancelled: &'a AtomicBool,
        endpoint: String,
    ) -> Result<Self, ProviderError> {
        let token = library_access_token(credentials, profile, cancelled)?;
        Ok(Self {
            agent: agent(),
            endpoint,
            authorization: format!("Bearer {token}"),
            profile,
            cancelled,
        })
    }

    fn list(&self) -> Result<Vec<Device>, ProviderError> {
        let endpoint = format!("{}/devices", self.endpoint);
        let mut response = request(
            PROVIDER,
            Some(self.cancelled),
            Idempotency::Idempotent,
            || {
                self.agent
                    .get(&endpoint)
                    .header("Authorization", &self.authorization)
                    .call()
            },
        )?;
        check_cancelled(self.cancelled)?;
        check_status(&response, 200)?;
        let payload: DeviceList = decode_body(PROVIDER, &mut response)?;
        check_cancelled(self.cancelled)?;
        Ok(payload
            .devices
            .into_iter()
            .map(|device| device.into_device(self.profile))
            .collect())
    }

    fn transfer(
        &self,
        device: &Device,
        ensure_current: impl FnOnce() -> Result<(), ProviderError>,
    ) -> Result<(), ProviderError> {
        let id = self.target(device, device.can_transfer())?;
        self.write(ensure_current, || {
            self.agent
                .put(&self.endpoint)
                .header("Authorization", &self.authorization)
                .send_json(json!({ "device_ids": [id], "play": false }))
        })
    }

    fn set_volume(
        &self,
        device: &Device,
        volume: u8,
        ensure_current: impl FnOnce() -> Result<(), ProviderError>,
    ) -> Result<(), ProviderError> {
        if volume > 100 {
            return Err(ProviderError::new(
                ErrorKind::InvalidInput,
                crate::tr!("provider.spotify.volume-range"),
            ));
        }
        let id = self.target(device, device.can_set_volume())?;
        let endpoint = format!("{}/volume", self.endpoint);
        let volume = volume.to_string();
        self.write(ensure_current, || {
            self.agent
                .put(&endpoint)
                .query("device_id", id)
                .query("volume_percent", &volume)
                .header("Authorization", &self.authorization)
                .send_empty()
        })
    }

    fn write(
        &self,
        ensure_current: impl FnOnce() -> Result<(), ProviderError>,
        send: impl FnOnce() -> Result<Response<Body>, ureq::Error>,
    ) -> Result<(), ProviderError> {
        let response = with_budget(PROVIDER, current_priority(), Some(self.cancelled), || {
            ensure_current()?;
            check_cancelled(self.cancelled)?;
            send().map_err(|error| network(PROVIDER, error))
        })??;
        check_status(&response, 204)
    }

    fn target<'b>(&self, device: &'b Device, allowed: bool) -> Result<&'b str, ProviderError> {
        device
            .id()
            .filter(|_| allowed && device.profile_id == self.profile.id)
            .ok_or_else(|| {
                ProviderError::new(
                    ErrorKind::InvalidInput,
                    crate::tr!("provider.spotify.connect-device-unavailable"),
                )
            })
    }
}

fn check_status(response: &Response<Body>, expected: u16) -> Result<(), ProviderError> {
    let status = response.status();
    if status.as_u16() == expected {
        Ok(())
    } else if status.is_success() {
        Err(invalid_response(PROVIDER))
    } else if status.as_u16() == 403 {
        Err(ProviderError::new(
            ErrorKind::Rejected,
            crate::tr!("provider.spotify.connect-action-rejected"),
        ))
    } else {
        Err(http_error(PROVIDER, response))
    }
}

#[cfg(test)]
mod tests;
