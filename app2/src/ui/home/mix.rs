use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{
    AnyElement, Context, Div, IntoElement, Role, Stateful, Task, Window, div, prelude::*, px,
};
use guise::{Button, Size, Variant};

use crate::{
    music::{
        library::Scope,
        likes::LikeIdentity,
        recommendations::{self, Mode, PLAYLISTS_PER_PROVIDER, Selection, hybrid::Basis, wave},
        station::recommendations::{self as stations, StationSource},
    },
    playback::QueueEntry,
    providers::{Home, ProviderId},
    state::HomeView,
    storage::{PanelTab, Store, StoreError},
    ui::{
        components::{
            Activate, section_tab,
            slider::{Slider, SliderDrag, slider_with_live_drag},
        },
        design_system::controls::{ControlState, ControlVariant, control_availability},
        fluid_glass::tokens::space,
        theme::secondary,
    },
};

use super::{FeedSource, MainView};

mod balance;
mod continuation;
mod daily;
pub(super) mod feedback;
mod radio;
mod save;

const MIX_EMPTY: &str = "home.mix-empty";
const MIX_STATUS: &str = "home-mix-status";
const LOCAL_WAVE_EMPTY: &str = "home.wave-local-no-new";
const LOCAL_WAVE_REFILL_FAILED: &str = "home.wave-local-replenish-failed";

type Reasons = Vec<(LikeIdentity, Vec<Basis>)>;

#[derive(Default)]
pub(super) struct MixUi {
    mode: Mode,
    local_wave_balance: balance::BalanceUi,
    local_wave_balance_drag: SliderDrag,
    reasons: Option<(u64, Reasons)>,
    starting: Option<(Start, Job)>,
    notice: Option<String>,
    radio_notice: Option<String>,
    pending_radio_queue: Option<u64>,
    wave: continuation::WaveUi,
    feedback: feedback::FeedbackUi,
    save: save::SaveUi,
    daily: daily::DailyUi,
    #[cfg(feature = "capture")]
    pub(super) saved_only: bool,
}

impl MixUi {
    pub(super) fn is_saving(&self) -> bool {
        self.feedback.is_saving() || self.save.saving() || self.local_wave_balance.saving()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    Mix,
    Wave,
    Radio,
}

#[derive(Clone, Copy)]
struct MixOptions {
    local: bool,
    personal: bool,
    provider_wave: bool,
    local_ready: bool,
    running: bool,
    starting: Option<Start>,
    busy: bool,
}

impl MixOptions {
    fn wave_visible(self) -> bool {
        self.local || self.provider_wave || self.running
    }
}

struct Started {
    reasons: Reasons,
    entries: Vec<QueueEntry>,
    unavailable: Vec<ProviderId>,
    wave: Option<wave::Feed>,
}

struct StartRequest {
    kind: Start,
    selections: Vec<Selection>,
    stations: Vec<StationSource>,
    scope: Option<Scope>,
    local_wave: Option<wave::DiscoveryBalance>,
    mode: Mode,
    access: wave::Access,
}

struct Job {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl MixUi {
    pub(super) fn clear(&mut self) {
        if self.pending_radio_queue.take().is_some() {
            self.radio_notice = None;
        }
        self.starting = None;
        self.notice = None;
        self.daily.suspend();
    }

    fn access(&self) -> wave::Access {
        #[cfg(feature = "capture")]
        if self.saved_only {
            return wave::Access::Saved;
        }
        wave::Access::Live
    }

    fn wave_notice_in_heading(&self, short: bool) -> bool {
        short && self.local_wave_notice_key().is_some()
    }

    fn local_wave_notice_key(&self) -> Option<&'static str> {
        [LOCAL_WAVE_EMPTY, LOCAL_WAVE_REFILL_FAILED]
            .into_iter()
            .find(|&key| self.notice.as_deref() == Some(key))
    }

    pub(super) fn status_below_wave(
        &self,
        short_hero: bool,
        cx: &Context<MainView>,
    ) -> Option<Stateful<Div>> {
        if self.wave_notice_in_heading(short_hero) {
            return None;
        }
        self.status(cx)
    }

    pub(super) fn wave_heading(
        &self,
        heading: Stateful<Div>,
        short: bool,
        cx: &Context<MainView>,
    ) -> AnyElement {
        if !self.wave_notice_in_heading(short) {
            return heading.into_any_element();
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .min_w_0()
            .gap(px(space::SM))
            .child(heading)
            .children(self.status(cx))
            .into_any_element()
    }

    fn status(&self, cx: &Context<MainView>) -> Option<Stateful<Div>> {
        let message = self.notice.as_deref()?;
        if message == MIX_EMPTY {
            return Some(crate::ui::components::content_state::empty_state(
                MIX_STATUS,
                crate::tr!("home.mix-empty"),
                None,
                guise::IconName::Music2,
                cx,
            ));
        }
        let message = if let Some(key) = self.local_wave_notice_key() {
            crate::localization::text(key)
        } else {
            message
        };
        let text = message.to_owned();
        #[cfg(feature = "capture")]
        let text = crate::ui::music::detail::hero_motion::painted_fragment(
            text,
            crate::ui::music::detail::hero_motion::cover_span(MIX_STATUS),
            None,
        );
        Some(
            div()
                .id(MIX_STATUS)
                .accessibility_id(MIX_STATUS)
                .role(Role::Status)
                .aria_label(message.to_owned())
                .text_size(px(12.))
                .text_color(secondary())
                .child(text),
        )
    }
}

impl MainView {
    #[cfg(feature = "capture")]
    pub fn home_mix_status_geometry_for_capture(
        &self,
        window: &Window,
    ) -> Option<(gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)> {
        let status = window.rendered_span(crate::ui::music::detail::hero_motion::cover_span(
            MIX_STATUS,
        ))?;
        let shell = crate::ui::fluid_glass::ShellGeometry::for_workspace(
            window,
            self.docked_panel_width(window),
        );
        Some((
            status,
            self.home_scroll_bounds_for_capture()
                .intersect(&shell.content_bounds()),
        ))
    }

    fn home_recommendation_feed<'a>(
        &'a self,
        source: &FeedSource,
        active: &FeedSource,
        home: &'a HomeView,
        refreshing: bool,
    ) -> Option<&'a Home> {
        self.home
            .feeds
            .get(source, active, home, refreshing)
            .snapshot()
            .map(|snapshot| &snapshot.home)
    }

    fn home_mix_selections<'a>(
        &'a self,
        source: &'a FeedSource,
        active: &FeedSource,
        home: &'a HomeView,
        refreshing: bool,
    ) -> impl Iterator<Item = Selection> + 'a {
        self.home_recommendation_feed(source, active, home, refreshing)
            .zip(source.profile.as_deref())
            .into_iter()
            .flat_map(move |(feed, profile)| {
                recommendations::personal_playlists(feed, source.provider, profile)
                    .take(PLAYLISTS_PER_PROVIDER)
            })
    }

    fn home_station_selections(
        &self,
        source: &FeedSource,
        active: &FeedSource,
        home: &HomeView,
        refreshing: bool,
    ) -> Vec<StationSource> {
        let Some(profile) = source.profile.as_deref() else {
            return Vec::new();
        };
        stations::selections(
            self.home_recommendation_feed(source, active, home, refreshing),
            source.provider,
            profile,
        )
    }

    fn home_mix_options(
        &self,
        visible: &[&FeedSource],
        active: &FeedSource,
        home: &HomeView,
        refreshing: bool,
    ) -> MixOptions {
        let local = (self.home.space.is_all() || self.home.space.is_local())
            && self
                .playlist
                .local
                .iter()
                .any(|playlist| playlist.has_files);
        let personal = !self.home.space.is_local()
            && visible.iter().any(|source| {
                self.home_mix_selections(source, active, home, refreshing)
                    .next()
                    .is_some()
            });
        let provider_wave = !local
            && self.home.space.is_all()
            && (personal
                || visible.iter().any(|source| {
                    !self
                        .home_station_selections(source, active, home, refreshing)
                        .is_empty()
                }));
        MixOptions {
            local,
            personal,
            provider_wave,
            local_ready: self.home.mix.local_wave_balance.ready,
            running: self.recommendation_wave_running(),
            starting: self.home.mix.starting.as_ref().map(|(kind, _)| *kind),
            busy: self.home.mix.starting.is_some() || self.home.mix.feedback.is_saving(),
        }
    }

    pub(super) fn home_editorial_wave(
        &self,
        visible: &[&FeedSource],
        active: &FeedSource,
        home: &HomeView,
        refreshing: bool,
        cx: &Context<Self>,
    ) -> Option<(Button, &'static str)> {
        if !self.home_personalization_enabled() {
            return None;
        }
        let options = self.home_mix_options(visible, active, home, refreshing);
        if !options.wave_visible() {
            return None;
        }
        let label = if options.running {
            crate::tr!("home.wave-stop")
        } else {
            crate::tr!("action.listen")
        };
        let detail = if options.starting == Some(Start::Wave) {
            crate::tr!("home.wave-editorial-loading")
        } else if options.running {
            if self.local_wave_running() {
                crate::tr!("home.wave-local-active")
            } else {
                crate::tr!("home.wave-active")
            }
        } else if options.provider_wave {
            crate::tr!("home.wave-editorial-connected")
        } else {
            crate::tr!("home.wave-editorial-local")
        };
        let action = self.home_wave_button(
            Button::new("home-general-wave", label)
                .accessible_name(if options.running {
                    label
                } else {
                    crate::tr!("home.wave-editorial-play")
                })
                .size(Size::Sm)
                .tab_order(34),
            options,
            ControlVariant::PrimaryButton,
            cx,
        );
        Some((action, detail))
    }

    fn home_wave_button(
        &self,
        button: Button,
        options: MixOptions,
        variant: ControlVariant,
        cx: &Context<Self>,
    ) -> Button {
        let button = button
            .variant(if options.running {
                Variant::Default
            } else {
                Variant::Light
            })
            .disabled(
                !options.running
                    && (options.busy || !options.provider_wave && !options.local_ready),
            );
        let glass = self.glass_controls(cx);
        let button = if matches!(variant, ControlVariant::PrimaryButton) {
            variant.dialog_button(button, glass)
        } else {
            variant.text_button(button, glass)
        };
        button.on_click(cx.listener(move |view, _, window, cx| {
            if view.recommendation_wave_running() != options.running {
                return;
            }
            if options.running {
                view.stop_recommendation_wave(cx);
            } else {
                view.start_home_mix(Start::Wave, window, cx);
            }
        }))
    }

    pub(super) fn home_recommendation_controls(
        &self,
        visible: &[&FeedSource],
        active: &FeedSource,
        home: &HomeView,
        refreshing: bool,
        short: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let options = self.home_mix_options(visible, active, home, refreshing);
        let MixOptions {
            local,
            personal,
            provider_wave,
            local_ready,
            running,
            starting,
            busy,
        } = options;
        let wave = local || provider_wave;
        let radio = self.home.space.is_all() && self.contextual_radio_running();
        let radio_notice = self
            .home
            .mix
            .radio_notice
            .as_deref()
            .filter(|_| self.home.space.is_all());
        let can_mix = local || personal;
        let queue_open = self.panel_is_open_on_queue();
        if !can_mix && !wave && !running && !radio && radio_notice.is_none() {
            return None;
        }
        let mode = self.home.mix.mode;
        let modes = [
            (
                "home-mix-familiar",
                crate::tr!("home.mix-familiar"),
                Mode::Familiar,
            ),
            (
                "home-mix-discoveries",
                crate::tr!("home.mix-discoveries"),
                Mode::Discoveries,
            ),
        ];
        let glass = self.glass_controls(cx);
        let mix_label = if starting == Some(Start::Mix) {
            crate::tr!("home.mix-building")
        } else {
            crate::tr!("home.mix-build")
        };
        let wave_label = if running {
            crate::tr!("home.wave-stop")
        } else if local && !provider_wave {
            crate::tr!("home.wave-local")
        } else {
            crate::tr!("home.wave")
        };
        let mode_editable = self.home.mix.starting.is_none();
        let modes = (can_mix || wave || running || radio).then(|| {
            div()
                .id("home-mix-modes")
                .accessibility_id("home-mix-modes")
                .role(Role::TabList)
                .aria_label(crate::tr!("home.recommendation-mode"))
                .flex()
                .gap(px(4.))
                .children(
                    modes
                        .into_iter()
                        .enumerate()
                        .map(|(index, (id, label, option))| {
                            control_availability(
                                section_tab(id, label, mode == option, 34 + index as isize, glass),
                                ControlState {
                                    disabled: !mode_editable,
                                    ..ControlState::default()
                                },
                            )
                            .when(mode_editable, |tab| {
                                tab.on_activate(cx.listener(move |view, _, _, cx| {
                                    view.set_recommendation_mode(option, cx);
                                }))
                            })
                            .into_any_element()
                        }),
                )
        });
        let starting_wave = starting == Some(Start::Wave);
        let wave_balance = (self.local_wave_running()
            || local && !provider_wave && (!running || starting_wave))
            .then(|| self.home_local_wave_balance(mode_editable && local_ready, cx));
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .when(can_mix, |row| {
                row.child(
                    ControlVariant::PrimaryButton
                        .dialog_button(
                            Button::new("home-build-mix", mix_label)
                                .left_section(
                                    guise::Icon::new(guise::IconName::Play).pixel_size(px(15.)),
                                )
                                .variant(Variant::Default)
                                .size(Size::Sm)
                                .tab_order(36)
                                .disabled(busy),
                            glass,
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.start_home_mix(Start::Mix, window, cx)
                        })),
                )
            })
            .when(options.wave_visible(), |row| {
                row.child(
                    self.home_wave_button(
                        Button::new("home-general-wave", wave_label)
                            .size(Size::Sm)
                            .tab_order(37),
                        options,
                        ControlVariant::SecondaryButton,
                        cx,
                    ),
                )
            });
        let active_label = if radio {
            Some(if starting == Some(Start::Radio) {
                crate::tr!("home.radio-loading")
            } else {
                crate::tr!("home.radio-active")
            })
        } else if running {
            Some(if starting == Some(Start::Wave) {
                if local && !provider_wave {
                    crate::tr!("home.wave-local-starting")
                } else {
                    crate::tr!("home.wave-starting")
                }
            } else if self.local_wave_running() {
                crate::tr!("home.wave-local-active")
            } else {
                crate::tr!("home.wave-active")
            })
        } else {
            None
        };
        let activity = active_label.or(radio_notice).map(|label| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("home-wave-activity-status")
                        .accessibility_id("home-wave-activity-status")
                        .role(Role::Status)
                        .aria_label(label)
                        .text_size(px(12.))
                        .text_color(secondary())
                        .child(label.to_owned()),
                )
                .when(radio && !queue_open, |status| {
                    status.child(
                        ControlVariant::TextAction
                            .text_button(
                                Button::new("home-radio-stop", crate::tr!("home.radio-stop"))
                                    .size(Size::Xs)
                                    .tab_order(43),
                                glass,
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.stop_contextual_radio(cx))),
                    )
                })
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(if short { 8. } else { 12. }))
                .when(
                    can_mix || wave || running || self.home.mix.wave_notice_in_heading(short),
                    |body| {
                        let heading = if can_mix {
                            crate::tr!("home.personal-mix")
                        } else {
                            crate::tr!("home.wave-editorial")
                        };
                        body.child(
                            self.home.mix.wave_heading(
                                div()
                                    .id("home-for-you-title")
                                    .accessibility_id("home-for-you-title")
                                    .role(Role::Heading)
                                    .aria_label(heading)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_size(px(if short { 26. } else { 34. }))
                                    .line_height(px(if short { 32. } else { 40. }))
                                    .child(heading),
                                short,
                                cx,
                            ),
                        )
                    },
                )
                .children(modes)
                .child(actions)
                .children(wave_balance)
                .children(activity),
        )
    }

    fn home_local_wave_balance(&self, enabled: bool, cx: &Context<Self>) -> Div {
        let state = &self.home.mix.local_wave_balance;
        let level = state.value.level();
        let title = crate::tr!("home.wave-local-balance");
        div()
            .w(px(250.))
            .max_w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(secondary())
                    .child(title)
                    .child(div().flex_none().child(level.to_string())),
            )
            .child(slider_with_live_drag(
                "home-wave-local-balance",
                title,
                38,
                Slider {
                    value: f64::from(level),
                    min: 0.,
                    max: f64::from(wave::DiscoveryBalance::MAX),
                    step: 1.,
                    enabled,
                },
                Self::set_local_wave_balance,
                self.home.mix.local_wave_balance_drag.clone(),
                cx,
            ))
            .when(state.failed, |balance| {
                let notice = crate::tr!("home.wave-local-balance-write-error");
                balance.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("home-wave-local-balance-error")
                                .accessibility_id("home-wave-local-balance-error")
                                .role(Role::Status)
                                .aria_label(notice)
                                .text_size(px(12.))
                                .text_color(secondary())
                                .child(notice),
                        )
                        .child(
                            ControlVariant::TextAction
                                .text_button(
                                    Button::new(
                                        "home-wave-local-balance-retry",
                                        crate::tr!("home.wave-local-balance-retry"),
                                    )
                                    .size(Size::Xs)
                                    .tab_order(39),
                                    self.glass_controls(cx),
                                )
                                .on_click(
                                    cx.listener(|view, _, _, cx| view.retry_local_wave_balance(cx)),
                                ),
                        ),
                )
            })
    }

    pub(super) fn stop_home_recommendation_work(&mut self, cx: &mut Context<Self>) {
        if self
            .home
            .mix
            .starting
            .as_ref()
            .is_some_and(|(kind, _)| *kind == Start::Mix)
        {
            self.home.mix.starting = None;
        }
        if self.recommendation_wave_running() {
            self.stop_recommendation_wave(cx);
        }
    }

    fn start_home_mix(&mut self, kind: Start, window: &Window, cx: &mut Context<Self>) {
        if (kind != Start::Radio && !self.home_personalization_enabled())
            || (kind == Start::Wave && !self.home.space.is_all() && !self.home.space.is_local())
            || self.home.mix.starting.is_some()
            || self.home.mix.feedback.is_saving()
        {
            return;
        }
        let Some((home, refreshing)) = self.state.home_view() else {
            return;
        };
        let active = FeedSource::active(home);
        let available = FeedSource::available(home);
        let sources: Vec<_> = self
            .home_visible_sources(&available)
            .into_iter()
            .cloned()
            .collect();
        let selected_space = self.home.space.clone();
        let scope = match &selected_space {
            super::HomeSpace::All => None,
            super::HomeSpace::Local => Some(Scope::Local),
            super::HomeSpace::Feed(source) => {
                let Some(profile) = source.profile.clone() else {
                    return;
                };
                Some(Scope::Provider {
                    provider: source.provider,
                    profile,
                })
            }
        };
        let selections = sources
            .iter()
            .flat_map(|source| self.home_mix_selections(source, &active, home, refreshing))
            .collect::<Vec<_>>();
        let stations = match kind {
            Start::Mix | Start::Radio => Vec::new(),
            Start::Wave => sources
                .iter()
                .flat_map(|source| self.home_station_selections(source, &active, home, refreshing))
                .collect(),
        };
        let local = (self.home.space.is_all() || self.home.space.is_local())
            && self
                .playlist
                .local
                .iter()
                .any(|playlist| playlist.has_files);
        let local_wave = kind == Start::Wave && local;
        if local_wave && !self.home.mix.local_wave_balance.ready {
            return;
        }
        if selections.is_empty()
            && stations.is_empty()
            && !(local_wave || kind == Start::Mix && local)
        {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let work = cancelled.clone();
        let applying = cancelled.clone();
        let window = window.window_handle();
        let before = self.player.read(cx).snapshot().queue_revision;
        let access = self.home.mix.access();
        let mode = self.home.mix.mode;
        let local_wave_balance = self.home.mix.local_wave_balance.value;
        self.home.mix.pending_radio_queue = None;
        self.home.mix.wave.cancel_refill();
        self.home.mix.notice = None;
        let task = cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    load_first(
                        &Store::open_default()?,
                        StartRequest {
                            kind,
                            selections,
                            stations,
                            scope,
                            local_wave: local_wave.then_some(local_wave_balance),
                            mode,
                            access,
                        },
                        &work,
                    )
                })
                .await;
            let _ = window.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    if applying.load(Ordering::Relaxed) {
                        return;
                    }
                    view.home.mix.starting = None;
                    let same_scope = view.home.space == selected_space
                        && view.state.home_view().is_some_and(|(home, _)| {
                            let available = FeedSource::available(home);
                            view.home_visible_sources(&available)
                                .into_iter()
                                .eq(sources.iter())
                        });
                    if !same_scope || view.player.read(cx).snapshot().queue_revision != before {
                        view.home.mix.notice = Some(crate::tr!("home.mix-stale").into());
                    } else {
                        match result {
                            Ok(mix) => view.play_home_mix(
                                mix,
                                (kind == Start::Mix).then_some(mode),
                                true,
                                window,
                                cx,
                            ),
                            Err(error) => {
                                eprintln!("Не удалось собрать микс Mediadeka: {error}");
                                view.home.mix.notice = Some(crate::tr!("home.mix-error").into());
                            }
                        }
                    }
                    view.recommendation_player_changed(cx);
                    cx.notify();
                });
            });
        });
        self.home.mix.starting = Some((
            kind,
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }

    fn play_home_mix(
        &mut self,
        mut mix: Started,
        mode: Option<Mode>,
        open_queue: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mix.entries.is_empty() {
            self.home.mix.notice = Some(MIX_EMPTY.into());
            return;
        }
        let previous = self.player.read(cx).queue_replacement_revision();
        self.home.mix.notice = unavailable_notice(&mix.unavailable);
        self.ensure_playlist_favorites(&mix.entries[0].playlist, cx);
        let entries = std::mem::take(&mut mix.entries);
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.play(entries, 0));
        });
        let bar = self.player.read(cx);
        let revision = bar.queue_replacement_revision();
        if previous == revision {
            return;
        }
        let snapshot: Vec<_> = bar.entries().cloned().collect();
        let space = self.home.space.clone();
        self.home
            .mix
            .save
            .set_candidate(revision, space, mode, &snapshot);
        self.home.mix.reasons = (!mix.reasons.is_empty()).then_some((revision, mix.reasons));
        self.home.mix.radio_notice = None;
        self.home
            .mix
            .wave
            .begin(mix.wave.map(|feed| (Start::Wave, feed)), revision);
        if open_queue {
            self.open_panel(PanelTab::Queue, false, window, cx);
        }
    }
}

fn load_first(
    store: &Store,
    request: StartRequest,
    cancelled: &AtomicBool,
) -> Result<Started, StoreError> {
    let StartRequest {
        kind,
        selections,
        stations,
        scope,
        local_wave,
        mode,
        access,
    } = request;
    if kind == Start::Wave {
        let mut batch = if let Some(balance) = local_wave {
            wave::start_local(store, balance, access, cancelled)?
        } else {
            wave::start(store, selections, stations, mode, access, &[], cancelled)?
        };
        let (entries, reasons) = ranked_entries(batch.take_initial_picks());
        return Ok(Started {
            reasons,
            entries,
            unavailable: batch.unavailable,
            wave: Some(batch.feed),
        });
    }
    let (picks, unavailable) =
        recommendations::home_snapshot(store, selections, mode, scope, access, cancelled)?;
    let (entries, reasons) = ranked_entries(picks);
    Ok(Started {
        reasons,
        entries,
        unavailable,
        wave: None,
    })
}

fn ranked_entries(picks: Vec<recommendations::hybrid::Pick>) -> (Vec<QueueEntry>, Reasons) {
    let mut entries = Vec::with_capacity(picks.len());
    let mut reasons = Vec::with_capacity(picks.len());
    for pick in picks {
        if let Some(id) = LikeIdentity::from_track(&pick.entry.playlist, &pick.entry.track) {
            reasons.push((id, pick.reasons));
        }
        entries.push(pick.entry);
    }
    (entries, reasons)
}

fn unavailable_notice(unavailable: &[ProviderId]) -> Option<String> {
    if unavailable.is_empty() {
        return None;
    }
    let providers = unavailable
        .iter()
        .map(|provider| provider.display_name())
        .collect::<Vec<_>>()
        .join(", ");
    Some(crate::trf!(
        "home.mix-provider-failed",
        providers = providers
    ))
}
