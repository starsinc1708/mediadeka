use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Window};

use crate::{
    music::{
        ObjectKind, ScopedPage,
        recommendations::radio::{self, Seed},
    },
    playback::QueueEntry,
    storage::{PanelTab, Store},
    ui::MainView,
};

use super::{Job, Start, ranked_entries, unavailable_notice};

impl MainView {
    pub(in crate::ui) fn recommendation_options(
        &self,
    ) -> (
        crate::music::recommendations::Mode,
        crate::music::recommendations::wave::Access,
    ) {
        (self.home.mix.mode, self.home.mix.access())
    }

    pub(in crate::ui) fn can_start_track_radio(&self, entry: &QueueEntry) -> bool {
        entry.is_playable() && self.has_radio_connections()
    }

    pub(in crate::ui) fn can_start_artist_radio(&self, data: &ScopedPage) -> bool {
        data.page.reference.kind == ObjectKind::Artist && self.has_radio_connections()
    }

    pub(in crate::ui) fn can_start_collection_radio(&self, data: &ScopedPage) -> bool {
        radio::has_collection_radio(data)
            && self.state.home_view().is_some_and(|(home, _)| {
                home.accounts.iter().any(|account| {
                    account.provider == data.page.reference.provider
                        && data.profile.as_deref() == Some(account.profile.id.as_str())
                })
            })
    }

    pub(in crate::ui) fn has_radio_connections(&self) -> bool {
        self.state.home_view().is_some_and(|(home, _)| {
            home.accounts
                .iter()
                .any(|account| radio::has_track_radio(account.provider))
        })
    }

    pub(in crate::ui) fn start_track_radio(
        &mut self,
        entry: QueueEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_start_track_radio(&entry) {
            self.start_contextual_radio(Seed::Track(Box::new(entry)), None, window, cx);
        }
    }

    pub(in crate::ui) fn start_artist_radio(
        &mut self,
        data: ScopedPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_start_artist_radio(&data) {
            self.start_contextual_radio(Seed::Artist(data), None, window, cx);
        }
    }

    pub(in crate::ui) fn start_collection_radio(
        &mut self,
        data: ScopedPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_start_collection_radio(&data) {
            self.start_contextual_radio(Seed::Collection(data), None, window, cx);
        }
    }

    pub(in crate::ui) fn start_library_track_radio(
        &mut self,
        entry: QueueEntry,
        provider: crate::providers::ProviderId,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.player.read(cx).queue_playback_revision();
        let cancelled = Arc::new(AtomicBool::new(false));
        let active = cancelled.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let ready =
                        radio::track_source_available(&Store::open_default()?, &entry, provider)?;
                    Ok::<_, crate::storage::StoreError>((entry, ready))
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if active.load(Ordering::Relaxed) {
                    return;
                }
                view.home.mix.starting = None;
                if view.player.read(cx).queue_playback_revision() != revision {
                    cx.notify();
                    return;
                }
                if let Ok((entry, true)) = result {
                    view.start_contextual_radio(
                        Seed::Track(Box::new(entry)),
                        Some(provider),
                        window,
                        cx,
                    );
                } else {
                    view.player.update(cx, |bar, cx| {
                        bar.show_notice(
                            crate::trf!(
                                "home.radio-track-missing",
                                provider = provider.display_name()
                            ),
                            cx,
                        );
                    });
                }
            });
        });
        self.home.mix.pending_radio_queue = None;
        self.home.mix.radio_notice = None;
        self.home.mix.starting = Some((
            Start::Radio,
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }

    fn start_contextual_radio(
        &mut self,
        seed: Seed,
        provider: Option<crate::providers::ProviderId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.home.mix.starting = None;
        self.home.mix.wave.cancel_refill();
        if let Seed::Track(entry) = &seed {
            self.ensure_playlist_favorites(&entry.playlist, cx);
            self.player.update(cx, |bar, cx| {
                bar.command(cx, |playback| playback.play(vec![(**entry).clone()], 0));
            });
            self.home.mix.wave.begin(None, 0);
            self.home
                .mix
                .wave
                .mark_queue(self.player.read(cx).queue_replacement_revision());
        }
        let focus_queue = !crate::ui::panel::inline(window);
        self.open_panel(PanelTab::Queue, focus_queue, window, cx);
        let player = self.player.read(cx);
        let queue = player.queue_replacement_revision();
        let revision = player.queue_revision();
        let queued = player.entries().cloned().collect::<Vec<_>>();
        let track = matches!(seed, Seed::Track(_));
        let access = self.home.mix.access();
        let mode = self.home.mix.mode;
        let cancelled = Arc::new(AtomicBool::new(false));
        let work = cancelled.clone();
        let applying = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    let store = Store::open_default()?;
                    let queued = if track { queued.as_slice() } else { &[] };
                    let mut batch = match provider {
                        Some(provider) => {
                            radio::start_on(&store, &seed, provider, mode, access, queued, &work)?
                        }
                        None => radio::start(&store, &seed, mode, access, queued, &work)?,
                    };
                    let picks = batch.take_initial_picks();
                    Ok::<_, crate::storage::StoreError>((batch, picks))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if applying.load(Ordering::Relaxed) {
                    return;
                }
                view.home.mix.starting = None;
                view.home.mix.pending_radio_queue = None;
                let player = view.player.read(cx);
                let current_revision = player.queue_revision();
                if player.queue_replacement_revision() != queue
                    || (!track && current_revision != revision)
                {
                    view.home.mix.radio_notice = None;
                } else {
                    match result {
                        Ok((batch, draft)) => {
                            let picks = if track && current_revision != revision {
                                batch.picks(&player.entries().cloned().collect::<Vec<_>>())
                            } else {
                                draft
                            };
                            let (entries, reasons) = ranked_entries(picks);
                            if entries.is_empty() {
                                view.home.mix.radio_notice =
                                    Some(crate::tr!("home.radio-empty").into());
                            } else {
                                view.player.update(cx, |bar, cx| {
                                    bar.command(cx, |playback| {
                                        if track {
                                            playback.append_continuation(entries);
                                        } else {
                                            playback.play(entries, 0);
                                        }
                                    });
                                });
                                let player = view.player.read(cx);
                                if player.queue_revision() != current_revision {
                                    let queue = player.queue_replacement_revision();
                                    view.home.mix.radio_notice =
                                        unavailable_notice(&batch.unavailable);
                                    view.home.mix.reasons =
                                        (!reasons.is_empty()).then_some((queue, reasons));
                                    view.home
                                        .mix
                                        .wave
                                        .begin(Some((Start::Radio, batch.feed)), queue);
                                } else {
                                    view.home.mix.radio_notice = None;
                                }
                            }
                        }
                        Err(error) => {
                            eprintln!("Не удалось открыть радио Mediadeka: {error}");
                            view.home.mix.radio_notice =
                                Some(crate::tr!("home.radio-failed").into());
                        }
                    }
                }
                view.recommendation_player_changed(cx);
                view.autoplay_player_changed(cx);
                cx.notify();
            });
        });
        self.home.mix.radio_notice = Some(crate::tr!("home.radio-loading").into());
        self.home.mix.pending_radio_queue = Some(queue);
        self.home.mix.starting = Some((
            Start::Radio,
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }
}
