use gpui::{Context, Task};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use crate::{
    integrations::{Service, listenbrainz::{API, Client}, personalization::RemoteListen},
    storage::Store,
};
use super::Integrations;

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
    fn message(&self) -> (String, bool) {
        let (key, warning) = match self {
            Self::Unavailable => ("settings.integration.history-refresh-unavailable", true),
            Self::ReadFailed => ("settings.integration.history-refresh-failed", true),
            Self::CachedReadFailed => ("settings.integration.history-cache-failed", true),
            Self::QueueFailed => ("settings.integration.history-queue-failed", true),
            Self::ExportFailed => ("settings.integration.history-export-failed", true),
            Self::Queue { pending, blocked } => return (
                crate::trf!("settings.integration.listenbrainz-queue-count", pending = *pending, blocked = *blocked),
                false,
            ),
            Self::Exported(0) => ("settings.integration.history-no-eligible-listens", false),
            Self::Exported(count) => return (
                crate::trf!("account.listenbrainz-history-enqueued", count = *count),
                false,
            ),
        };
        (crate::localization::text(key).to_owned(), warning)
    }
}

enum ReadOutcome {
    Snapshot(Option<Vec<RemoteListen>>),
    Unavailable,
    Superseded,
}

#[derive(Default)]
pub(super) struct History {
    pub(super) remote: Option<Vec<RemoteListen>>,
    note: Option<Notice>,
    remote_stale: bool,
    confirm_clear: bool,
    task: Option<Task<()>>,
    cancelled: Option<Arc<AtomicBool>>,
}

impl History {
    pub(super) fn cancel(&mut self) {
        if let Some(flag) = self.cancelled.take() { flag.store(true, Ordering::Release); }
        self.task = None;
        self.confirm_clear = false;
    }

    pub(super) fn clear(&mut self) {
        self.cancel();
        self.remote = None;
        self.remote_stale = false;
        self.note = None;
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
    fn drop(&mut self) { self.cancel(); }
}

impl Integrations {
    pub(in crate::ui) fn history_ready(&self) -> bool {
        self.rows[Service::ListenBrainz as usize].supports_history()
    }

    pub(in crate::ui) fn history_busy(&self) -> bool {
        self.history.task.is_some()
    }

    pub(in crate::ui) fn history_note(&self) -> Option<(String, bool)> {
        self.history.note.as_ref().map(Notice::message)
    }

    pub(in crate::ui) fn history_snapshot_stale(&self) -> bool {
        self.history.remote_stale
    }

    pub(in crate::ui) fn remote_listens(&self) -> Option<&[RemoteListen]> {
        self.history.remote.as_deref()
    }

    pub(super) fn restore_remote_history(&mut self, cx: &mut Context<Self>) {
        self.read_history(false, cx);
    }

    pub(in crate::ui) fn read_history(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let row = &self.rows[Service::ListenBrainz as usize];
        if !self.preferences.consent(Service::ListenBrainz).remote_reads || !row.supports_history() || self.history_busy() { return; }
        let Some((revision, name)) = row.read_context() else { return; };
        let flag = self.history.begin();
        self.history.task = Some(cx.spawn(async move |this, cx| {
            let result = if refresh {
                let cancel = flag.clone();
                let binding = revision.clone();
                let outcome = crate::runtime::network().spawn(move || {
                    let allowed = Store::open_default().and_then(|store| store.may_read_listenbrainz_history(&binding))
                        .map_err(|_| ())?;
                    if !allowed || cancel.load(Ordering::Acquire) {
                        return Ok(ReadOutcome::Superseded);
                    }
                    match Client::at(API, None).lookup(&name, None, 100, Some(&cancel)).map_err(|_| ())? {
                        Some(rows) => Ok(ReadOutcome::Snapshot(Some(rows))),
                        None => Ok(ReadOutcome::Unavailable),
                    }
                }).await;
                match outcome {
                    Ok(ReadOutcome::Snapshot(Some(rows))) if !flag.load(Ordering::Acquire) => {
                        crate::runtime::database().spawn(move || {
                            let saved = Store::open_default()?.cache_listenbrainz_history(&revision, &rows)?;
                            Ok::<_, crate::storage::StoreError>(if saved {
                                ReadOutcome::Snapshot(Some(rows))
                            } else {
                                ReadOutcome::Superseded
                            })
                        }).await.map_err(|_| ())
                    }
                    other => other,
                }
            } else {
                crate::runtime::database().spawn(move || Store::open_default()?.cached_listenbrainz_history(&revision))
                    .await.map(ReadOutcome::Snapshot).map_err(|_| ())
            };
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) { return; }
                this.history.task = None;
                this.history.cancelled = None;
                match result {
                    Ok(ReadOutcome::Snapshot(rows)) => {
                        this.history.remote = rows;
                        this.history.remote_stale = false;
                    }
                    Ok(ReadOutcome::Unavailable) => {
                        this.history.remote_stale = this.history.remote.is_some();
                        this.history.note = Some(Notice::Unavailable);
                    }
                    Ok(ReadOutcome::Superseded) => {}
                    Err(()) if refresh => {
                        this.history.remote_stale = this.history.remote.is_some();
                        this.history.note = Some(Notice::ReadFailed);
                    }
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
        if self.history_busy() { return; }
        let Some(revision) = self.rows[Service::ListenBrainz as usize].export_context() else { return; };
        if discard && !self.history.confirm_clear {
            self.history.confirm_clear = true;
            cx.notify();
            return;
        }
        let flag = self.history.begin();
        self.history.task = Some(cx.spawn(async move |this, cx| {
            let result = crate::runtime::database().spawn(move || {
                Store::open_default()?.listenbrainz_queue_counts(&revision, discard)
            }).await;
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) { return; }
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
        if !self.preferences.consent(Service::ListenBrainz).publish_history || self.history_busy() { return; }
        let Some(revision) = row.export_context() else { return; };
        let flag = self.history.begin();
        self.history.task = Some(cx.spawn(async move |this, cx| {
            let result = crate::runtime::database().spawn(move || Store::open_default()?.enqueue_listenbrainz_history(&revision)).await;
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) { return; }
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
