use gpui::{Context, Task};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use crate::{
    integrations::{Service, listenbrainz::{API, Client}, personalization::RemoteListen, scrobble::listenbrainz_error},
    storage::Store,
};
use super::Integrations;

#[derive(Default)]
pub(super) struct History {
    pub(super) remote: Option<Vec<RemoteListen>>,
    note: Option<String>,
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

    pub(in crate::ui) fn history_note(&self) -> Option<&str> {
        self.history.note.as_deref()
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
                let rows = crate::runtime::network().spawn(move || {
                    let allowed = Store::open_default().and_then(|store| store.may_read_listenbrainz_history(&binding))
                        .map_err(|error| error.to_string())?;
                    if !allowed || cancel.load(Ordering::Acquire) { return Ok(None); }
                    Client::at(API, None).lookup(&name, None, 100, Some(&cancel)).map_err(listenbrainz_error)
                }).await;
                match rows {
                    Ok(Some(rows)) if !flag.load(Ordering::Acquire) => {
                        crate::runtime::database().spawn(move || {
                            let saved = Store::open_default()?.cache_listenbrainz_history(&revision, &rows)?;
                            Ok::<_, crate::storage::StoreError>(saved.then_some(rows))
                        }).await.map_err(|e| e.to_string())
                    }
                    Ok(_) => Ok(None),
                    Err(message) => Err(message),
                }
            } else {
                crate::runtime::database().spawn(move || Store::open_default()?.cached_listenbrainz_history(&revision)).await.map_err(|e| e.to_string())
            };
            let _ = this.update(cx, |this, cx| {
                if flag.load(Ordering::Acquire) { return; }
                this.history.task = None;
                this.history.cancelled = None;
                match result {
                    Ok(rows) => { if rows.is_some() || !refresh { this.history.remote = rows; } }
                    Err(error) => this.history.note = Some(error),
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
                    Ok((pending, blocked)) => crate::trf!("settings.integration.listenbrainz-queue-count", pending, blocked),
                    Err(error) => error.to_string(),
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
                        crate::trf!("account.listenbrainz-history-enqueued", count)
                    }
                    Err(error) => error.to_string(),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }
}
