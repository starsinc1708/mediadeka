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

fn test_prefetch() -> (Prefetch, async_channel::Receiver<()>) {
    let (wake, receiver) = async_channel::bounded(1);
    (
        Prefetch {
            requests: Arc::new(Mutex::new(VecDeque::new())),
            wake,
            preference: SourcePreference::default(),
            upcoming: Vec::new(),
            enabled: true,
        },
        receiver,
    )
}

fn start_pending(prefetch: &Prefetch) -> Task {
    let task = prefetch.pending().pop_front().unwrap();
    assert!(task.ticket.begin(Instant::now()));
    task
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
fn failure_backs_off_without_blocking_the_second_occurrence_and_retries_are_bounded() {
    let (mut prefetch, _wake) = test_prefetch();
    prefetch.replace(
        vec![recording(1), recording(2)],
        false,
        SourcePreference::Automatic,
    );
    let first = start_pending(&prefetch);
    assert_eq!(first.ticket.snapshot(), PreparationStatus::Preparing);
    first.ticket.finish(None);
    assert_eq!(first.ticket.snapshot(), PreparationStatus::Waiting);
    assert!(!first.ticket.needs_work(Instant::now()));
    assert_eq!(start_pending(&prefetch).entry.index, 2);

    for attempt in 1..MAX_ATTEMPTS {
        let now = first.ticket.state().last_attempt.unwrap() + RETRY_DELAY;
        assert!(first.ticket.begin(now), "retry {attempt}");
        first.ticket.finish(None);
    }
    assert_eq!(first.ticket.snapshot(), PreparationStatus::Unavailable);
    assert!(!first.ticket.needs_work(Instant::now() + RETRY_DELAY));
    prefetch.replace(
        vec![recording(1), recording(2)],
        true,
        SourcePreference::Automatic,
    );
    assert!(prefetch.pending().is_empty());
    assert_eq!(first.ticket.snapshot(), PreparationStatus::Unavailable);
    assert!(!first.ticket.0.cancelled.load(Ordering::Acquire));
}

#[test]
fn keeps_two_actual_occurrences_and_reuses_one_ticket_for_duplicate_recordings() {
    let (mut prefetch, _wake) = test_prefetch();
    let first = recording(1);
    let mut duplicate = first.clone();
    duplicate.index = 4;
    prefetch.replace(
        vec![first, duplicate, recording(3)],
        false,
        SourcePreference::Automatic,
    );
    let initial = start_pending(&prefetch);
    assert_eq!(initial.entry.index, 1);
    assert!(prefetch.pending().is_empty());
    let mut snapshot = Arc::default();
    prefetch.publish(&mut snapshot);
    assert_eq!(
        snapshot
            .iter()
            .map(|item| item.entry.index)
            .collect::<Vec<_>>(),
        [1, 4]
    );

    prefetch.replace(
        vec![recording(3), recording(1)],
        false,
        SourcePreference::Automatic,
    );
    assert!(!initial.ticket.0.cancelled.load(Ordering::Acquire));
    assert_eq!(start_pending(&prefetch).entry.index, 3);

    prefetch.replace(vec![recording(3)], false, SourcePreference::Automatic);
    assert!(initial.ticket.0.cancelled.load(Ordering::Acquire));
    assert!(prefetch.pending().is_empty());
}

#[test]
fn expired_audio_is_eligible_for_renewal_in_the_final_window() {
    let (mut prefetch, _wake) = test_prefetch();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("renewed.wav");
    std::fs::write(&path, b"fixture audio").unwrap();
    let entry = entry(1, Some(Media::File(path)));
    prefetch.replace(vec![entry.clone()], false, SourcePreference::Automatic);
    let initial = start_pending(&prefetch);
    initial.ticket.finish(prepare(
        &entry,
        &initial.ticket.0.cancelled,
        &SourcePreference::Automatic,
    ));
    initial.ticket.state().value.as_mut().unwrap().expires = Instant::now();
    assert_eq!(initial.ticket.snapshot(), PreparationStatus::Waiting);

    prefetch.replace(vec![entry.clone()], false, SourcePreference::Automatic);
    assert!(prefetch.pending().is_empty());
    prefetch.replace(vec![entry.clone()], true, SourcePreference::Automatic);
    assert_eq!(start_pending(&prefetch).entry.index, 1);
    assert!(initial.ticket.0.cancelled.load(Ordering::Acquire));
    prefetch.replace(vec![entry], true, SourcePreference::Automatic);
    assert!(prefetch.pending().is_empty());
}

#[test]
fn foreground_load_cancels_running_work_and_keeps_unstarted_work_suspended() {
    let (mut prefetch, _wake) = test_prefetch();
    prefetch.replace(
        vec![recording(1), recording(2)],
        false,
        SourcePreference::Automatic,
    );
    let initial = start_pending(&prefetch);
    prefetch.set_enabled(false);
    assert!(initial.ticket.0.cancelled.load(Ordering::Acquire));
    assert!(prefetch.pending().is_empty());
    assert!(
        prefetch
            .take(&recording(1), &SourcePreference::Automatic)
            .is_none()
    );
    prefetch.set_enabled(true);
    prefetch.drive();
    let second = start_pending(&prefetch);
    assert_eq!(second.entry.index, 2);

    prefetch.replace(
        vec![recording(2)],
        false,
        SourcePreference::ProfilePriority(ProviderId::YandexMusic, Some("other-profile".into())),
    );
    assert!(second.ticket.0.cancelled.load(Ordering::Acquire));
    assert_eq!(start_pending(&prefetch).entry.index, 2);
}

#[test]
fn warms_file_bytes_and_drops_expired_audio() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("prepared.wav");
    std::fs::write(&path, b"fixture audio").unwrap();
    let entry = entry(1, Some(Media::File(path.clone())));
    let ticket = Ticket::default();
    ticket.finish(prepare(
        &entry,
        &AtomicBool::new(false),
        &SourcePreference::Automatic,
    ));
    assert_eq!(ticket.snapshot(), PreparationStatus::AudioReady);
    assert_eq!(ticket.ready().is_some(), cfg!(windows));
    if !cfg!(windows) {
        ticket.state().value.as_mut().unwrap().stream.source = SoundSource::Cached;
        assert!(ticket.ready().is_some());
        ticket
            .state()
            .value
            .as_mut()
            .unwrap()
            .stream
            .content_version = crate::model::ContentVersion::Explicit;
        assert!(ticket.ready().is_none());
    }
    ticket.state().value.as_mut().unwrap().expires = Instant::now();
    assert!(ticket.ready().is_none());
    assert_eq!(ticket.snapshot(), PreparationStatus::Waiting);
    assert!(ticket.state().value.is_none());

    ticket.finish(prepare(
        &entry,
        &ticket.0.cancelled,
        &SourcePreference::Automatic,
    ));
    #[cfg(windows)]
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
    Task {
        entry: Arc::new(entry),
        ticket: ticket.clone(),
        preference: SourcePreference::Automatic,
    }
    .cancel();
    assert!(ticket.state().value.is_none());
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok());
}

#[test]
fn signed_urls_shorten_ticket_lifetime_in_seconds_or_milliseconds() {
    let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    assert_eq!(
        signed_url_lifetime("https://example.test/stream?Expires=1800000011", wall),
        Some(Duration::from_secs(10))
    );
    assert_eq!(
        signed_url_lifetime("https://example.test/stream?exp=1800000000500", wall),
        Some(Duration::ZERO)
    );
    assert_eq!(
        signed_url_lifetime("https://example.test/stream?a=1", wall),
        None
    );
}
