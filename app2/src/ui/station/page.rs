#[cfg(feature = "capture")]
use gpui::Window;
use gpui::{AnyElement, Context, IntoElement, Role, div, prelude::*, px};
use guise::Variant;

use crate::{playback::Status, providers::ProviderId};

#[cfg(feature = "capture")]
use super::my_wave_target;
use super::{MY_WAVE, MusicTarget, Route};
use crate::ui::{
    MainView,
    assets::provider_mark,
    components::{
        Activate,
        content_state::{NoticeTone, inline_notice},
        music::fluid_cover,
    },
    design_system::{
        controls::ControlVariant,
        icons::{self, Glyph, GlyphState},
    },
    fluid_glass::{
        artwork::Seed,
        tokens::{radius, size, space, text},
    },
    music::heading,
    theme::secondary,
    workspace::{Page, pins::pin_of_object},
};

impl MainView {
    #[cfg(feature = "capture")]
    pub fn show_station_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.open_music_target(my_wave_target(None), window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn play_station_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.open_yandex_wave(None, window, cx);
    }

    #[cfg(feature = "capture")]
    pub fn station_semantics_for_capture(&self) -> serde_json::Value {
        let Route::Station(target) = self.workspace.routes.current() else {
            return serde_json::Value::Null;
        };
        let key = self.station_key(target);
        serde_json::json!({
            "title": station_title(target),
            "provider": target.object.provider.as_str(),
            "pin_available": pin_of_object(target).is_some(),
            "error": self.station.failure.as_ref().filter(|(failed, _)| failed == &key).map(|(_, error)| &error.message),
        })
    }

    pub(in crate::ui) fn station_view(&self, cx: &Context<Self>) -> AnyElement {
        let Route::Station(target) = self.workspace.routes.current() else {
            return div().into_any_element();
        };
        let key = self.station_key(target);
        let title = station_title(target);
        let player = self.player.read(cx);
        let entry = player.current();
        let active =
            self.station.active.as_ref().filter(|active| {
                active.key == key && entry.is_some_and(|entry| active.owns(entry))
            });
        let loading = self
            .station
            .starting
            .as_ref()
            .is_some_and(|starting| starting.key == key)
            || active.is_some() && self.player_snapshot.status == Status::Loading;
        let playing = active.is_some() && self.player_snapshot.status == Status::Playing;
        let paused = active.is_some() && self.player_snapshot.status == Status::Paused;
        let failure = self
            .station
            .failure
            .as_ref()
            .filter(|(failed, _)| failed == &key)
            .map(|(_, error)| error);
        let provider = target.object.provider;
        let controls = self.glass_controls(cx);
        let supported = provider.capabilities().station;
        let needs_sign_in = supported
            && (failure.is_some_and(|failure| failure.needs_sign_in)
                || self.station_needs_account(&key));
        let dislike_available =
            supported && !needs_sign_in && !loading && self.station_dislike_available(&key, cx);
        let show_refill = active.is_some() && self.station.refill.is_some();
        let back_to_home = !self.workspace.routes.can_step(false);
        let button_label = if playing {
            crate::tr!("action.pause")
        } else if paused {
            crate::tr!("action.continue")
        } else if failure.is_some() {
            crate::tr!("action.retry")
        } else {
            crate::tr!("action.listen")
        };
        let play_target = target.clone();
        let mut pin_target = target.clone();
        pin_target.title = title.clone();
        let pin = pin_of_object(&pin_target);
        let issue = if !supported {
            Some((crate::tr!("station.unsupported"), NoticeTone::Neutral))
        } else if let Some(failure) = failure {
            Some((failure.message.as_str(), NoticeTone::Warning))
        } else if needs_sign_in {
            Some((crate::tr!("station.sign-in-required"), NoticeTone::Neutral))
        } else {
            None
        };
        let current = entry.filter(|_| active.is_some());
        let provider_line = if provider == ProviderId::SoundCloud {
            crate::tr!("station.provider-selection")
        } else {
            crate::tr!("station.provider-station")
        };
        div()
            .id("station-page")
            .accessibility_id("station-page")
            .role(Role::Group)
            .aria_label(title.clone())
            .pt(px(space::MD))
            .flex()
            .flex_col()
            .gap(px(space::MD))
            .when(back_to_home, |page| {
                page.child(
                    icons::text_action(
                        "station-back-home",
                        crate::tr!("station.back-home"),
                        None,
                        false,
                        text::BODY,
                        30,
                        true,
                        cx,
                    )
                    .self_start()
                    .on_activate(cx.listener(|view, _, window, cx| {
                        view.show_music_page(Page::Home, window, cx);
                    })),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::LG))
                    .child(fluid_cover(
                        target.artwork.as_deref(),
                        Some(Seed::object(&target.object)),
                        72.,
                        radius::CONTROL,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::SM))
                                    .text_size(px(text::METADATA))
                                    .text_color(secondary())
                                    .child(provider_mark(target.object.provider, 18.))
                                    .child(div().min_w_0().truncate().child(format!(
                                        "{} · {provider_line}",
                                        provider.display_name()
                                    ))),
                            )
                            .child(
                                heading("station-title", title)
                                    .text_size(px(text::PAGE_TITLE_COMPACT))
                                    .line_clamp(2)
                                    .text_ellipsis(),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::SM))
                    .children(
                        (supported && (!needs_sign_in || loading || playing || paused)).then(
                            || {
                                let activate = cx.listener(move |view, _: &(), _, cx| {
                                    if playing || paused {
                                        view.player.update(cx, |bar, cx| {
                                            bar.command(cx, |playback| playback.toggle_pause())
                                        });
                                    } else {
                                        view.start_station(play_target.clone(), cx);
                                    }
                                });
                                icons::hero_play(
                                    "station-play",
                                    button_label,
                                    playing,
                                    size::LG,
                                    32,
                                    if loading {
                                        GlyphState::Loading
                                    } else {
                                        GlyphState::Rest
                                    },
                                    cx,
                                )
                                .when(!loading, |button| button.on_activate(activate))
                                .into_any_element()
                            },
                        ),
                    )
                    .children((needs_sign_in && !loading).then(|| {
                        let button = self
                            .provider_recovery_action("station-connect", provider, 35, cx)
                            .variant(Variant::Filled);
                        ControlVariant::DialogAction.dialog_button(button, controls)
                    }))
                    .children(pin.map(|pin| {
                        let pinned = self.is_pinned(&pin.id);
                        let label = if pinned {
                            crate::tr!("action.unpin")
                        } else {
                            crate::tr!("action.pin")
                        };
                        let notice = self.pin_status(&pin.id);
                        icons::secondary_action(
                            "station-pin",
                            label,
                            Some(Glyph::Pin),
                            pinned,
                            33,
                            true,
                            cx,
                        )
                        .when_some(notice, |button, status| button.aria_description(status))
                        .on_activate(
                            cx.listener(move |view, _, _, cx| view.toggle_pin(pin.clone(), cx)),
                        )
                        .into_any_element()
                    }))
                    .when(dislike_available, |toolbar| {
                        toolbar.child(
                            icons::text_action(
                                "station-dislike",
                                crate::tr!("station.less-like-this"),
                                None,
                                false,
                                text::BODY,
                                34,
                                true,
                                cx,
                            )
                            .on_activate(cx.listener(
                                move |view, _, _, cx| {
                                    view.dislike_station_track(&key, cx);
                                },
                            )),
                        )
                    }),
            )
            .children(current.map(|entry| {
                let artwork = entry.track.artwork.as_deref();
                let detail = entry.track.artist.as_str();
                div()
                    .id("station-current-track")
                    .role(Role::Group)
                    .aria_label(crate::tr!("station.current-track"))
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(space::SM))
                    .child(fluid_cover(
                        artwork,
                        Seed::track(&entry.track),
                        40.,
                        radius::THUMB,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .flex_col()
                            .gap(px(space::XS))
                            .child(
                                div()
                                    .text_size(px(text::CAPTION))
                                    .text_color(secondary())
                                    .child(crate::tr!("station.current-track")),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(text::TRACK_TITLE))
                                    .child(entry.track.localized_title().to_owned()),
                            )
                            .when(!detail.trim().is_empty(), |line| {
                                line.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(text::CAPTION))
                                        .text_color(secondary())
                                        .child(detail.to_owned()),
                                )
                            }),
                    )
            }))
            .children(issue.map(|(message, tone)| {
                inline_notice("station-status", message.to_owned(), tone, cx)
            }))
            .when(show_refill && issue.is_none(), |page| {
                page.child(inline_notice(
                    "station-refilling",
                    crate::tr!("station.refilling"),
                    NoticeTone::Neutral,
                    cx,
                ))
            })
            .into_any_element()
    }
}

fn station_title(target: &MusicTarget) -> String {
    if !target.title.trim().is_empty() {
        target.title.clone()
    } else if target.object.provider == ProviderId::YandexMusic && target.object.id == MY_WAVE {
        crate::tr!("home.my-wave").into()
    } else {
        crate::trf!(
            "station.provider-title",
            provider = target.object.provider.display_name()
        )
    }
}
