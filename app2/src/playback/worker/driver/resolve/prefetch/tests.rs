use std::sync::{Arc, Mutex, OnceLock, mpsc::Sender};

use crate::{playback::tests::entry, playlist::Media, providers::ProviderId};

use super::*;

#[cfg(windows)]
mod native;

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Event {
    Cancelled(usize),
    Settled { index: usize, ready: bool },
}

static EVENTS: OnceLock<Sender<Event>> = OnceLock::new();

pub(super) fn observe(event: Event) {
    if let Some(events) = EVENTS.get() {
        let _ = events.send(event);
    }
}

fn test_prefetch() -> (
    Prefetch,
    Arc<Mutex<Option<Task>>>,
    async_channel::Receiver<()>,
) {
    let requests = Arc::new(Mutex::new(None));
    let (wake, receiver) = async_channel::bounded(1);
    (
        Prefetch {
            requests: Arc::clone(&requests),
            wake,
            upcoming: None,
        },
        requests,
        receiver,
    )
}

fn pending(requests: &Mutex<Option<Task>>) -> Task {
    requests.lock().unwrap().take().unwrap()
}

fn recording(index: usize) -> QueueEntry {
    entry(
        index,
        Some(Media::Provider {
            provider: ProviderId::YandexMusic,
            id: index.to_string(),
        }),
    )
}

#[test]
fn failed_preparation_retries_are_bounded() {
    assert_eq!(retry_delay(1), Some(RETRY_DELAY));
    assert_eq!(retry_delay(MAX_ATTEMPTS - 1), Some(RETRY_DELAY));
    assert_eq!(retry_delay(MAX_ATTEMPTS), None);
}

#[test]
fn audio_prefetch_only_tracks_the_first_upcoming_occurrence() {
    let (mut prefetch, requests, _wake) = test_prefetch();
    prefetch.replace(vec![recording(1), recording(2)], false);
    let initial = pending(&requests);
    assert_eq!(initial.entry.index, 1);

    prefetch.replace(vec![recording(3), recording(1)], false);
    let replacement = pending(&requests);
    assert!(initial.ticket.0.cancelled.load(Ordering::Acquire));
    assert_eq!(replacement.entry.index, 3);
    assert!(!replacement.ticket.0.cancelled.load(Ordering::Acquire));

    prefetch.replace(
        vec![
            entry(7, Some(Media::File("local.wav".into()))),
            recording(3),
        ],
        true,
    );
    assert!(replacement.ticket.0.cancelled.load(Ordering::Acquire));
    assert!(requests.lock().unwrap().is_none());
}

#[test]
fn completed_attempts_are_eligible_for_one_renewal_in_the_final_window() {
    let (mut prefetch, requests, _wake) = test_prefetch();
    prefetch.replace(vec![recording(1)], false);
    let initial = pending(&requests);
    initial.ticket.0.finished.store(true, Ordering::Release);

    prefetch.replace(vec![recording(1)], false);
    assert!(requests.lock().unwrap().is_none());
    prefetch.replace(vec![recording(1)], true);
    assert_eq!(pending(&requests).entry.index, 1);
    assert!(initial.ticket.0.cancelled.load(Ordering::Acquire));
    prefetch.replace(vec![recording(1)], true);
    assert!(requests.lock().unwrap().is_none());
}
