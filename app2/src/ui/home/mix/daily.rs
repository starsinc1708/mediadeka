mod snapshots;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Pixels, Task, Window};

use crate::{
    music::{
        likes::LikeIdentity,
        recommendations::{
            Mode,
            daily::{self, Category, DailyMix, Key, Space},
        },
    },
    storage::Store,
};

use super::super::{HomeMode, Page};
use super::{Job, MainView, Started};
use snapshots::Snapshots;

#[derive(Default)]
pub(super) struct DailyUi {
    categories: [CategoryUi; 6],
    play: Option<(Category, Job)>,
    rollover: Option<Task<()>>,
}

#[derive(Default)]
struct CategoryUi {
    snapshots: Snapshots,
    request: Option<(MixRequest, Job)>,
    attempted: Option<(Key, i64)>,
    notice: Option<(Key, i64, &'static str)>,
}

#[derive(Clone, Copy)]
struct MixRequest {
    key: Key,
    day: i64,
    force: bool,
}

impl MixRequest {
    fn matches(self, key: Key, day: i64) -> bool {
        self.key == key && self.day == day
    }
}

fn preserve_refresh(request: Option<MixRequest>, key: Option<Key>, day: i64) -> bool {
    request.is_some_and(|request| request.force && key.is_some_and(|key| request.matches(key, day)))
}

fn play_validation_is_current(
    checked_day: i64,
    current_day: i64,
    snapshot: (i64, u64),
    visible_snapshot: Option<(i64, u64)>,
) -> bool {
    checked_day == current_day && visible_snapshot == Some(snapshot)
}

impl DailyUi {
    pub(super) fn suspend(&mut self) {
        for state in &mut self.categories {
            state.request = None;
            state.attempted = None;
        }
        self.play = None;
        self.rollover = None;
    }

    fn keep_recent_additions_only(&mut self) {
        for category in Category::ALL
            .into_iter()
            .filter(|category| *category != Category::RecentlyAdded)
        {
            self.categories[category.index()] = CategoryUi::default();
        }
        if self
            .play
            .as_ref()
            .is_some_and(|(category, _)| *category != Category::RecentlyAdded)
        {
            self.play = None;
        }
    }
}

fn category_label(category: Category, kind: DailyLabel) -> &'static str {
    match (category, kind) {
        (Category::Daily, DailyLabel::Title) => "home.daily-mix-title",
        (Category::Daily, DailyLabel::Empty) => "home.daily-mix-empty",
        (Category::Daily, DailyLabel::Error) => "home.daily-mix-error",
        (Category::RecentlyAdded, DailyLabel::Title) => "home.recent-mix-title",
        (Category::RecentlyAdded, DailyLabel::Empty) => "home.recent-mix-empty",
        (Category::RecentlyAdded, DailyLabel::Error) => "home.recent-mix-error",
        (Category::OnRepeat, DailyLabel::Title) => "home.repeat-mix-title",
        (Category::OnRepeat, DailyLabel::Empty) => "home.repeat-mix-empty",
        (Category::OnRepeat, DailyLabel::Error) => "home.repeat-mix-error",
        (Category::ForgottenFavorites, DailyLabel::Title) => "home.forgotten-mix-title",
        (Category::ForgottenFavorites, DailyLabel::Empty) => "home.forgotten-mix-empty",
        (Category::ForgottenFavorites, DailyLabel::Error) => "home.forgotten-mix-error",
        (Category::FavoriteArtists, DailyLabel::Title) => "home.artists-mix-title",
        (Category::FavoriteArtists, DailyLabel::Empty) => "home.artists-mix-empty",
        (Category::FavoriteArtists, DailyLabel::Error) => "home.artists-mix-error",
        (Category::WeeklyDiscoveries, DailyLabel::Title) => "home.weekly-mix-title",
        (Category::WeeklyDiscoveries, DailyLabel::Empty) => "home.weekly-mix-empty",
        (Category::WeeklyDiscoveries, DailyLabel::Error) => "home.weekly-mix-error",
    }
}

enum DailyLabel {
    Title,
    Empty,
    Error,
}

impl MainView {
    fn daily_mix_key(&self, category: Category) -> Option<Key> {
        let permitted = self.home_personalization_enabled()
            || (category == Category::RecentlyAdded && self.home_personalization_known_off());
        if !permitted
            || self.music_page() != Page::Home
            || !self
                .playlist
                .local
                .iter()
                .any(|playlist| playlist.has_files)
        {
            return None;
        }
        if !self.state.home_view().is_some_and(|(home, _)| {
            let mode = self.home_mode(home);
            mode == HomeMode::ForYou || self.home.space.is_all() && mode == HomeMode::Overview
        }) {
            return None;
        }
        let space = if self.home.space.is_local() {
            Space::Local
        } else if self.home.space.is_all() {
            Space::All
        } else {
            return None;
        };
        let mode = if category == Category::Daily {
            self.home.mix.mode
        } else {
            Mode::Familiar
        };
        Some(Key {
            category,
            space,
            mode,
        })
    }

    pub(in crate::ui::home) fn home_personal_mix(
        &self,
        category: Category,
        _: &Context<Self>,
    ) -> Option<&DailyMix> {
        let key = self.daily_mix_key(category)?;
        self.home.mix.daily.categories[category.index()]
            .snapshots
            .visible(key, category.today())
    }

    pub(in crate::ui::home) fn home_personal_mix_stale(
        &self,
        category: Category,
        cx: &Context<Self>,
    ) -> bool {
        self.home_personal_mix(category, cx)
            .is_some_and(|mix| mix.day != category.today())
    }

    pub(in crate::ui::home) fn home_personal_mix_loading(
        &self,
        category: Category,
        _: &Context<Self>,
    ) -> bool {
        self.daily_mix_key(category).is_some_and(|key| {
            let daily = &self.home.mix.daily;
            daily.categories[category.index()]
                .request
                .as_ref()
                .is_some_and(|(pending, _)| pending.matches(key, category.today()))
                || daily
                    .play
                    .as_ref()
                    .is_some_and(|(playing, _)| *playing == category)
        })
    }

    pub(in crate::ui::home) fn home_personal_mix_notice(
        &self,
        category: Category,
        _: &Context<Self>,
    ) -> Option<&'static str> {
        let key = self.daily_mix_key(category)?;
        let (notice_key, day, label) = self.home.mix.daily.categories[category.index()].notice?;
        (key == notice_key && day == category.today()).then(|| crate::localization::text(label))
    }

    pub(in crate::ui) fn sync_home_daily_mix(&mut self, cx: &mut Context<Self>) {
        if !self.home_personalization_enabled() {
            self.home.mix.daily.keep_recent_additions_only();
            if self.daily_mix_key(Category::RecentlyAdded).is_some() {
                self.request_home_daily_mix(Category::RecentlyAdded, false, cx);
            } else {
                self.home.mix.daily.suspend();
            }
            return;
        }
        if self.daily_mix_key(Category::Daily).is_none() {
            self.home.mix.daily.suspend();
            return;
        }
        self.ensure_mix_rollover(cx);
        for category in Category::ALL {
            self.request_home_daily_mix(category, false, cx);
        }
    }

    fn ensure_mix_rollover(&mut self, cx: &mut Context<Self>) {
        if self.home.mix.daily.rollover.is_some() {
            return;
        }
        let delay = Category::next_day_delay();
        self.home.mix.daily.rollover = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update(cx, |view, cx| {
                view.home.mix.daily.rollover = None;
                view.sync_home_daily_mix(cx);
            });
        }));
    }

    pub(in crate::ui::home) fn refresh_home_personal_mix(
        &mut self,
        category: Category,
        cx: &mut Context<Self>,
    ) {
        self.request_home_daily_mix(category, true, cx);
    }

    pub(super) fn daily_local_recommendation_hidden(
        &mut self,
        identity: &LikeIdentity,
        cx: &mut Context<Self>,
    ) {
        if identity.provider.is_some() || identity.profile.is_some() {
            return;
        }
        let key = self.daily_mix_key(Category::Daily);
        let daily = &mut self.home.mix.daily;
        let state = &mut daily.categories[Category::Daily.index()];
        state.snapshots.remove_hidden_local_recording(&identity.id);
        let interrupted = state.request.take().map(|(request, _)| request);
        let today = Category::Daily.today();
        let needs_reload = key.is_some_and(|key| state.snapshots.visible(key, today).is_none());
        if daily
            .play
            .as_ref()
            .is_some_and(|(category, _)| *category == Category::Daily)
        {
            daily.play = None;
        }
        if interrupted.is_some() || needs_reload {
            state.attempted = None;
            self.request_home_daily_mix(
                Category::Daily,
                preserve_refresh(interrupted, key, today),
                cx,
            );
        }
    }

    pub(in crate::ui) fn publish_deferred_home_daily_mix(&mut self, cx: &mut Context<Self>) {
        for category in Category::ALL {
            let Some(key) = self.daily_mix_key(category) else {
                continue;
            };
            let state = &mut self.home.mix.daily.categories[category.index()];
            if state.snapshots.publish(key, category.today()) {
                cx.notify();
            }
        }
    }

    fn request_home_daily_mix(&mut self, category: Category, force: bool, cx: &mut Context<Self>) {
        let Some(key) = self.daily_mix_key(category) else {
            return;
        };
        self.ensure_mix_rollover(cx);
        let day = category.today();
        let state = &mut self.home.mix.daily.categories[category.index()];
        if !force
            && (state.attempted == Some((key, day))
                || state
                    .request
                    .as_ref()
                    .is_some_and(|(request, _)| request.matches(key, day)))
        {
            return;
        }
        state.attempted = None;
        state.request = None;
        state.notice = None;
        let requested_at = chrono::Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or_default()
            .max(0) as u64;
        let cancelled = Arc::new(AtomicBool::new(false));
        let running = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            if !force {
                let read = running.clone();
                let cached = crate::runtime::disk()
                    .spawn(move || daily::load(&Store::open_default()?, key, day, &read))
                    .await;
                if let Ok(Some(mix)) = cached {
                    let ready = mix.day == day;
                    let _ = view.update(cx, |view, cx| {
                        if !running.load(Ordering::Acquire)
                            && view.daily_mix_key(category) == Some(key)
                        {
                            if category.today() != day {
                                view.home.mix.daily.categories[category.index()].request = None;
                                view.sync_home_daily_mix(cx);
                                return;
                            }
                            view.accept_daily_mix(key, mix, cx);
                            if ready {
                                view.finish_daily_mix(key, day, None, cx);
                            }
                        }
                    });
                    if ready {
                        return;
                    }
                }
            }
            if running.load(Ordering::Acquire) {
                return;
            }
            let work = running.clone();
            let generated = crate::runtime::disk()
                .spawn(move || {
                    daily::generate(
                        &Store::open_default()?,
                        key,
                        day,
                        requested_at,
                        force,
                        &work,
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if running.load(Ordering::Acquire) || view.daily_mix_key(category) != Some(key) {
                    return;
                }
                if category.today() != day {
                    view.home.mix.daily.categories[category.index()].request = None;
                    view.sync_home_daily_mix(cx);
                    return;
                }
                let notice = match generated {
                    Ok(Some(mix)) => {
                        view.accept_daily_mix(key, mix, cx);
                        None
                    }
                    Ok(None) => {
                        if category != Category::Daily {
                            let state = &mut view.home.mix.daily.categories[category.index()];
                            state.snapshots.clear(key);
                        }
                        Some(category_label(category, DailyLabel::Empty))
                    }
                    Err(error) => {
                        eprintln!("Не удалось обновить локальную подборку Mediadeka: {error}");
                        Some(category_label(category, DailyLabel::Error))
                    }
                };
                view.finish_daily_mix(key, day, notice, cx);
            });
        });
        self.home.mix.daily.categories[category.index()].request = Some((
            MixRequest { key, day, force },
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }

    fn accept_daily_mix(&mut self, key: Key, mix: DailyMix, cx: &mut Context<Self>) {
        let state = &mut self.home.mix.daily.categories[key.category.index()];
        state
            .snapshots
            .accept(key, mix, self.scroll.offset().y < Pixels::ZERO);
        cx.notify();
    }

    fn finish_daily_mix(
        &mut self,
        key: Key,
        day: i64,
        notice: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.home.mix.daily.categories[key.category.index()];
        state.attempted = Some((key, day));
        state.request = None;
        state.notice = notice.map(|message| (key, day, message));
        cx.notify();
    }

    pub(in crate::ui::home) fn play_home_personal_mix(
        &mut self,
        category: Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.daily_mix_key(category) else {
            return;
        };
        let Some(mix) = self.home_personal_mix(category, cx) else {
            return;
        };
        if category == Category::Daily && self.home.mix.feedback.local_hide_pending() {
            return;
        }
        let (day, generated_at) = (mix.day, mix.generated_at);
        let tracks = mix.tracks.clone();
        let route = self.workspace.routes.selection().0;
        let queue = self.player.read(cx).snapshot().queue_revision;
        let cancelled = Arc::new(AtomicBool::new(false));
        let running = cancelled.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let check = running.clone();
            let (checked_day, result) = crate::runtime::disk()
                .spawn(move || {
                    let checked_day = category.today();
                    let result = Store::open_default().and_then(|store| {
                        daily::available_tracks(&store, category, checked_day, tracks, &check)
                    });
                    (checked_day, result)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if running.load(Ordering::Acquire) {
                    return;
                }
                view.home.mix.daily.play = None;
                let current_day = category.today();
                if (category == Category::Daily && view.home.mix.feedback.local_hide_pending())
                    || view.workspace.routes.selection().0 != route
                    || view.daily_mix_key(category) != Some(key)
                    || view.player.read(cx).snapshot().queue_revision != queue
                    || !play_validation_is_current(
                        checked_day,
                        current_day,
                        (day, generated_at),
                        view.home_personal_mix(category, cx)
                            .map(|mix| (mix.day, mix.generated_at)),
                    )
                {
                    cx.notify();
                    return;
                }
                let tracks = match result {
                    Ok(tracks) if !tracks.is_empty() => tracks,
                    Ok(_) => {
                        let state = &mut view.home.mix.daily.categories[category.index()];
                        state.snapshots.clear(key);
                        state.request = None;
                        state.attempted = None;
                        view.request_home_daily_mix(category, false, cx);
                        return;
                    }
                    Err(_) => {
                        let state = &mut view.home.mix.daily.categories[category.index()];
                        state.notice = Some((
                            key,
                            current_day,
                            category_label(category, DailyLabel::Error),
                        ));
                        cx.notify();
                        return;
                    }
                };
                let mut entries = Vec::with_capacity(tracks.len());
                let mut reasons = Vec::with_capacity(tracks.len());
                for track in tracks {
                    if let Some(id) =
                        LikeIdentity::from_track(&track.entry.playlist, &track.entry.track)
                    {
                        reasons.push((id, track.reasons));
                    }
                    entries.push(track.entry);
                }
                let before = view.player.read(cx).queue_replacement_revision();
                view.play_home_mix(
                    Started {
                        entries,
                        reasons,
                        unavailable: Vec::new(),
                        wave: None,
                    },
                    Some(key.mode),
                    false,
                    window,
                    cx,
                );
                let revision = view.player.read(cx).queue_replacement_revision();
                if revision != before {
                    view.home.mix.save.name_candidate(
                        revision,
                        crate::localization::text(category_label(category, DailyLabel::Title)),
                    );
                }
                view.recommendation_player_changed(cx);
                cx.notify();
            });
        });
        self.home.mix.daily.play = Some((
            category,
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_rejects_an_expired_validation_even_if_the_snapshot_is_still_visible() {
        let saved_week = (20_000, 42);
        let visible = Some(saved_week);
        assert!(play_validation_is_current(
            20_000, 20_000, saved_week, visible
        ));
        assert!(!play_validation_is_current(
            20_000, 20_007, saved_week, visible
        ));
        assert!(!play_validation_is_current(
            20_007, 20_000, saved_week, visible
        ));
        assert!(play_validation_is_current(
            20_007, 20_007, saved_week, visible
        ));
        assert!(!play_validation_is_current(
            20_007,
            20_007,
            saved_week,
            Some((20_007, 43))
        ));
        assert!(!play_validation_is_current(
            20_007, 20_007, saved_week, None
        ));
    }

    #[test]
    fn hide_restart_retains_only_an_explicit_refresh_for_the_same_mix_and_day() {
        let local = Key {
            category: Category::Daily,
            space: Space::Local,
            mode: Mode::Familiar,
        };
        let request = MixRequest {
            key: local,
            day: 10,
            force: true,
        };
        assert!(preserve_refresh(Some(request), Some(local), 10));
        assert!(!preserve_refresh(Some(request), None, 10));
        assert!(!preserve_refresh(Some(request), Some(local), 11));
        for other in [
            Key {
                space: Space::All,
                ..local
            },
            Key {
                mode: Mode::Discoveries,
                ..local
            },
            Key {
                category: Category::WeeklyDiscoveries,
                ..local
            },
        ] {
            assert!(!preserve_refresh(Some(request), Some(other), 10));
        }
        assert!(!preserve_refresh(
            Some(MixRequest {
                force: false,
                ..request
            }),
            Some(local),
            10,
        ));
        assert!(!preserve_refresh(None, Some(local), 10));
    }
}
