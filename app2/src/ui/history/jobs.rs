use crate::{tr, trf};

use std::{
    collections::{BTreeMap, VecDeque},
    io::ErrorKind,
    sync::{Arc, Weak},
    time::Duration,
};

use gpui::{Context, Task};

use crate::{
    localization::{Locale, text_for},
    playback::{
        CollectionPlan, CollectionProgressUpdate, ListeningCheckpoint, ListeningEvent,
        QueueResumePlan, QueueResumeUpdate,
    },
    storage::{Store, StoreError},
};

use super::{MainView, Page};

const LISTENING_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(150), Duration::from_millis(500)];
enum Write {
    Track(Arc<[ListeningEvent]>),
    RemoveTrack(i64),
    Collection(CollectionProgressUpdate),
    Queue(QueueResumeUpdate),
    Statistics(Arc<[ListeningCheckpoint]>),
}

enum Saved {
    Track { started: bool, finished: bool },
    RemovedTrack(i64),
    Collection(Arc<CollectionPlan>),
    Queue(Arc<QueueResumePlan>),
    Statistics,
}

#[derive(Default)]
pub(super) struct Journal {
    writes: VecDeque<Write>,
    writer: Option<Task<()>>,
    checkpoint: Option<Task<()>>,
    checkpoint_failed: bool,
    start_retry: ListeningRetry,
    statistics: StatisticsJournal,
    saved_plan: Weak<CollectionPlan>,
    saved_queue: Weak<QueueResumePlan>,
}

impl Journal {
    pub(super) fn is_writing(&self) -> bool {
        self.writer.is_some()
            || self.checkpoint.is_some()
            || self.checkpoint_failed
            || self.start_retry.suspended
            || self.statistics.has_pending()
    }

    fn ready_write(&self) -> Option<usize> {
        self.writes
            .iter()
            .position(|write| !self.start_retry.suspended || !matches!(write, Write::Track(_)))
    }
}

#[derive(Default)]
struct StatisticsJournal {
    queued: BTreeMap<(String, chrono::NaiveDate), ListeningCheckpoint>,
    pending: Option<Arc<[ListeningCheckpoint]>>,
    retry: ListeningRetry,
}

impl StatisticsJournal {
    fn has_pending(&self) -> bool {
        self.pending.is_some() || !self.queued.is_empty()
    }

    fn push(&mut self, checkpoints: &[ListeningCheckpoint]) {
        for checkpoint in checkpoints {
            let key = (checkpoint.play_id.clone(), checkpoint.day);
            if self
                .queued
                .get(&key)
                .is_none_or(|queued| queued.listened_ms < checkpoint.listened_ms)
            {
                self.queued.insert(key, checkpoint.clone());
            }
        }
    }

    fn next(&mut self) -> Option<Arc<[ListeningCheckpoint]>> {
        if self.retry.suspended || !self.has_pending() {
            return None;
        }
        Some(Arc::clone(self.pending.get_or_insert_with(|| {
            std::mem::take(&mut self.queued).into_values().collect()
        })))
    }

    fn committed(&mut self) {
        self.pending = None;
        self.retry = ListeningRetry::default();
    }
}

#[derive(Default)]
struct ListeningRetry {
    attempts: usize,
    suspended: bool,
}

impl ListeningRetry {
    fn failed(&mut self, error: &StoreError) -> Option<Duration> {
        if temporary_listening_error(error)
            && let Some(&delay) = LISTENING_RETRY_DELAYS.get(self.attempts)
        {
            self.attempts += 1;
            return Some(delay);
        }
        self.suspended = true;
        None
    }

    fn resume(&mut self) {
        if self.suspended {
            self.suspended = false;
            self.attempts = 0;
        }
    }
}

fn temporary_listening_error(error: &StoreError) -> bool {
    match error {
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(error, _)) => matches!(
            error.code,
            rusqlite::ErrorCode::DatabaseBusy
                | rusqlite::ErrorCode::DatabaseLocked
                | rusqlite::ErrorCode::CannotOpen
        ),
        StoreError::Io(error) => {
            matches!(
                error.kind(),
                ErrorKind::WouldBlock
                    | ErrorKind::Interrupted
                    | ErrorKind::TimedOut
                    | ErrorKind::ResourceBusy
            ) || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)))
        }
        _ => false,
    }
}

impl MainView {
    pub(in crate::ui) fn load_history(&mut self, cx: &mut Context<Self>) {
        self.read_listening(true, cx);
    }

    fn read_listening(&mut self, tracks: bool, cx: &mut Context<Self>) {
        // Keep a requested track reload when a position-only refresh arrives.
        let revision = self.history.outcome_revision;
        let reread = revision != self.history.loaded_outcome_revision;
        let tracks = tracks || self.history.loading || reread;
        self.history.loading = tracks;
        if tracks {
            self.history.error = None;
        }
        let after_id = if reread { 0 } else { self.history.after_id };
        let generation = self.history.generation;
        self.history.read = self.history.read.wrapping_add(1);
        let read = self.history.read;
        let space = self.history.space_key();
        self.history.task = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default()?;
                    Ok::<_, crate::storage::StoreError>((
                        tracks
                            .then(|| {
                                store.listening_history_update(
                                    space.kind,
                                    &space.provider,
                                    &space.profile_id,
                                    after_id,
                                )
                            })
                            .transpose()?,
                        store.collection_records(),
                    ))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.history.generation != generation || view.history.read != read {
                    return;
                }
                view.history.loading = false;
                view.history.task = None;
                match result {
                    Ok((update, collections)) => {
                        if let Some(update) = update {
                            view.history
                                .apply(update.records, update.oldest_retained, cx);
                            if after_id == 0 {
                                view.history.loaded_outcome_revision = revision;
                            }
                            view.history.settle();
                        }
                        match collections {
                            Ok(collections) => view.history.collections = collections,
                            Err(error) => {
                                eprintln!("Не удалось прочитать прогресс Mediadeka: {error}")
                            }
                        }
                    }
                    Err(error) => {
                        if tracks {
                            view.history.error = Some(error.to_string());
                        }
                        eprintln!("Не удалось прочитать историю Mediadeka: {error}");
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn record_listening(
        &mut self,
        events: Arc<[ListeningEvent]>,
        cx: &mut Context<Self>,
    ) {
        if !events.is_empty() {
            self.history.journal.start_retry.resume();
            self.write_listening(Write::Track(events), cx);
        }
    }

    pub(super) fn remove_listening_start(&mut self, id: i64, cx: &mut Context<Self>) {
        self.write_listening(Write::RemoveTrack(id), cx);
    }

    pub(in crate::ui) fn record_collection_listening(
        &mut self,
        update: CollectionProgressUpdate,
        cx: &mut Context<Self>,
    ) {
        if let Some(Write::Collection(pending)) = self.history.journal.writes.back_mut()
            && Arc::ptr_eq(&pending.plan, &update.plan)
        {
            *pending = update;
        } else {
            self.write_listening(Write::Collection(update), cx);
        }
    }

    pub(in crate::ui) fn record_queue_resume(
        &mut self,
        update: QueueResumeUpdate,
        cx: &mut Context<Self>,
    ) {
        if let Some(Write::Queue(pending)) = self.history.journal.writes.back_mut() {
            *pending = update;
        } else {
            self.write_listening(Write::Queue(update), cx);
        }
    }

    pub(in crate::ui) fn record_listening_checkpoints(
        &mut self,
        checkpoints: Arc<[ListeningCheckpoint]>,
        cx: &mut Context<Self>,
    ) {
        if !checkpoints.is_empty() {
            self.history.journal.statistics.push(&checkpoints);
            self.start_listening_writer(cx);
        }
    }

    pub(in crate::ui) fn checkpoint_listening_on_close(&mut self, cx: &mut Context<Self>) {
        if self.history.journal.checkpoint.is_some() {
            return;
        }
        self.history.journal.checkpoint_failed = false;
        if let Some(ready) = self.player.read(cx).checkpoint_listening() {
            self.history.journal.checkpoint = Some(cx.spawn(async move |view, cx| {
                let result = ready.recv().await;
                let _ = view.update(cx, |view, cx| {
                    view.history.journal.checkpoint = None;
                    if let Ok(Err(error)) = result {
                        view.history.journal.checkpoint_failed = true;
                        let notice = trf!("history.stats.stop-error", error);
                        view.player
                            .update(cx, |player, cx| player.show_notice(notice, cx));
                    }
                    view.settle_listening_checkpoint(cx);
                    view.drain_listening_checkpoints(cx);
                    view.retry_listening_writes(cx);
                    view.finish_shutdown(cx);
                });
            }));
        } else {
            self.drain_listening_events(cx);
            self.drain_listening_checkpoints(cx);
            self.retry_listening_writes(cx);
        }
    }

    pub(in crate::ui) fn release_listening_checkpoint(&self, cx: &Context<Self>) {
        self.player.read(cx).release_listening_checkpoint();
    }

    fn settle_listening_checkpoint(&mut self, cx: &mut Context<Self>) {
        let (collection, queue) = self.player.update(cx, |player, cx| {
            player.settle_listening_checkpoint(cx);
            (
                player.collection_checkpoint(),
                player.queue_resume_on_close(),
            )
        });
        self.drain_listening_events(cx);
        if let Some(update) = collection {
            self.record_collection_listening(update, cx);
        }
        if let Some(update) = queue {
            self.record_queue_resume(update, cx);
        }
    }

    fn retry_listening_writes(&mut self, cx: &mut Context<Self>) {
        self.history.journal.start_retry.resume();
        self.history.journal.statistics.retry.resume();
        self.start_listening_writer(cx);
    }

    fn drain_listening_events(&mut self, cx: &mut Context<Self>) {
        let events = self
            .player
            .update(cx, |player, _| player.take_listening_events());
        self.record_listening(events.into(), cx);
    }

    fn drain_listening_checkpoints(&mut self, cx: &mut Context<Self>) {
        let checkpoints = self
            .player
            .update(cx, |player, _| player.take_listening_checkpoints());
        self.record_listening_checkpoints(checkpoints.into(), cx);
    }

    fn write_listening(&mut self, write: Write, cx: &mut Context<Self>) {
        self.history.journal.writes.push_back(write);
        self.start_listening_writer(cx);
    }

    fn start_listening_writer(&mut self, cx: &mut Context<Self>) {
        let journal = &mut self.history.journal;
        if journal.writer.is_some()
            || (journal.ready_write().is_none()
                && (journal.statistics.retry.suspended || !journal.statistics.has_pending()))
        {
            return;
        }
        // Journal writes follow playback events in order. Only the first
        // checkpoint of a queue serializes the track snapshot.
        journal.writer = Some(cx.spawn(async move |view, cx| {
            let mut recorded_tracks = false;
            let mut finished_tracks = false;
            let mut recorded_collection = false;
            let mut recorded_statistics = false;
            loop {
                let operation = view.update(cx, |view, _| {
                    let journal = &mut view.history.journal;
                    let write = journal
                        .ready_write()
                        .and_then(|index| journal.writes.remove(index))
                        .or_else(|| journal.statistics.next().map(Write::Statistics))?;
                    let replace_plan = match &write {
                        Write::Track(_) | Write::RemoveTrack(_) | Write::Statistics(_) => false,
                        Write::Collection(update) => {
                            journal.saved_plan.as_ptr() != Arc::as_ptr(&update.plan)
                        }
                        Write::Queue(update) => {
                            journal.saved_queue.as_ptr() != Arc::as_ptr(&update.plan)
                        }
                    };
                    Some((write, replace_plan))
                });
                let Ok(Some((write, replace_plan))) = operation else {
                    break;
                };
                let statistics = matches!(&write, Write::Statistics(_));
                let removing = matches!(&write, Write::RemoveTrack(_));
                let starts = match &write {
                    Write::Track(starts) => Some(Arc::clone(starts)),
                    _ => None,
                };
                let result = crate::runtime::database()
                    .spawn(move || {
                        let store = Store::open_default()?;
                        match write {
                            Write::Track(events) => {
                                store.record_listening_events(&events)?;
                                Ok::<_, crate::storage::StoreError>(Saved::Track {
                                    started: events
                                        .iter()
                                        .any(|event| matches!(event, ListeningEvent::Started(_))),
                                    finished: events.iter().any(|event| {
                                        matches!(event, ListeningEvent::Finished { .. })
                                    }),
                                })
                            }
                            Write::RemoveTrack(id) => {
                                store.delete_history_entry(id)?;
                                Ok(Saved::RemovedTrack(id))
                            }
                            Write::Collection(update) => {
                                store.save_collection_listening(&update, replace_plan)?;
                                Ok(Saved::Collection(update.plan))
                            }
                            Write::Queue(update) => {
                                store.save_queue_resume(&update, replace_plan)?;
                                Ok(Saved::Queue(update.plan))
                            }
                            Write::Statistics(checkpoints) => {
                                store.write_listening_stats(&checkpoints)?;
                                Ok(Saved::Statistics)
                            }
                        }
                    })
                    .await;
                match result {
                    Ok(Saved::Collection(plan)) => {
                        recorded_collection = true;
                        let _ = view.update(cx, |view, _| {
                            view.history.journal.saved_plan = Arc::downgrade(&plan)
                        });
                    }
                    Ok(Saved::Queue(plan)) => {
                        let _ = view.update(cx, |view, _| {
                            view.history.journal.saved_queue = Arc::downgrade(&plan)
                        });
                    }
                    Ok(Saved::Track { started, finished }) => {
                        recorded_tracks |= started;
                        finished_tracks |= finished;
                        let _ = view.update(cx, |view, cx| {
                            if finished {
                                view.history.outcome_revision =
                                    view.history.outcome_revision.wrapping_add(1);
                            }
                            view.history.journal.start_retry = ListeningRetry::default();
                            view.player.update(cx, |player, cx| {
                                for locale in Locale::ALL {
                                    player.clear_notice(text_for(locale, "history.save-error"), cx);
                                }
                            });
                        });
                    }
                    Ok(Saved::RemovedTrack(id)) => {
                        recorded_tracks = true;
                        let _ = view.update(cx, |view, cx| {
                            view.history.remove_row(id, cx);
                            cx.notify();
                        });
                    }
                    Ok(Saved::Statistics) => {
                        recorded_statistics = true;
                        let _ = view.update(cx, |view, cx| {
                            view.history.journal.statistics.committed();
                            view.player.update(cx, |player, cx| {
                                for locale in Locale::ALL {
                                    player.clear_notice(
                                        text_for(locale, "history.stats.save-error"),
                                        cx,
                                    );
                                }
                            });
                        });
                    }
                    Err(error) if statistics => {
                        let Ok(delay) = view.update(cx, |view, cx| {
                            let delay = view.history.journal.statistics.retry.failed(&error);
                            if delay.is_none() {
                                eprintln!("Не удалось сохранить статистику Mediadeka: {error}");
                                view.player.update(cx, |player, cx| {
                                    player.show_notice(tr!("history.stats.save-error").into(), cx)
                                });
                            }
                            delay
                        }) else {
                            break;
                        };
                        if let Some(delay) = delay {
                            cx.background_executor().timer(delay).await;
                        }
                    }
                    Err(error) if removing => {
                        eprintln!("Не удалось удалить запись журнала Mediadeka: {error}");
                        let _ = view.update(cx, |view, cx| {
                            view.player.update(cx, |player, cx| {
                                player.show_notice(tr!("history.remove-error").into(), cx);
                            });
                        });
                    }
                    Err(error) => {
                        let Some(starts) = starts else {
                            eprintln!("Не удалось записать историю Mediadeka: {error}");
                            continue;
                        };
                        let Ok(delay) = view.update(cx, |view, cx| {
                            let journal = &mut view.history.journal;
                            journal.writes.push_front(Write::Track(starts));
                            let delay = journal.start_retry.failed(&error);
                            if delay.is_none() {
                                eprintln!("Не удалось сохранить запуски Mediadeka: {error}");
                                view.player.update(cx, |player, cx| {
                                    player.show_notice(tr!("history.save-error").into(), cx);
                                });
                            }
                            delay
                        }) else {
                            break;
                        };
                        if let Some(delay) = delay {
                            cx.background_executor().timer(delay).await;
                        }
                    }
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.history.journal.writer = None;
                if (recorded_tracks || finished_tracks || recorded_collection)
                    && matches!(view.music_page(), Page::Home | Page::History)
                {
                    view.read_listening(recorded_tracks, cx);
                }
                if recorded_statistics {
                    view.refresh_listening_stats(cx);
                }
                if recorded_tracks {
                    view.smart_history_changed(cx);
                }
                view.finish_shutdown(cx);
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist::{PlaylistKey, PlaylistTrack};

    fn checkpoint(listened_ms: u64) -> ListeningCheckpoint {
        ListeningCheckpoint {
            play_id: "play".into(),
            day: chrono::NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(),
            listened_ms,
            playlist: PlaylistKey::Local(1),
            track: PlaylistTrack {
                id: "track".into(),
                title: "Track".into(),
                artist: "Artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: None,
                media: None,
            },
            account: None,
            metadata_account: None,
        }
    }

    #[test]
    fn statistics_busy_retries_keep_the_exact_in_flight_batch_until_commit() {
        let mut journal = StatisticsJournal::default();
        journal.push(&[checkpoint(100)]);
        let first = journal.next().unwrap();
        journal.push(&[checkpoint(800), checkpoint(200)]);

        let busy = StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            None,
        ));
        for wait in LISTENING_RETRY_DELAYS {
            assert_eq!(journal.retry.failed(&busy), Some(wait));
            assert!(Arc::ptr_eq(&first, &journal.next().unwrap()));
        }
        assert_eq!(journal.retry.failed(&busy), None);
        assert!(journal.next().is_none());
        assert!(journal.has_pending());

        journal.retry.resume();
        assert!(Arc::ptr_eq(&first, &journal.next().unwrap()));
        journal.committed();
        let next = journal.next().unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].listened_ms, 800);
        journal.committed();
        assert!(!journal.has_pending());
    }

    #[test]
    fn statistics_permanent_error_suspends_without_discarding_the_batch() {
        let mut journal = StatisticsJournal::default();
        journal.push(&[checkpoint(100)]);
        let first = journal.next().unwrap();
        assert_eq!(journal.retry.failed(&StoreError::InvalidData), None);
        assert!(journal.next().is_none());
        assert!(journal.has_pending());
        journal.retry.resume();
        assert!(Arc::ptr_eq(&first, &journal.next().unwrap()));
    }

    #[test]
    fn suspended_start_batch_waits_for_retry_without_blocking_a_journal_removal() {
        let mut journal = Journal::default();
        journal.writes.push_back(Write::Track(Arc::from([])));
        journal.writes.push_back(Write::RemoveTrack(5));
        let busy = StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_LOCKED),
            None,
        ));
        for delay in LISTENING_RETRY_DELAYS {
            assert_eq!(journal.start_retry.failed(&busy), Some(delay));
            assert_eq!(journal.ready_write(), Some(0));
        }
        assert_eq!(journal.start_retry.failed(&busy), None);
        assert!(journal.is_writing());
        assert_eq!(journal.ready_write(), Some(1));
        assert!(matches!(
            journal.writes.remove(1),
            Some(Write::RemoveTrack(5))
        ));
        assert_eq!(journal.ready_write(), None);
        journal.start_retry.resume();
        assert_eq!(journal.ready_write(), Some(0));
    }
}
