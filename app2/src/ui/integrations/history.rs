use super::Integrations;
use crate::{
    integrations::{
        Service,
        listenbrainz::{API, Client},
        personalization::{Consent, RemoteListen},
    },
    storage::Store,
};
use gpui::{Context, Task};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

enum Notice {
    Unavailable,
    ReadFailed,
    CachedReadFailed,
    Queue { pending: usize, blocked: usize },
    QueueFailed,
    Exported(usize),
    ExportFailed,
}

impl Notice {
    fn is_read_failure(&self) -> bool {
        matches!(
            self,
            Self::Unavailable | Self::ReadFailed | Self::CachedReadFailed
        )
    }

    fn message(&self) -> (String, bool) {
        let (key, warning) = match self {
            Self::Unavailable => ("settings.integration.history-refresh-unavailable", true),
            Self::ReadFailed => ("settings.integration.history-refresh-failed", true),
            Self::CachedReadFailed => ("settings.integration.history-cache-failed", true),
            Self::QueueFailed => ("settings.integration.history-queue-failed", true),
            Self::ExportFailed => ("settings.integration.history-export-failed", true),
            Self::Queue { pending, blocked } => {
                return (
                    crate::trf!(
                        "settings.integration.listenbrainz-queue-count",
                        pending = *pending,
                        blocked = *blocked
                    ),
                    false,
                );
            }
            Self::Exported(0) => ("settings.integration.history-no-eligible-listens", false),
            Self::Exported(count) => {
                return (
                    crate::trf!("account.listenbrainz-history-enqueued", count = *count),
                    false,
                );
            }
        };
        (crate::localization::text(key).to_owned(), warning)
    }
}

enum ReadOutcome {
    Snapshot(Vec<RemoteListen>),
    CacheMiss,
    Unavailable,
    Superseded,
}

struct RemoteSnapshot {
    revision: String,
    rows: Vec<RemoteListen>,
    stale: bool,
}

#[derive(Default)]
pub(super) struct History {
    remote: Option<RemoteSnapshot>,
    read_revision: Option<String>,
    note: Option<Notice>,
    confirm_clear: bool,
    task: Option<Task<()>>,
    cancelled: Option<Arc<AtomicBool>>,
}

impl History {
    pub(super) fn cancel(&mut self) {
        if let Some(flag) = self.cancelled.take() {
            flag.store(true, Ordering::Release);
        }
        self.task = None;
        self.confirm_clear = false;
        if self.read_revision.take().is_some() {
            self.note = None;
        }
    }

    pub(super) fn clear_remote(&mut self) {
        self.remote = None;
    }

    pub(super) fn clear(&mut self) {
        self.cancel();
        self.clear_remote();
        self.note = None;
    }

    fn note_read_failure(&mut self, notice: Notice) {
        if let Some(snapshot) = self.remote.as_mut()
            && self.read_revision.as_deref() == Some(snapshot.revision.as_str())
        {
            snapshot.stale = true;
        }
        self.note = Some(notice);
    }

    fn begin(&mut self) -> Arc<AtomicBool> {
        self.cancel();
        let flag = Arc::new(AtomicBool::new(false));
        self.cancelled = Some(flag.clone());
        self.note = None;
        flag
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Integrations {
    fn listenbrainz_consent(&self) -> Consent {
        self.preferences
            .consent(Service::ListenBrainz)
            .restricted_to(self.preferences().consent(Service::ListenBrainz))
    }

    pub(in crate::ui) fn history_read_permitted(&self) -> bool {
        self.listenbrainz_consent().remote_reads
    }

    pub(in crate::ui) fn history_export_permitted(&self) -> bool {
        self.listenbrainz_consent().publish_history
    }

    pub(in crate::ui) fn history_ready(&self) -> bool {
        self.rows[Service::ListenBrainz as usize].supports_history()
    }

    pub(in crate::ui) fn history_busy(&self) -> bool {
        self.history.task.is_some()
    }

    pub(in crate::ui) fn history_reading(&self) -> bool {
        self.history_busy() && self.history.read_revision.is_some()
    }

    pub(in crate::ui) fn history_read_note(&self) -> Option<String> {
        self.history
            .note
            .as_ref()
            .filter(|notice| notice.is_read_failure())
            .map(|notice| notice.message().0)
    }

    pub(in crate::ui) fn history_operation_note(&self) -> Option<(String, bool)> {
        self.history
            .note
            .as_ref()
            .filter(|notice| !notice.is_read_failure())
            .map(Notice::message)
    }

    fn history_revision(&self) -> Option<String> {
        self.rows[Service::ListenBrainz as usize]
            .read_context()
            .map(|(revision, _)| revision)
    }

    pub(in crate::ui) fn history_snapshot(&self) -> Option<(&[RemoteListen], bool)> {
        let snapshot = self.history.remote.as_ref()?;
        (self.history_read_permitted()
            && self.history_revision().as_deref() == Some(snapshot.revision.as_str()))
        .then_some((snapshot.rows.as_slice(), snapshot.stale))
    }

    pub(super) fn restore_remote_history(&mut self, cx: &mut Context<Self>) {
        let revision = self.history_revision();
        if self
            .history
            .read_revision
            .as_deref()
            .is_some_and(|old| Some(old) != revision.as_deref())
        {
            self.history.cancel();
        }
        if let Some(snapshot) = &self.history.remote {
            if revision.as_deref() == Some(snapshot.revision.as_str()) {
                return;
            }
            self.history.clear_remote();
        }
        self.read_history(false, cx);
    }

    pub(in crate::ui) fn read_history(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let row = &self.rows[Service::ListenBrainz as usize];
        if !self.history_read_permitted() || !row.supports_history() || self.history_busy() {
            return;
        }
        let Some((revision, name)) = row.read_context() else {
            return;
        };
        let flag = self.history.begin();
        self.history.read_revision = Some(revision.clone());
        let requested_revision = revision.clone();
        self.history.task = Some(cx.spawn(async move |this, cx| {
            let result = if refresh {
                let cancel = flag.clone();
                let binding = revision.clone();
                let outcome = crate::runtime::network()
                    .spawn(move || {
                        let allowed = Store::open_default()
                            .and_then(|store| store.may_read_listenbrainz_history(&binding))
                            .map_err(|_| ())?;
                        if !allowed || cancel.load(Ordering::Acquire) {
                            return Ok(ReadOutcome::Superseded);
                        }
                        match Client::at(API, None)
                            .lookup(&name, None, 100, Some(&cancel))
                            .map_err(|_| ())?
                        {
                            Some(rows) => Ok(ReadOutcome::Snapshot(rows)),
                            None => Ok(ReadOutcome::Unavailable),
                        }
                    })
                    .await;
                match outcome {
                    Ok(ReadOutcome::Snapshot(rows)) if !flag.load(Ordering::Acquire) => {
                        crate::runtime::database()
                            .spawn(move || {
                                let saved = Store::open_default()?
                                    .cache_listenbrainz_history(&revision, &rows)?;
                                Ok::<_, crate::storage::StoreError>(if saved {
                                    ReadOutcome::Snapshot(rows)
                                } else {
                                    ReadOutcome::Superseded
                                })
                            })
                            .await
                            .map_err(|_| ())
                    }
                    other => other,
                }
            } else {
                crate::runtime::database()
                    .spawn(move || Store::open_default()?.cached_listenbrainz_history(&revision))
                    .await
                    .map(|rows| rows.map_or(ReadOutcome::CacheMiss, ReadOutcome::Snapshot))
                    .map_err(|_| ())
            };
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                this.history.task = None;
                this.history.cancelled = None;
                if !this.history_read_permitted()
                    || this.history_revision().as_deref() != Some(requested_revision.as_str())
                {
                    this.history.read_revision = None;
                    cx.notify();
                    return;
                }
                match result {
                    Ok(ReadOutcome::Snapshot(rows)) => {
                        this.history.remote = Some(RemoteSnapshot {
                            revision: requested_revision,
                            rows,
                            stale: false,
                        });
                    }
                    Ok(ReadOutcome::Unavailable) => {
                        this.history.note_read_failure(Notice::Unavailable)
                    }
                    Ok(ReadOutcome::Superseded | ReadOutcome::CacheMiss) => {}
                    Err(()) if refresh => this.history.note_read_failure(Notice::ReadFailed),
                    Err(()) => this.history.note = Some(Notice::CachedReadFailed),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn confirm_queue_clear(&self) -> bool {
        self.history.confirm_clear
    }

    pub(in crate::ui) fn queue_summary(&mut self, discard: bool, cx: &mut Context<Self>) {
        if self.history_busy() {
            return;
        }
        let Some(revision) = self.rows[Service::ListenBrainz as usize].export_context() else {
            return;
        };
        if discard && !self.history.confirm_clear {
            self.history.confirm_clear = true;
            cx.notify();
            return;
        }
        let flag = self.history.begin();
        self.history.task = Some(cx.spawn(async move |this, cx| {
            let result = crate::runtime::database()
                .spawn(move || Store::open_default()?.listenbrainz_queue_counts(&revision, discard))
                .await;
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                this.history.task = None;
                this.history.cancelled = None;
                this.history.note = Some(match result {
                    Ok((pending, blocked)) => Notice::Queue { pending, blocked },
                    Err(_) => Notice::QueueFailed,
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn export_history(&mut self, cx: &mut Context<Self>) {
        let row = &self.rows[Service::ListenBrainz as usize];
        if !self.history_export_permitted() || self.history_busy() {
            return;
        }
        let Some(revision) = row.export_context() else {
            return;
        };
        let flag = self.history.begin();
        self.history.task = Some(cx.spawn(async move |this, cx| {
            let result = crate::runtime::database()
                .spawn(move || Store::open_default()?.enqueue_listenbrainz_history(&revision))
                .await;
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                this.history.task = None;
                this.history.cancelled = None;
                this.history.note = Some(match result {
                    Ok(count) => {
                        this.rows[Service::ListenBrainz as usize].wake_outbox();
                        Notice::Exported(count)
                    }
                    Err(_) => Notice::ExportFailed,
                });
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[cfg(all(test, feature = "capture"))]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};

    #[test]
    fn history_actions_require_committed_and_requested_consent_after_a_failed_save() {
        let cx = TestAppContext::single();
        cx.update(|cx| {
            let state = cx.new(|cx| Integrations::new(false, cx));
            state.update(cx, |state, _| {
                let service = Service::ListenBrainz;
                state.preferences.consent_slot(service).publish_history = true;
                let mut draft = state.preferences().clone();
                draft.consent_slot(service).publish_history = false;
                draft.consent_slot(service).remote_reads = true;
                state.pending_preferences = Some(draft);
                assert!(!state.history_export_permitted());
                assert!(!state.history_read_permitted());
                let mut next = state.preferences().clone();
                next.discord_private = true;
                assert!(!next.consent(service).publish_history);
                state.preferences = next;
                state.pending_preferences = None;
                assert!(state.history_read_permitted());
                assert!(!state.history_export_permitted());
                let mut other_account = state.preferences.clone();
                other_account.consent_slot(service).remote_reads = false;
                state
                    .preferences
                    .restrict_listenbrainz_draft_to(&other_account);
                assert!(!state.history_read_permitted());
                assert!(state.preferences.discord_private);
            });
        });
    }
}
