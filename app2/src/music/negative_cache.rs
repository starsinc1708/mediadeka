use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::providers::{ErrorKind, ProviderError};

const MAX_ENTRIES: usize = 64;
const NETWORK_FAILURE_TTL: Duration = Duration::from_secs(15);
const PROVIDER_FAILURE_TTL: Duration = Duration::from_secs(60);

struct Entry<K> {
    key: K,
    error: ProviderError,
    until: Instant,
}

pub(crate) struct NegativeCache<K> {
    entries: Mutex<VecDeque<Entry<K>>>,
}

impl<K: Clone + Eq + Send> NegativeCache<K> {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Mutex::new(VecDeque::new()),
        }
    }

    pub(crate) fn get(&self, key: &K, now: Instant) -> Option<ProviderError> {
        let mut entries = self.lock();
        entries.retain(|entry| entry.until > now);
        entries
            .iter()
            .find(|entry| &entry.key == key)
            .map(|entry| entry.error.clone())
    }

    pub(crate) fn remember(&self, key: K, error: &ProviderError) {
        let Some(ttl) = failure_ttl(error.kind) else {
            return;
        };
        let now = Instant::now();
        let mut entries = self.lock();
        entries.retain(|entry| entry.until > now && entry.key != key);
        while entries.len() >= MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(Entry {
            key,
            error: error.clone(),
            until: now + ttl,
        });
    }

    pub(crate) fn clear(&self, key: &K) {
        self.lock().retain(|entry| &entry.key != key);
    }

    pub(crate) fn retain(&self, keep: impl Fn(&K) -> bool) {
        self.lock().retain(|entry| keep(&entry.key));
    }

    pub(crate) fn clear_all(&self) {
        self.lock().clear();
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    #[cfg(test)]
    pub(crate) fn expire_all(&self) {
        let now = Instant::now();
        for entry in self.lock().iter_mut() {
            entry.until = now;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Entry<K>>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn failure_ttl(kind: ErrorKind) -> Option<Duration> {
    match kind {
        ErrorKind::Network => Some(NETWORK_FAILURE_TTL),
        ErrorKind::Rejected | ErrorKind::InvalidResponse | ErrorKind::Unavailable => {
            Some(PROVIDER_FAILURE_TTL)
        }
        ErrorKind::Expired
        | ErrorKind::Revoked
        | ErrorKind::QuotaExceeded
        | ErrorKind::RateLimited { .. }
        | ErrorKind::Cancelled
        | ErrorKind::InvalidInput => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(kind: ErrorKind) -> ProviderError {
        ProviderError {
            kind,
            message: "fixture".into(),
        }
    }

    #[test]
    fn transient_failures_are_bounded_and_auth_failures_are_not_cached() {
        let cache = NegativeCache::new();
        cache.remember("key", &error(ErrorKind::Network));
        assert_eq!(
            cache.get(&"key", Instant::now()),
            Some(error(ErrorKind::Network))
        );
        cache.remember("auth", &error(ErrorKind::Expired));
        assert!(cache.get(&"auth", Instant::now()).is_none());
        cache.expire_all();
        assert!(cache.get(&"key", Instant::now()).is_none());
    }

    #[test]
    fn the_cache_retains_only_the_configured_number_of_failures() {
        let cache = NegativeCache::new();
        for index in 0..MAX_ENTRIES + 10 {
            cache.remember(index, &error(ErrorKind::Unavailable));
        }
        assert_eq!(cache.lock().len(), MAX_ENTRIES);
        assert!(cache.get(&0, Instant::now()).is_none());
        assert!(cache.get(&(MAX_ENTRIES + 9), Instant::now()).is_some());
    }

    #[test]
    fn clearing_and_filtering_release_entries() {
        let cache = NegativeCache::new();
        cache.remember(1, &error(ErrorKind::Network));
        cache.remember(2, &error(ErrorKind::Network));
        cache.clear(&1);
        assert!(cache.get(&1, Instant::now()).is_none());
        cache.retain(|key| *key != 2);
        assert!(cache.get(&2, Instant::now()).is_none());
        cache.remember(3, &error(ErrorKind::Network));
        cache.clear_all();
        assert!(cache.get(&3, Instant::now()).is_none());
    }
}
