use std::collections::VecDeque;

use hmac::{Hmac, Mac};
use sha2::Sha256;
use ureq::http::{HeaderMap, Uri, header::AUTHORIZATION};

use super::Trace;

pub(super) struct PrivateIds {
    mac: Option<Hmac<Sha256>>,
    rejected: VecDeque<u64>,
}

impl Default for PrivateIds {
    fn default() -> Self {
        let mut secret = [0; 32];
        Self {
            mac: getrandom::fill(&mut secret)
                .ok()
                .and_then(|()| Hmac::new_from_slice(&secret).ok()),
            rejected: VecDeque::new(),
        }
    }
}

impl PrivateIds {
    fn id(&self, parts: &[&[u8]]) -> Option<u64> {
        let mut mac = self.mac.clone()?;
        for part in parts {
            mac.update(&(part.len() as u64).to_le_bytes());
            mac.update(part);
        }
        Some(u64::from_be_bytes(
            mac.finalize().into_bytes()[..8].try_into().ok()?,
        ))
    }

    pub(super) fn identify(
        &self,
        trace: &mut Trace,
        uri: &Uri,
        headers: &HeaderMap,
        unclassified: bool,
    ) {
        let Some(host) = uri.host() else { return };
        let host = host.to_ascii_lowercase();
        let scheme = uri.scheme_str().unwrap_or_default();
        let port = uri
            .port_u16()
            .unwrap_or(if scheme == "https" { 443 } else { 80 })
            .to_be_bytes();
        let origin = [scheme.as_bytes(), host.as_bytes(), &port];
        if unclassified {
            trace.event.source_id = self
                .id(&[b"origin", origin[0], origin[1], origin[2]])
                .map(|id| format!("{id:016x}"));
        }
        if trace.event.endpoint.provider == "yandex" && host == "api.music.yandex.net" {
            let mut parts = uri.path().trim_start_matches('/').split('/');
            if let (Some(kind @ ("albums" | "artists" | "tracks")), Some(id)) =
                (parts.next(), parts.next())
                && !id.is_empty()
                && id.len() <= 128
                && id.bytes().all(|b| b.is_ascii_digit() || b == b':')
            {
                trace.event.object_id = self
                    .id(&[b"yandex-object", kind.as_bytes(), id.as_bytes()])
                    .map(|id| format!("{id:016x}"));
            }
        }
        if let Some(header) = headers.get(AUTHORIZATION) {
            trace.credential =
                self.id(&[b"auth", origin[0], origin[1], origin[2], header.as_bytes()]);
            trace.rejected_at_start = trace
                .credential
                .is_some_and(|id| self.rejected.contains(&id));
        }
    }

    pub(super) fn reject(&mut self, key: u64) {
        if !self.rejected.contains(&key) {
            if self.rejected.len() == 128 {
                self.rejected.pop_front();
            }
            self.rejected.push_back(key);
        }
    }
}
