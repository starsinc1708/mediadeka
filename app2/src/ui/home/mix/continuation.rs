use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::Context;

use crate::{
    music::recommendations::{Mode, wave},
    storage::Store,
    ui::MainView,
};

use super::{Job, Start, ranked_entries, unavailable_notice};

#[derive(Default)]
pub(super) struct WaveUi {
    active: Option<Active>,
    managed_queue: Option<u64>,
    refill: Option<Job>,
}

struct Active {
    feed: wave::Feed,
    kind: Start,
    queue: u64,
}

impl WaveUi {
    pub(super) fn begin(&mut self, feed: Option<(Start, wave::Feed)>, queue: u64) {
        self.cancel_refill();
        if feed.is_some() {
            self.mark_queue(queue);
        }
        self.active = feed.map(|(kind, feed)| Active { feed, kind, queue });
    }

    pub(super) fn mark_queue(&mut self, queue: u64) {
        self.managed_queue = Some(queue);
    }

    pub(super) fn cancel_refill(&mut self) {
        self.refill = None;
    }

    fn refill_due(&mut self, position: Option<usize>, queue_len: usize) -> bool {
        if wave::should_refill(position, queue_len) {
            return true;
        }
        self.cancel_refill();
        false
    }

    pub(super) fn update_preferences(&mut self, mode: Mode, balance: wave::DiscoveryBalance) {
        if let Some(active) = &mut self.active {
            active.feed.update_preferences(mode, balance);
        }
    }
}

fn refill_can_start(pending: Option<Start>, replacing_radio: bool) -> bool {
    pending.is_none() || (pending == Some(Start::Radio) && replacing_radio)
}

impl MainView {
    pub(super) fn local_wave_running(&self) -> bool {
        self.home
            .mix
            .wave
            .active
            .as_ref()
            .is_some_and(|active| active.kind == Start::Wave && active.feed.is_local())
    }

    pub(super) fn set_recommendation_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.home.mix.mode == mode || self.home.mix.starting.is_some() {
            return;
        }
        self.home.mix.mode = mode;
        let mix = &mut self.home.mix;
        mix.wave
            .update_preferences(mode, mix.local_wave_balance.value);
        self.sync_home_daily_mix(cx);
        cx.notify();
    }

    pub(in crate::ui) fn recommendation_manages_queue(&self, queue: u64) -> bool {
        self.home.mix.wave.managed_queue == Some(queue)
            || self.contextual_radio_running()
            || self.recommendation_wave_running()
    }

    pub(in crate::ui) fn recommendation_wave_running(&self) -> bool {
        self.recommendation_running(Start::Wave)
    }

    pub(in crate::ui) fn contextual_radio_running(&self) -> bool {
        self.recommendation_running(Start::Radio)
    }

    fn recommendation_running(&self, expected: Start) -> bool {
        let mix = &self.home.mix;
        mix.wave
            .active
            .as_ref()
            .is_some_and(|active| active.kind == expected)
            || mix
                .starting
                .as_ref()
                .is_some_and(|(kind, _)| *kind == expected)
    }

    pub(super) fn stop_recommendation_wave(&mut self, cx: &mut Context<Self>) {
        self.stop_recommendation_feed(Start::Wave);
        self.home.mix.notice = Some(crate::tr!("home.wave-stopped").into());
        cx.notify();
    }

    pub(super) fn stop_contextual_radio(&mut self, cx: &mut Context<Self>) {
        let mix = &mut self.home.mix;
        if mix.pending_radio_queue.is_some()
            && mix
                .starting
                .as_ref()
                .is_some_and(|(kind, _)| *kind == Start::Radio)
        {
            let active_radio = mix
                .wave
                .active
                .as_ref()
                .is_some_and(|active| active.kind == Start::Radio);
            mix.pending_radio_queue = None;
            mix.starting = None;
            mix.radio_notice = (!active_radio).then(|| crate::tr!("home.radio-stopped").into());
            self.recommendation_player_changed(cx);
            self.autoplay_player_changed(cx);
            cx.notify();
            return;
        }
        self.stop_recommendation_feed(Start::Radio);
        self.home.mix.radio_notice = Some(crate::tr!("home.radio-stopped").into());
        cx.notify();
    }

    fn stop_recommendation_feed(&mut self, expected: Start) {
        let mix = &mut self.home.mix;
        if mix
            .starting
            .as_ref()
            .is_some_and(|(kind, _)| *kind == expected)
        {
            mix.starting = None;
            if expected == Start::Radio {
                mix.pending_radio_queue = None;
            }
        }
        if mix
            .wave
            .active
            .as_ref()
            .is_some_and(|active| active.kind == expected)
        {
            mix.wave.begin(None, 0);
        }
    }

    pub(in crate::ui) fn recommendation_player_changed(&mut self, cx: &mut Context<Self>) {
        let mix = &mut self.home.mix;
        let player = self.player.read(cx);
        let queue = player.queue_replacement_revision();
        if mix
            .wave
            .managed_queue
            .is_some_and(|managed| managed != queue)
        {
            mix.wave.managed_queue = None;
            if mix.pending_radio_queue != Some(queue) {
                mix.radio_notice = None;
            }
        }
        if mix
            .pending_radio_queue
            .is_some_and(|pending| pending != queue)
        {
            mix.pending_radio_queue = None;
            mix.starting = None;
            mix.radio_notice = None;
        }
        let due = mix
            .wave
            .refill_due(player.current_index(), player.queue_len());
        let replacing = mix.pending_radio_queue == Some(queue);
        let Some(active) = &mix.wave.active else {
            return;
        };
        if queue != active.queue {
            mix.radio_notice = None;
            mix.wave.begin(None, 0);
            return;
        }
        if !due
            || mix.wave.refill.is_some()
            || !refill_can_start(mix.starting.as_ref().map(|(kind, _)| *kind), replacing)
            || mix.feedback.is_saving()
        {
            return;
        }
        let feed = active.feed.clone();
        let local = feed.is_local();
        let kind = active.kind;
        let queue = active.queue;
        let previous = player.snapshot().queue_revision;
        let queued = player.entries().cloned().collect::<Vec<_>>();
        let cancelled = Arc::new(AtomicBool::new(false));
        let work = cancelled.clone();
        let applying = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let batch = crate::runtime::network()
                .spawn(move || {
                    let mut batch = feed.refill(&Store::open_default()?, &queued, &work)?;
                    let picks = batch.take_initial_picks();
                    Ok::<_, crate::storage::StoreError>((batch, picks))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if applying.load(Ordering::Relaxed) {
                    return;
                }
                let player = view.player.read(cx);
                if player.queue_replacement_revision() != queue {
                    view.home.mix.wave.begin(None, 0);
                    cx.notify();
                    return;
                }
                if !view
                    .home
                    .mix
                    .wave
                    .refill_due(player.current_index(), player.queue_len())
                {
                    return;
                }
                match batch {
                    Ok((mut batch, draft)) => {
                        let changed = batch.update_preferences(
                            view.home.mix.mode,
                            view.home.mix.local_wave_balance.value,
                        );
                        let picks = if player.snapshot().queue_revision == previous && !changed {
                            draft
                        } else {
                            batch.picks(&player.entries().cloned().collect::<Vec<_>>())
                        };
                        let (entries, reasons) = ranked_entries(picks);
                        let replacing = view.home.mix.pending_radio_queue == Some(queue);
                        let notice = if kind == Start::Radio {
                            &mut view.home.mix.radio_notice
                        } else {
                            &mut view.home.mix.notice
                        };
                        if !replacing || kind != Start::Radio {
                            *notice = if entries.is_empty() {
                                Some(
                                    if kind == Start::Radio {
                                        crate::tr!("home.radio-no-new")
                                    } else if local {
                                        crate::tr!("home.wave-local-no-new")
                                    } else {
                                        crate::tr!("home.wave-no-new")
                                    }
                                    .into(),
                                )
                            } else {
                                unavailable_notice(&batch.unavailable)
                            };
                        }
                        if entries.is_empty() {
                            view.home.mix.wave.begin(None, 0);
                        } else {
                            view.home.mix.wave.begin(Some((kind, batch.feed)), queue);
                            let reason_snapshot = view
                                .home
                                .mix
                                .reasons
                                .get_or_insert_with(|| (queue, Vec::new()));
                            if reason_snapshot.0 != queue {
                                *reason_snapshot = (queue, Vec::new());
                            }
                            reason_snapshot.1.extend(reasons);
                            view.player.update(cx, |bar, cx| {
                                bar.command(cx, |playback| playback.append_continuation(entries));
                            });
                        }
                    }
                    Err(error) => {
                        eprintln!("Не удалось пополнить рекомендации Mediadeka: {error}");
                        view.home.mix.wave.begin(None, 0);
                        if kind == Start::Radio {
                            if view.home.mix.pending_radio_queue != Some(queue) {
                                view.home.mix.radio_notice =
                                    Some(crate::tr!("home.radio-replenish-failed").into());
                            }
                        } else {
                            view.home.mix.notice = Some(
                                if local {
                                    crate::tr!("home.wave-local-replenish-failed")
                                } else {
                                    crate::tr!("home.wave-replenish-failed")
                                }
                                .into(),
                            );
                        }
                    }
                }
                cx.notify();
            });
        });
        mix.wave.refill = Some(Job {
            cancelled,
            _task: task,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_station_can_refill_while_its_replacement_is_pending() {
        assert!(refill_can_start(None, false));
        assert!(refill_can_start(Some(Start::Radio), true));
        assert!(!refill_can_start(Some(Start::Radio), false));
        assert!(!refill_can_start(Some(Start::Wave), true));
        assert!(!refill_can_start(Some(Start::Mix), false));
    }

    #[test]
    fn late_refill_preserves_feed_until_lookahead_is_needed_again() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let make_batch = || {
            wave::start_local(
                &store,
                wave::DiscoveryBalance::default(),
                wave::Access::Saved,
                &AtomicBool::new(false),
            )
            .unwrap()
        };
        let mut ui = WaveUi::default();
        ui.begin(Some((Start::Wave, make_batch().feed)), 9);
        let pending = |ui: &mut WaveUi| {
            let cancelled = Arc::new(AtomicBool::new(false));
            ui.refill = Some(Job {
                cancelled: cancelled.clone(),
                _task: gpui::Task::ready(()),
            });
            cancelled
        };

        assert!(ui.refill_due(Some(5), 10));
        let moved = pending(&mut ui);
        assert!(!ui.refill_due(Some(4), 10));
        assert!(moved.load(Ordering::Relaxed));
        assert!(ui.refill.is_none());
        assert_eq!(ui.active.as_ref().map(|active| active.queue), Some(9));

        assert!(ui.refill_due(Some(8), 10));
        let extended = pending(&mut ui);
        assert!(!ui.refill_due(Some(8), 14));
        assert!(extended.load(Ordering::Relaxed));
        assert_eq!(ui.managed_queue, Some(9));
        assert!(ui.active.is_some());

        let near_end = pending(&mut ui);
        assert!(ui.refill_due(Some(9), 14));
        assert!(!near_end.load(Ordering::Relaxed));
        let mut batch = ui
            .active
            .as_ref()
            .unwrap()
            .feed
            .clone()
            .refill(&store, &[], &near_end)
            .unwrap();
        assert!(batch.take_initial_entries().is_empty());
        ui.begin(None, 0);
        assert!(ui.active.is_none());
        assert_eq!(ui.managed_queue, Some(9));
        assert!(!ui.refill_due(None, 0));
        assert!(!ui.refill_due(Some(usize::MAX), 0));
    }
}
