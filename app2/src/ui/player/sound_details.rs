use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, IntoElement, Role, Stateful, Task,
    Window, div, prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use crate::{
    playback::{
        AudioQuality, AudioSupport, ExternalPlayback, PlaybackMode, PreparationStatus, SleepTimer,
        SoundDetails, SoundSource, SourceOption, UpcomingPreparation, available_sources,
    },
    providers::ProviderId,
    ui::{
        Escape,
        assets::provider_mark,
        components::{
            Activate, button,
            overlay::{MenuLayout, TriggerBounds},
        },
        design_system::controls::{self, ControlState, ControlVariant},
        fluid_glass::tokens::{self, radius, space, text},
        theme::{fluid_high_contrast, secondary},
    },
};

use super::PlayerBar;

const QUALITY_ORDER: isize = 599;
const QUALITY_COMPACT_WIDTH: f32 = 128.;

pub(super) struct SoundPopover {
    open: bool,
    anchor: TriggerBounds,
    focus: FocusHandle,
    trigger: FocusHandle,
    sleep_seconds: Option<u64>,
    sources: Option<SourceList>,
    source_task: Option<Task<()>>,
    original: Option<OriginalCheck>,
    original_task: Option<Task<()>>,
}

struct SourceList {
    generation: u64,
    choices: Option<Vec<SourceOption>>,
}

struct OriginalCheck {
    generation: u64,
    verified: bool,
    cancelled: Arc<AtomicBool>,
}

impl Drop for OriginalCheck {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl SoundPopover {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            open: false,
            anchor: TriggerBounds::default(),
            focus: cx.focus_handle(),
            trigger: cx.focus_handle().tab_index(QUALITY_ORDER).tab_stop(true),
            sleep_seconds: None,
            sources: None,
            source_task: None,
            original: None,
            original_task: None,
        }
    }

    pub(super) fn sleep_countdown_changed(&mut self, timer: Option<SleepTimer>) -> bool {
        if !self.open {
            return false;
        }
        let seconds = timer.and_then(|timer| timer.remaining_seconds(Instant::now()));
        std::mem::replace(&mut self.sleep_seconds, seconds) != seconds
    }
}

impl PlayerBar {
    pub(in crate::ui) fn sound_report(&self) -> (Option<SoundSource>, &SoundDetails) {
        (
            self.playback.loaded_sound_source().copied(),
            self.playback.sound_details(),
        )
    }

    pub(super) fn dismiss_sound_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sound_popover.open {
            self.sound_popover.open = false;
            self.sound_popover.sources = None;
            self.sound_popover.source_task = None;
            self.sound_popover.original = None;
            self.sound_popover.original_task = None;
            window.focus(&self.sound_popover.trigger, cx);
            cx.notify();
        }
    }

    fn open_source_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.current().cloned() else {
            return;
        };
        let generation = self.playback.generation();
        self.sound_popover.sources = Some(SourceList {
            generation,
            choices: None,
        });
        self.sound_popover.source_task = Some(cx.spawn(async move |bar, cx| {
            let choices = crate::runtime::database()
                .spawn(move || available_sources(&entry))
                .await;
            let _ = bar.update(cx, |bar, cx| {
                if let Some(list) = &mut bar.sound_popover.sources
                    && list.generation == generation
                    && bar.playback.generation() == generation
                {
                    list.choices = Some(choices);
                    cx.notify();
                }
            });
        }));
        window.focus(&self.sound_popover.focus, cx);
        cx.notify();
    }

    fn source_list_panel(
        &self,
        list: &SourceList,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let material = controls::material(cx);
        let layout = MenuLayout::new(window, 320.);
        let title = crate::tr!("player.choose-audio-source");
        let row_height = px(layout.item_height);
        let generation = list.generation;
        let mut panel = layout
            .frame("player-audio-source-picker", title, material)
            .role(Role::Dialog)
            .track_focus(&self.sound_popover.focus)
            .tab_group()
            .on_action(cx.listener(|bar, _: &Escape, window, cx| {
                bar.dismiss_sound_popover(window, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_none()
                    .h(row_height)
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(space::SM))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    .child(
                        ControlVariant::GhostIcon
                            .paint(
                                button(
                                    "player-close-audio-source-picker",
                                    crate::tr!("action.close-esc"),
                                    QUALITY_ORDER + 1,
                                ),
                                material,
                                ControlState::default(),
                            )
                            .size(px(space::XL))
                            .justify_center()
                            .child(Icon::new(IconName::X).pixel_size(px(space::LG)))
                            .on_activate(cx.listener(|bar, _, window, cx| {
                                bar.dismiss_sound_popover(window, cx);
                            })),
                    ),
            );
        let count = if let Some(choices) = list.choices.as_deref().filter(|items| !items.is_empty())
        {
            panel = panel.children(choices.iter().enumerate().map(|(index, source)| {
                let label = source.label();
                let mode = if source.source == SoundSource::Soloist {
                    crate::tr!("player.playback-external")
                } else {
                    crate::tr!("player.playback-internal")
                };
                let readiness = source.readiness_label();
                let detail = readiness.unwrap_or(mode);
                let accessible = format!("{label} · {detail}");
                let option = source.clone();
                ControlVariant::GhostIcon
                    .paint(
                        button(
                            format!("player-audio-source-{index}"),
                            accessible,
                            QUALITY_ORDER + 2 + index as isize,
                        ),
                        material,
                        ControlState::default(),
                    )
                    .flex_none()
                    .h(row_height)
                    .px(px(space::SM))
                    .w_full()
                    .justify_between()
                    .gap(px(space::SM))
                    .child(div().min_w_0().truncate().child(label))
                    .child(div().flex_none().text_color(secondary()).child(detail))
                    .on_activate(cx.listener(move |bar, _, window, cx| {
                        if bar.playback.generation() == generation {
                            let option = option.clone();
                            bar.command(cx, move |playback| playback.select_audio_option(option));
                        }
                        bar.dismiss_sound_popover(window, cx);
                    }))
            }));
            choices.len()
        } else {
            let status = if list.choices.is_some() {
                crate::tr!("player.no-audio-sources")
            } else {
                crate::tr!("player.identifying")
            };
            panel = panel.child(
                div()
                    .flex_none()
                    .h(row_height)
                    .px(px(space::SM))
                    .child(status),
            );
            1
        };
        layout
            .place(
                self.sound_popover.anchor.get(),
                false,
                (count + 1, 0),
                panel,
                self.fluid_motion && !self.reduced_motion && !fluid_high_contrast(cx),
                cx.listener(|bar, _, window, cx| bar.dismiss_sound_popover(window, cx)),
            )
            .into_any_element()
    }

    pub(super) fn refresh_original_availability(&mut self, cx: &mut Context<Self>) {
        if !self.sound_popover.open {
            return;
        }
        let generation = self.playback.generation();
        if self
            .sound_popover
            .original
            .as_ref()
            .is_some_and(|check| check.generation == generation)
        {
            return;
        }
        self.sound_popover.original = None;
        self.sound_popover.original_task = None;
        let Some(crate::playlist::Media::File(path)) =
            self.current().and_then(|entry| entry.track.media.clone())
        else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sound_popover.original = Some(OriginalCheck {
            generation,
            verified: false,
            cancelled: Arc::clone(&cancelled),
        });
        self.sound_popover.original_task = Some(cx.spawn(async move |bar, cx| {
            let check = Arc::clone(&cancelled);
            let evidence = crate::runtime::database()
                .spawn(move || {
                    if check.load(Ordering::Acquire) {
                        return None;
                    }
                    let store = crate::storage::Store::open_default().ok()?;
                    crate::acquisition::import::original_evidence(&store, &path)
                })
                .await;
            let Some(evidence) = evidence else {
                return;
            };
            let verified = crate::runtime::disk()
                .spawn(move || evidence.verify(&cancelled))
                .await;
            let _ = bar.update(cx, |bar, cx| {
                if bar.sound_popover.open
                    && bar.playback.generation() == generation
                    && let Some(check) = &mut bar.sound_popover.original
                    && check.generation == generation
                    && verified
                {
                    check.verified = true;
                    cx.notify();
                }
            });
        }));
    }

    fn toggle_sound_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sound_popover.open {
            self.dismiss_sound_popover(window, cx);
        } else {
            self.dismiss_devices(window, cx);
            self.sound_popover.open = true;
            self.refresh_original_availability(cx);
            window.focus(&self.sound_popover.focus, cx);
            cx.notify();
        }
    }

    fn sound_collection(&self) -> Option<&'static str> {
        self.current().map(|entry| {
            entry.playlist.provider().map_or_else(
                || crate::tr!("player.local-collection"),
                ProviderId::display_name,
            )
        })
    }

    fn has_next_preparation_target(&self) -> bool {
        !self.in_shared_room() && self.upcoming().next().is_some()
    }

    pub(super) fn sound_control(&self, labeled: bool, cx: &Context<Self>) -> Option<Div> {
        let source = self.playback.loaded_sound_source().copied();
        let quality_label = crate::tr!("player.sound-quality");
        let timer_active = self.playback.sleep_timer().is_some();
        if source.is_none() && self.current().is_none() && !timer_active {
            return None;
        }
        let quality = self.playback.audio_quality();
        let label = source.map_or_else(
            || crate::tr!("player.sound-and-timer").into(),
            |source| stream_summary(source, quality),
        );
        let upcoming = self.playback.preparation().first();
        let collection = self
            .sound_collection()
            .map(|collection| crate::trf!("player.collection-summary", collection));
        let engine = source
            .and(self.playback.playback_mode())
            .map(|mode| crate::trf!("player.engine-summary", engine = engine_label(mode)));
        let next = upcoming
            .map(preparation_summary)
            .or_else(|| {
                self.has_next_preparation_target()
                    .then(|| crate::tr!("player.preparation-inactive").into())
            })
            .map(|preparation| crate::trf!("player.preparation-next-summary", preparation));
        let description = [
            Some(
                if timer_active {
                    crate::tr!("player.sleep-on")
                } else {
                    quality_label
                }
                .into(),
            ),
            collection,
            engine,
            next,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let expanded = self.sound_popover.open;
        let icon = source.filter(|_| !timer_active).map_or_else(
            || {
                Icon::new(IconName::Clock)
                    .pixel_size(px(13.))
                    .into_any_element()
            },
            sound_icon,
        );
        let state = ControlState {
            expanded,
            active: expanded || timer_active,
            ..ControlState::default()
        };
        let trigger = ControlVariant::GhostIcon
            .paint(
                button("player-sound-details", label.clone(), QUALITY_ORDER),
                controls::material(cx),
                state,
            )
            .track_focus(&self.sound_popover.trigger)
            .aria_expanded(expanded)
            .aria_description(description.clone())
            .when(!expanded, |control| {
                control.tooltip(guise::tooltip(format!("{label} · {description}")))
            })
            .h(px(space::XL))
            .max_w(px(QUALITY_COMPACT_WIDTH))
            .px(px(space::XS))
            .gap(px(space::XS))
            .child(icon)
            .when(labeled, |trigger| {
                trigger.child(div().min_w_0().truncate().child(quality.map_or_else(
                    || {
                        source
                            .map_or(crate::tr!("player.sleep-timer"), SoundSource::label)
                            .to_owned()
                    },
                    |quality| quality.compact_label(),
                )))
            })
            .when_some(upcoming, |trigger, item| {
                let icon = match item.status {
                    PreparationStatus::Waiting => IconName::Clock,
                    PreparationStatus::Preparing => IconName::LoaderCircle,
                    PreparationStatus::SourceReady => IconName::Link,
                    PreparationStatus::AudioReady => IconName::Check,
                    PreparationStatus::Unavailable => IconName::X,
                };
                trigger.child(
                    div()
                        .flex_none()
                        .child(Icon::new(icon).pixel_size(px(13.)).color(secondary())),
                )
            })
            .on_activate(cx.listener(|bar, _, window, cx| bar.toggle_sound_popover(window, cx)));
        Some(self.sound_popover.anchor.capture(trigger))
    }

    pub(super) fn sound_popover_panel(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.sound_popover.open {
            return None;
        }
        if let Some(list) = &self.sound_popover.sources
            && list.generation == self.playback.generation()
        {
            return Some(self.source_list_panel(list, window, cx));
        }
        let material = controls::material(cx);
        let layout = MenuLayout::new(window, 360.);
        let (source, details) = self.sound_report();
        let can_choose_source = self.current().is_some()
            && !self.in_shared_room()
            && !self.playback.video_holds_audio();
        let failed_source = self.playback.failed_audio_choice();
        let failed_strict = self.playback.failed_strict_source();
        let mut fields = Vec::new();
        if let Some(collection) = self.sound_collection() {
            fields.push((
                "player-sound-collection",
                crate::tr!("player.metadata-collection"),
                collection.to_owned(),
            ));
        }
        let audio_source = if let Some(source) = source {
            let audio = details.audio_profile.as_ref().map_or_else(
                || source.label().to_owned(),
                |profile| format!("{} · {profile}", source.label()),
            );
            (crate::tr!("track.audio-source"), audio)
        } else if let Some((option, _)) = failed_source {
            (crate::tr!("player.audio-source-failed"), option.label())
        } else if let Some(provider) = failed_strict {
            (
                crate::tr!("player.audio-source-failed"),
                details
                    .reason
                    .clone()
                    .unwrap_or_else(|| provider.display_name().to_owned()),
            )
        } else {
            (
                crate::tr!("track.audio-source"),
                crate::tr!("player.sound-unreported").to_owned(),
            )
        };
        fields.push(("player-sound-audio-source", audio_source.0, audio_source.1));
        if self.current().is_some() {
            let quality = source.and(details.quality.as_ref()).map_or_else(
                || crate::tr!("player.sound-unreported").into(),
                AudioQuality::label,
            );
            fields.push((
                "player-sound-actual-quality",
                crate::tr!("player.actual-quality"),
                quality,
            ));
            let mode = source.and(self.playback.playback_mode());
            let engine = mode.map_or(crate::tr!("player.sound-unreported"), engine_label);
            fields.push((
                "player-sound-engine",
                crate::tr!("player.playback-engine"),
                engine.into(),
            ));
            let capabilities = self.playback_capabilities();
            if matches!(mode, Some(PlaybackMode::External(_)))
                && capabilities.fft == AudioSupport::Unavailable
                && capabilities.equalizer == AudioSupport::Unavailable
            {
                fields.push((
                    "player-sound-signal-processing",
                    crate::tr!("player.signal-processing"),
                    crate::tr!("player.fft-eq-unavailable").into(),
                ));
            }
        }
        let preparation = self.playback.preparation();
        const NEXT_ID: &str = "player-sound-preparation-next";
        let next_label = crate::tr!("player.preparation-next");
        if preparation.is_empty() && self.has_next_preparation_target() {
            fields.push((
                NEXT_ID,
                next_label,
                crate::tr!("player.preparation-inactive").into(),
            ));
        }
        fields.extend(
            preparation
                .iter()
                .zip([
                    (NEXT_ID, next_label),
                    (
                        "player-sound-preparation-following",
                        crate::tr!("player.preparation-following"),
                    ),
                ])
                .map(|(item, (id, label))| (id, label, preparation_summary(item))),
        );
        if self
            .sound_popover
            .original
            .as_ref()
            .is_some_and(|check| check.generation == self.playback.generation() && check.verified)
        {
            fields.push((
                "player-sound-offline-original",
                crate::tr!("player.offline-availability"),
                crate::tr!("sound.verified-local-original").into(),
            ));
        }
        if let Some(output) = self.playback.observed_audio_output() {
            let output = self
                .playback
                .devices()
                .iter()
                .find(|device| device.id == output)
                .map_or(output, |device| device.label.as_str());
            fields.push((
                "player-sound-active-output",
                crate::tr!("player.active-audio-output"),
                output.to_owned(),
            ));
        }
        if source.is_some()
            && let Some(fallback) = details.source_fallback
        {
            if let Some(label) = fallback.profile_label() {
                fields.push((
                    "player-sound-priority",
                    crate::tr!("settings.audio-source-priority"),
                    label,
                ));
            }
            if let Some(label) = fallback.version_label() {
                fields.push((
                    "player-sound-recording-version",
                    crate::tr!("player.recording-version"),
                    label.to_owned(),
                ));
            }
        }
        if let Some(decoded) = &details.decoded_signal {
            fields.push((
                "player-sound-decoded",
                crate::tr!("player.decoded-signal"),
                decoded.label(),
            ));
        }
        if let Some(output) = &details.output_signal {
            fields.push((
                "player-sound-output",
                crate::tr!("player.output-signal"),
                output.label(),
            ));
        }
        let can_retry = can_choose_source && failed_source.is_some();
        let can_ignore_strict = can_choose_source && failed_strict.is_some();
        let items = fields.len()
            + 4
            + usize::from(can_choose_source)
            + 2 * usize::from(can_retry || can_ignore_strict);
        let panel = layout
            .frame(
                "player-sound-popover",
                crate::tr!("player.sound-quality"),
                material,
            )
            .role(Role::Dialog)
            .track_focus(&self.sound_popover.focus)
            .tab_stop(false)
            .tab_group()
            .on_action(cx.listener(|bar, _: &Escape, window, cx| {
                bar.dismiss_sound_popover(window, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .h(px(layout.item_height))
                    .px(px(space::SM))
                    .items_center()
                    .justify_between()
                    .text_size(px(text::BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("player.sound-quality"))
                    .child(
                        ControlVariant::GhostIcon
                            .paint(
                                button(
                                    "player-sound-close",
                                    crate::tr!("player.close-sound-info"),
                                    QUALITY_ORDER + 1,
                                ),
                                material,
                                ControlState::default(),
                            )
                            .size(px(space::XL))
                            .justify_center()
                            .tooltip(guise::tooltip(crate::tr!("action.close-esc")))
                            .child(Icon::new(IconName::X).pixel_size(px(space::LG)))
                            .on_activate(cx.listener(|bar, _, window, cx| {
                                bar.dismiss_sound_popover(window, cx);
                            })),
                    ),
            )
            .children(fields.into_iter().map(|(id, field, value)| {
                div()
                    .id(id)
                    .accessibility_id(id)
                    .role(Role::Label)
                    .aria_label(field)
                    .aria_value(value.clone())
                    .tooltip(guise::tooltip(format!("{field} · {value}")))
                    .flex_none()
                    .flex()
                    .h(px(layout.item_height))
                    .items_center()
                    .justify_between()
                    .px(px(space::SM))
                    .gap(px(space::SM))
                    .text_size(px(text::CAPTION))
                    .child(
                        div()
                            .max_w(px(152.))
                            .truncate()
                            .text_color(secondary())
                            .child(field),
                    )
                    .child(div().min_w_0().truncate().child(value))
            }))
            .when(can_ignore_strict, |panel| {
                use crate::playback::Playback;
                let generation = self.playback.generation();
                panel.children(
                    [
                        (
                            "player-retry-strict-source",
                            crate::tr!("player.retry-strict-source"),
                            Playback::retry_strict_source as fn(&mut Playback),
                        ),
                        (
                            "player-retry-audio-automatic-once",
                            crate::tr!("player.retry-audio-automatic-once"),
                            Playback::retry_audio_automatically_once as fn(&mut Playback),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (id, label, action))| {
                        ControlVariant::GhostIcon
                            .paint(
                                button(id, label, QUALITY_ORDER + 2 + index as isize),
                                material,
                                ControlState::default(),
                            )
                            .h(px(layout.item_height))
                            .w_full()
                            .justify_start()
                            .px(px(space::SM))
                            .child(label)
                            .on_activate(cx.listener(move |bar, _, window, cx| {
                                if generation == bar.playback.generation()
                                    && bar.playback.failed_strict_source().is_some()
                                {
                                    bar.command(cx, action);
                                    bar.dismiss_sound_popover(window, cx);
                                }
                            }))
                    }),
                )
            })
            .when(can_retry, |panel| {
                use crate::playback::Playback;
                let generation = self.playback.generation();
                panel.children(
                    [
                        (
                            "player-retry-audio-source",
                            crate::tr!("player.retry-audio-source"),
                            Playback::retry_audio_choice as fn(&mut Playback),
                        ),
                        (
                            "player-retry-audio-policy",
                            crate::tr!("player.retry-audio-policy"),
                            Playback::retry_audio_with_profile_policy as fn(&mut Playback),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (id, label, action))| {
                        ControlVariant::GhostIcon
                            .paint(
                                button(id, label, QUALITY_ORDER + 2 + index as isize),
                                material,
                                ControlState::default(),
                            )
                            .h(px(layout.item_height))
                            .w_full()
                            .justify_start()
                            .px(px(space::SM))
                            .child(label)
                            .on_activate(cx.listener(move |bar, _, window, cx| {
                                if bar.playback.generation() == generation
                                    && bar.playback.failed_audio_choice().is_some()
                                {
                                    bar.command(cx, action);
                                }
                                bar.dismiss_sound_popover(window, cx);
                            }))
                    }),
                )
            })
            .when(can_choose_source, |panel| {
                let label = crate::tr!("player.choose-audio-source");
                panel.child(
                    ControlVariant::GhostIcon
                        .paint(
                            button("player-choose-audio-source", label, QUALITY_ORDER + 4),
                            material,
                            ControlState::default(),
                        )
                        .h(px(layout.item_height))
                        .w_full()
                        .justify_start()
                        .px(px(space::SM))
                        .child(label)
                        .on_activate(cx.listener(|bar, _, window, cx| {
                            bar.open_source_list(window, cx);
                        })),
                )
            })
            .child(self.sleep_section(layout, material, cx));
        Some(
            layout
                .place(
                    self.sound_popover.anchor.get(),
                    false,
                    (items, 0),
                    panel,
                    self.fluid_motion && !self.reduced_motion && !fluid_high_contrast(cx),
                    cx.listener(|bar, _, window, cx| {
                        bar.dismiss_sound_popover(window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element(),
        )
    }

    pub(in crate::ui) fn sound_details(&self, compact: bool) -> Option<Stateful<Div>> {
        let source = *self.playback.loaded_sound_source()?;
        let quality = self.playback.audio_quality();
        let label = stream_summary(source, quality);
        let text = if compact {
            quality.map_or_else(
                || source.label().to_owned(),
                |quality| quality.compact_label(),
            )
        } else {
            label.clone()
        };
        let id = if compact {
            "player-sound-details"
        } else {
            "track-panel-sound-details"
        };
        Some(
            div()
                .id(id)
                .accessibility_id(id)
                .role(Role::Label)
                .aria_label(label.clone())
                .tooltip(guise::tooltip(label))
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(5.))
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(secondary())
                .child(div().flex_none().child(sound_icon(source)))
                .child(
                    div()
                        .min_w_0()
                        .when(compact, |text| text.truncate())
                        .child(text),
                ),
        )
    }
}

fn engine_label(mode: PlaybackMode) -> &'static str {
    match mode {
        PlaybackMode::Internal => "libmpv",
        PlaybackMode::External(ExternalPlayback::Delegated) => "Spotify Soloist",
        PlaybackMode::External(ExternalPlayback::Renderer { .. }) => "UPnP/DLNA",
    }
}

fn preparation_summary(item: &UpcomingPreparation) -> String {
    let status = match item.status {
        PreparationStatus::Waiting => crate::tr!("player.preparation-waiting"),
        PreparationStatus::Preparing => crate::tr!("player.preparation-running"),
        PreparationStatus::SourceReady => crate::tr!("player.preparation-source-ready"),
        PreparationStatus::AudioReady => crate::tr!("player.preparation-audio-ready"),
        PreparationStatus::Unavailable => crate::tr!("player.preparation-unavailable"),
    };
    crate::trf!(
        "player.preparation-summary",
        status,
        track = item.entry.track.localized_title()
    )
}

fn stream_summary(source: SoundSource, quality: Option<&AudioQuality>) -> String {
    quality.map_or_else(
        || source.label().to_owned(),
        |quality| format!("{} · {}", source.label(), quality.label()),
    )
}

pub(super) fn uncensored_badge(id: &'static str, cx: &App) -> Stateful<Div> {
    let label = crate::tr!("player.uncensored");
    let accent = rgb(if fluid_high_contrast(cx) {
        tokens::contrast::ACCENT
    } else {
        tokens::ACCENT
    });
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .h(px(15.))
        .px(px(space::XS))
        .border_1()
        .border_color(accent)
        .rounded(px(radius::CONTROL))
        .text_size(px(text::CAPTION))
        .line_height(px(12.))
        .text_color(accent)
        .child(label)
}

fn sound_icon(source: SoundSource) -> AnyElement {
    if let Some(provider) = source.provider() {
        provider_mark(provider, 13.).into_any_element()
    } else {
        let name = match source {
            SoundSource::LocalFile => IconName::FileAudio,
            SoundSource::Link => IconName::Link,
            _ => IconName::Download,
        };
        Icon::new(name)
            .pixel_size(px(13.))
            .color(secondary())
            .into_any_element()
    }
}
