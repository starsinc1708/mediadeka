use std::{
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::Duration,
};

use gpui::{Context, Pixels, Task, Window};

use crate::{
    music::{
        likes::LikeIdentity,
        recommendations::daily::{self, DailyMix, Key, Space},
    },
    storage::Store,
};

use super::{Job, MainView, Started};
use super::super::{HomeMode, Page};

#[derive(Default)]
pub(super) struct DailyUi {
    visible: Option<(Key, DailyMix)>,
    deferred: Option<(Key, DailyMix)>,
    request: Option<(Key, i64, Job)>,
    attempted: Option<(Key, i64)>,
    play: Option<Job>,
    rollover: Option<Task<()>>,
    notice: Option<(Key, i64, &'static str)>,
}

impl DailyUi {
    pub(super) fn suspend(&mut self) {
        self.request = None;
        self.play = None;
        self.rollover = None;
        self.attempted = None;
    }
}

impl MainView {
    fn daily_mix_key(&self) -> Option<Key> {
        if self.music_page() != Page::Home || !self.playlist.local.iter().any(|playlist| playlist.has_files) {
            return None;
        }
        if !self.state.home_view().is_some_and(|(home, _)| self.home_mode(home) == HomeMode::ForYou) {
            return None;
        }
        let space = if self.home.space.is_local() {
            Space::Local
        } else if self.home.space.is_all() {
            Space::All
        } else {
            return None;
        };
        Some(Key { space, mode: self.home.mix.mode })
    }

    pub(in crate::ui::home) fn home_daily_mix(&self, _: &Context<Self>) -> Option<&DailyMix> {
        let key = self.daily_mix_key()?;
        self.home.mix.daily.visible.as_ref()
            .filter(|(visible, _)| *visible == key)
            .map(|(_, mix)| mix)
    }

    pub(in crate::ui::home) fn home_daily_mix_stale(&self, cx: &Context<Self>) -> bool {
        self.home_daily_mix(cx).is_some_and(|mix| mix.day != daily::today())
    }

    pub(in crate::ui::home) fn home_daily_mix_loading(&self, _: &Context<Self>) -> bool {
        self.daily_mix_key().is_some_and(|key| {
            let daily = &self.home.mix.daily;
            daily.request.as_ref().is_some_and(|(pending, _, _)| *pending == key) || daily.play.is_some()
        })
    }

    pub(in crate::ui::home) fn home_daily_mix_notice(&self, _: &Context<Self>) -> Option<&'static str> {
        let key = self.daily_mix_key()?;
        let (notice_key, day, label) = self.home.mix.daily.notice?;
        (key == notice_key && day == daily::today()).then(|| crate::localization::text(label))
    }

    pub(in crate::ui) fn sync_home_daily_mix(&mut self, cx: &mut Context<Self>) {
        self.request_home_daily_mix(false, cx);
    }

    pub(in crate::ui::home) fn refresh_home_daily_mix(&mut self, cx: &mut Context<Self>) {
        self.request_home_daily_mix(true, cx);
    }

    pub(in crate::ui) fn publish_deferred_home_daily_mix(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.daily_mix_key() else { return };
        if self.home.mix.daily.deferred.as_ref().is_some_and(|(pending, _)| *pending == key) {
            self.home.mix.daily.visible = self.home.mix.daily.deferred.take();
            cx.notify();
        }
    }

    fn request_home_daily_mix(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(key) = self.daily_mix_key() else {
            self.home.mix.daily.suspend();
            return;
        };
        let day = daily::today();
        let state = &mut self.home.mix.daily;
        if !force && (state.attempted == Some((key, day))
            || state.request.as_ref().is_some_and(|(pending, at, _)| *pending == key && *at == day))
        {
            return;
        }
        state.attempted = None;
        state.request = None;
        state.notice = None;
        if state.deferred.as_ref().is_some_and(|(pending, _)| *pending != key) {
            state.deferred = None;
        }
        if state.rollover.is_none() {
            let delay = 86_400 - chrono::Utc::now().timestamp().rem_euclid(86_400);
            state.rollover = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(Duration::from_secs(delay as u64)).await;
                let _ = view.update(cx, |view, cx| {
                    view.home.mix.daily.rollover = None;
                    view.sync_home_daily_mix(cx);
                });
            }));
        }
        let requested_at = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default().max(0) as u64;
        let cancelled = Arc::new(AtomicBool::new(false));
        let running = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            if !force {
                let read = running.clone();
                let cached = crate::runtime::disk().spawn(move || {
                    daily::load(&Store::open_default()?, key, day, &read)
                }).await;
                match cached {
                    Ok(Some(mix)) => {
                        let ready = mix.day == day;
                        let _ = view.update(cx, |view, cx| {
                            if !running.load(Ordering::Acquire) && view.daily_mix_key() == Some(key) {
                                view.accept_daily_mix(key, mix, cx);
                                if ready {
                                    view.finish_daily_mix(key, day, None, cx);
                                }
                            }
                        });
                        if ready { return; }
                    }
                    Ok(None) | Err(_) => {}
                }
            }
            if running.load(Ordering::Acquire) { return; }
            let work = running.clone();
            let generated = crate::runtime::disk().spawn(move || {
                daily::generate(&Store::open_default()?, key, day, requested_at, &work)
            }).await;
            let _ = view.update(cx, |view, cx| {
                if running.load(Ordering::Acquire) || view.daily_mix_key() != Some(key) {
                    return;
                }
                if daily::today() != day {
                    view.home.mix.daily.request = None;
                    view.sync_home_daily_mix(cx);
                    return;
                }
                let notice = match generated {
                    Ok(Some(mix)) => {
                        view.accept_daily_mix(key, mix, cx);
                        None
                    }
                    Ok(None) => Some("home.daily-mix-empty"),
                    Err(error) => {
                        eprintln!("Не удалось обновить ежедневный микс Mediadeka: {error}");
                        Some("home.daily-mix-error")
                    }
                };
                view.finish_daily_mix(key, day, notice, cx);
            });
        });
        state.request = Some((key, day, Job { cancelled, _task: task }));
        cx.notify();
    }

    fn accept_daily_mix(&mut self, key: Key, mix: DailyMix, cx: &mut Context<Self>) {
        let state = &mut self.home.mix.daily;
        let has_visible_mix = state.visible.as_ref().is_some_and(|(visible, _)| *visible == key);
        if has_visible_mix && self.scroll.offset().y < Pixels::ZERO {
            state.deferred = Some((key, mix));
        } else {
            state.visible = Some((key, mix));
            state.deferred = None;
        }
        cx.notify();
    }

    fn finish_daily_mix(&mut self, key: Key, day: i64, notice: Option<&'static str>, cx: &mut Context<Self>) {
        let state = &mut self.home.mix.daily;
        state.attempted = Some((key, day));
        state.request = None;
        state.notice = notice.map(|message| (key, day, message));
        cx.notify();
    }

    pub(in crate::ui::home) fn play_home_daily_mix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.daily_mix_key() else { return };
        let Some(mix) = self.home_daily_mix(cx) else { return };
        let (day, generated_at) = (mix.day, mix.generated_at);
        let tracks = mix.tracks.clone();
        let route = self.workspace.routes.selection().0;
        let queue = self.player.read(cx).snapshot().queue_revision;
        let cancelled = Arc::new(AtomicBool::new(false));
        let running = cancelled.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let check = running.clone();
            let result = crate::runtime::disk().spawn(move || {
                daily::available_tracks(&Store::open_default()?, tracks, &check)
            }).await;
            let _ = view.update_in(cx, |view, window, cx| {
                if running.load(Ordering::Acquire) {
                    return;
                }
                view.home.mix.daily.play = None;
                if view.workspace.routes.selection().0 != route
                    || view.daily_mix_key() != Some(key)
                    || view.player.read(cx).snapshot().queue_revision != queue
                    || view.home_daily_mix(cx).is_none_or(|mix| (mix.day, mix.generated_at) != (day, generated_at))
                {
                    cx.notify();
                    return;
                }
                let tracks = match result {
                    Ok(tracks) if !tracks.is_empty() => tracks,
                    other => {
                        let unavailable = other.is_ok();
                        if unavailable {
                            view.home.mix.daily.visible = None;
                        }
                        let message = if unavailable {
                            "home.daily-mix-empty"
                        } else {
                            "home.daily-mix-error"
                        };
                        view.home.mix.daily.notice = Some((key, daily::today(), message));
                        cx.notify();
                        return;
                    }
                };
                let mut entries = Vec::with_capacity(tracks.len());
                let mut reasons = Vec::with_capacity(tracks.len());
                for track in tracks {
                    if let Some(id) = LikeIdentity::from_track(&track.entry.playlist, &track.entry.track) {
                        reasons.push((id, track.reasons));
                    }
                    entries.push(track.entry);
                }
                let before = view.player.read(cx).queue_replacement_revision();
                view.play_home_mix(
                    Started { entries, reasons, unavailable: Vec::new(), wave: None },
                    Some(key.mode),
                    false,
                    window,
                    cx,
                );
                let revision = view.player.read(cx).queue_replacement_revision();
                if revision != before {
                    view.home.mix.save.name_candidate(revision, crate::tr!("home.daily-mix-title"));
                }
                view.recommendation_player_changed(cx);
                cx.notify();
            });
        });
        self.home.mix.daily.play = Some(Job { cancelled, _task: task });
        cx.notify();
    }
}
