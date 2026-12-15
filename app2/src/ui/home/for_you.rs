mod daily;

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, px, rgb};

use crate::{
    music::{ObjectKind, ObjectRef, recommendations::daily::Category},
    providers::ProviderId,
    state::HomeView,
    storage::PanelTab,
    ui::{
        components::{
            entity_link,
            glass_control::Tone,
            music::{fluid_cover, time_label},
        },
        design_system::{
            controls::{ControlState, ControlVariant},
            icons::{Glyph, animated_glyph},
        },
        fluid_glass::{
            artwork::Seed,
            tokens::{SECONDARY, contrast, size, space, text},
        },
        panel,
        playlist::{navigation, popup::MenuKind},
        theme::secondary,
        workspace::{MusicTarget, Page},
    },
};

use super::{
    Activate, FeedSource, Layout, MainView, button,
    listening::{Tile, cover_card, section},
    open_track,
};

const PER_SOURCE: usize = 2;
const MAX_SERVICE_CARDS: usize = 4;
pub(super) const QUEUE_ORDER: isize = 38;
const QUEUE: &str = "home-for-you-queue";

impl MainView {
    pub(super) fn home_for_you(
        &self,
        visible: &[&FeedSource],
        active: &FeedSource,
        home: &HomeView,
        refreshing: bool,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let enabled = self.home_personalization_enabled();
        let sources = if enabled { visible } else { &[] };
        let wave = sources
            .iter()
            .copied()
            .find(|source| source.provider == ProviderId::YandexMusic && source.profile.is_some());
        let recommendations = enabled
            .then(|| {
                self.home_recommendation_controls(
                    visible,
                    active,
                    home,
                    refreshing,
                    layout.short,
                    cx,
                )
            })
            .flatten();
        let mut candidates =
            sources
                .iter()
                .filter(|source| {
                    source.profile.is_some() && source.provider.capabilities().recommendations
                })
                .flat_map(|source| {
                    let feed = self.home.feeds.get(source, active, home, refreshing);
                    let mut seen = HashSet::new();
                    feed.snapshot()
                        .into_iter()
                        .flat_map(move |snapshot| {
                            snapshot.home.items.iter().enumerate().filter_map(
                                move |(index, item)| {
                                    let object = ObjectRef::from_item(source.provider, item)?;
                                    let built_in_wave = wave == Some(*source)
                                        && object.kind == ObjectKind::Station
                                        && object.id == crate::music::station::MY_WAVE;
                                    (!built_in_wave
                                        && (object.kind == ObjectKind::Station
                                            || object.kind == ObjectKind::Playlist
                                                && crate::providers::personal_mix(
                                                    &snapshot.home,
                                                    source.provider,
                                                    index,
                                                )))
                                    .then_some((*source, item, object))
                                },
                            )
                        })
                        .filter(move |(_, _, object)| seen.insert(object.clone()))
                        .take(PER_SOURCE)
                })
                .take(MAX_SERVICE_CARDS - usize::from(wave.is_some()))
                .peekable();
        let status = enabled
            .then(|| {
                self.home
                    .mix
                    .status_below_wave(layout.short && recommendations.is_some(), cx)
            })
            .flatten();
        let context = enabled
            .then(|| self.home_recommendation_context(visible, layout.short, cx))
            .flatten();
        let saved_mix = self.home_save_mix(cx);
        let daily_mix = enabled
            .then(|| self.home_personal_mix_section(Category::Daily, layout, cx))
            .flatten();
        let library_shelves = self.home_local_mix_shelves(layout, cx);
        if recommendations.is_none()
            && saved_mix.is_none()
            && daily_mix.is_none()
            && library_shelves.is_none()
            && context.is_none()
            && wave.is_none()
            && candidates.peek().is_none()
            && status.is_none()
            && (enabled || self.player.read(cx).queue_len() == 0 && !self.panel_is_open_on_queue())
        {
            return None;
        }
        let bar = self.player.read(cx);
        let next = bar.upcoming().next();
        let card_edge = service_edge(layout.content_width, layout.viewport_height);
        let queue_count = bar.queue_len();
        let queue_label = crate::trf!("home.queue-count", count = queue_count);
        let wave = wave.map(|source| {
            let profile = source.profile.clone();
            let wave = cover_card(
                "home-yandex-wave",
                crate::tr!("home.my-wave-start"),
                layout,
                Tile {
                    title: crate::tr!("home.my-wave"),
                    detail: crate::tr!("home.play-station"),
                    artwork: None,
                    fallback: Some(Seed::scene(
                        "station",
                        &[source.provider.as_str(), crate::music::station::MY_WAVE],
                    )),
                    provider: Some(source.provider),
                    label_elements: None,
                },
                card_edge,
            );
            wave.on_activate(cx.listener(move |view, _, window, cx| {
                if !view.home_personalization_enabled() {
                    return;
                }
                view.open_yandex_wave(profile.clone(), window, cx);
                view.reveal_home_station_launch(window, cx);
            }))
        });
        let has_collections = wave.is_some() || candidates.peek().is_some();
        let cards = candidates.map(|(source, item, object)| {
            let mut identity = DefaultHasher::new();
            (&object, source.profile.as_deref()).hash(&mut identity);
            let id = format!("home-for-you-card-{:x}", identity.finish());
            let source = source.clone();
            let item = item.clone();
            let kind = object.kind;
            let target = MusicTarget {
                object,
                profile: source.profile.clone(),
                title: item.title.clone(),
                artwork: item.artwork.clone(),
            };
            cover_card(
                id,
                format!("{} · {}", kind.label(), item.title),
                layout,
                Tile {
                    title: &item.title,
                    detail: if kind == ObjectKind::Station {
                        crate::tr!("home.play-station")
                    } else {
                        crate::tr!("home.personal-mix")
                    },
                    artwork: item.artwork.as_deref(),
                    fallback: Some(Seed::object(&target.object)),
                    provider: Some(source.provider),
                    label_elements: None,
                },
                card_edge,
            )
            .on_activate(cx.listener(move |view, _, window, cx| {
                if !view.home_personalization_enabled() {
                    return;
                }
                if kind == ObjectKind::Station {
                    if view
                        .state
                        .home_view()
                        .is_some_and(|(home, _)| FeedSource::available(home).contains(&source))
                    {
                        view.open_and_start_station(target.clone(), window, cx);
                        view.reveal_home_station_launch(window, cx);
                    }
                } else {
                    open_track(&source, item.clone(), view, window, cx);
                }
            }))
        });
        let preview = next.map(|entry| crate::trf!("home.queue-next", title = entry.track.title));
        let material = layout.glass;
        let open = self.panel_is_open_on_queue();
        let detail = rgb(if material.contrast() {
            contrast::SECONDARY
        } else {
            SECONDARY
        });
        let control = button(QUEUE, queue_label, QUEUE_ORDER)
            .track_focus(&self.home.queue_focus)
            .h(px(size::SM))
            .flex_none()
            .gap(px(space::SM))
            .px(px(space::SM))
            .text_size(px(text::METADATA))
            .child(animated_glyph(QUEUE, Glyph::Queue, open, 16., None, cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("home.queue")),
            )
            .child(
                div()
                    .min_w(px(space::LG))
                    .text_right()
                    .text_color(detail)
                    .child(queue_count.to_string()),
            );
        let queue_control = ControlVariant::TextAction
            .paint(
                control,
                material,
                ControlState {
                    active: open,
                    expanded: open,
                    ..ControlState::default()
                },
            )
            .on_toggle(
                open,
                cx.listener(|view, _, window, cx| {
                    if !view.panel_is_open_on_queue() {
                        window.focus(&view.home.queue_focus, cx);
                    }
                    view.toggle_queue_panel_from_home(window, cx);
                }),
            )
            .into_any_element();
        let group =
            section("home-for-you", crate::tr!("home.for-you")).gap(px(layout.section_gap()));
        #[cfg(feature = "capture")]
        let group = group
            .relative()
            .child(self.track_home_section_origin(self.home.for_you_origin.clone()));
        let rail = queue_rail(
            layout.content_width,
            layout.short,
            open,
            next.is_some() && recommendations.is_some(),
        );
        let queue = (queue_count > 0 || open).then(|| {
            let row = div()
                .w_full()
                .min_w_0()
                .flex()
                .gap(px(space::SM))
                .items_center()
                .justify_between()
                .when(rail, |row| {
                    let title = if bar.current_entry().is_some() {
                        crate::tr!("home.now-and-next")
                    } else {
                        crate::tr!("home.up-next")
                    };
                    row.child(super::fluid::section_heading("home-up-next-title", title))
                })
                .when(!rail && !open, |row| {
                    row.children(preview.map(queue_preview))
                })
                .child(queue_control);
            if !rail {
                return row.into_any_element();
            }
            div()
                .id("home-queue-preview")
                .accessibility_id("home-queue-preview")
                .role(Role::Group)
                .aria_label(crate::tr!("home.queue"))
                .flex()
                .flex_col()
                .w(px((layout.content_width * 0.32).clamp(282., 420.)))
                .min_w_0()
                .flex_none()
                .gap(px(space::MD))
                .child(row)
                .children(
                    bar.current_entry()
                        .into_iter()
                        .chain(bar.upcoming())
                        .enumerate()
                        .map(|(offset, entry)| {
                            let index = (bar.current_index().unwrap_or_default() + offset)
                                % queue_count.max(1);
                            let kind = bar
                                .queued(index)
                                .filter(|(_, queued)| std::ptr::eq(*queued, entry))
                                .map(|(id, _)| MenuKind::QueueTrack {
                                    index,
                                    id,
                                    revision: bar.queue_revision(),
                                    removable: false,
                                });
                            self.home_preview_track(entry, offset, kind, cx)
                        }),
                )
                .into_any_element()
        });
        let hero = recommendations.map(|controls| {
            let lead = div()
                .id("home-for-you-hero")
                .relative()
                .flex()
                .flex_col()
                .justify_center()
                .min_w_0()
                .min_h(px(if layout.short { 144. } else { 216. }))
                .overflow_hidden()
                .rounded(px(11.))
                .border_1()
                .p(px(if layout.short { space::MD } else { space::XL }))
                .when(rail, |lead| lead.flex_1())
                .when(!rail, |lead| lead.w_full());
            let width = if rail {
                layout.content_width * 0.65
            } else {
                layout.content_width
            };
            super::editorial::wave_surface(lead, layout, width, cx).child(controls.relative())
        });
        Some(
            group
                .when(hero.is_some() || queue.is_some(), |group| {
                    group.child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(if rail { space::XL } else { space::SM }))
                            .when(!rail, |row| row.flex_col())
                            .children(hero)
                            .children(queue),
                    )
                })
                .children(status)
                .children(saved_mix)
                .children(context)
                .children(daily_mix)
                .children(library_shelves)
                .when(has_collections, |group| {
                    group.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::MD))
                            .child(super::fluid::section_heading(
                                "home-for-you-collections-title",
                                crate::tr!("home.discovery-services"),
                            ))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(space::MD))
                                    .children(wave)
                                    .children(cards),
                            ),
                    )
                }),
        )
    }

    fn home_local_mix_shelves(&self, layout: Layout, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let categories = [
            Category::RecentlyAdded,
            Category::OnRepeat,
            Category::ForgottenFavorites,
            Category::FavoriteArtists,
            Category::WeeklyDiscoveries,
        ];
        let shelves = categories
            .into_iter()
            .filter(|&category| {
                self.home_personalization_enabled()
                    || category == Category::RecentlyAdded && self.home_personalization_known_off()
            })
            .filter_map(|category| self.home_personal_mix_section(category, layout, cx))
            .collect::<Vec<_>>();
        if shelves.is_empty() {
            return None;
        }
        let title = crate::tr!("home.local-mix-shelves");
        let columns = usize::from(layout.content_width >= 740.) + 1;
        let mut shelves = shelves.into_iter();
        let rows = std::iter::from_fn(|| {
            let cards = shelves.by_ref().take(columns).collect::<Vec<_>>();
            (!cards.is_empty()).then(|| {
                div()
                    .w_full()
                    .flex()
                    .gap(px(space::SM))
                    .children(cards.into_iter().map(|card| {
                        let card = card
                            .w_full()
                            .min_w_0()
                            .rounded(px(8.))
                            .p(px(if layout.short { space::SM } else { space::MD }));
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(layout.glass.paint(card, Tone::Quiet))
                    }))
            })
        });
        Some(
            section("home-local-mix-shelves", title)
                .child(super::fluid::section_heading(
                    "home-local-mix-shelves-title",
                    title,
                ))
                .children(rows),
        )
    }

    fn reveal_home_station_launch(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.music_page() != Page::Station {
            return;
        }
        self.focus_workspace_page();
        if panel::inline(window) {
            self.open_panel(PanelTab::Queue, false, window, cx);
        }
    }

    fn home_preview_track(
        &self,
        entry: &crate::playback::QueueEntry,
        offset: usize,
        kind: Option<MenuKind>,
        cx: &Context<Self>,
    ) -> Div {
        let track = &entry.track;
        let order = QUEUE_ORDER + 1 + offset as isize;
        let id = format!("home-queue-track-{offset}");
        let title = entity_link::text(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(text::BODY)),
            &id,
            &track.title,
            navigation::track_destination(&entry.playlist, track),
            order,
            cx,
        );
        let attribution = entity_link::artist_list(
            div()
                .min_w_0()
                .text_size(px(text::METADATA))
                .text_color(secondary()),
            &format!("{id}-artist"),
            order,
            navigation::artists(&entry.playlist, track),
            |node, id, name, target, order| {
                entity_link::text(node, id, name, Some(target), order, cx)
            },
        );
        queue_track(entry, title, attribution).when_some(kind, |row, kind| {
            row.child(self.like_control(format!("{id}-like"), order, &entry.playlist, track, cx))
                .child(self.playlist_menu_trigger(
                    format!("{id}-menu"),
                    crate::trf!("track.actions-title", title = track.title),
                    guise::IconName::Ellipsis,
                    order,
                    kind,
                    cx,
                ))
        })
    }
}

fn queue_preview(title: String) -> Stateful<Div> {
    div()
        .id("home-for-you-next")
        .accessibility_id("home-for-you-next")
        .role(Role::Label)
        .aria_value(title.clone())
        .min_w_0()
        .truncate()
        .text_size(px(12.))
        .text_color(secondary())
        .child(title)
}

fn queue_rail(width: f32, short: bool, open: bool, has_preview: bool) -> bool {
    width >= 768. && !short && !open && has_preview
}

fn service_edge(width: f32, height: f32) -> f32 {
    let columns = if width >= 600. {
        4.
    } else if width >= 270. {
        2.
    } else {
        1.
    };
    ((width - space::MD * (columns - 1.)) / columns)
        .floor()
        .clamp(16., (height - 650.).clamp(144., 304.))
}

fn queue_track(
    entry: &crate::playback::QueueEntry,
    title: gpui::AnyElement,
    attribution: Div,
) -> Div {
    let track = &entry.track;
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::MD))
        .child(fluid_cover(
            track.artwork.as_deref(),
            Some(Seed::queue_track(&entry.playlist, track)),
            46.,
            6.,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(title)
                .child(attribution),
        )
        .children(track.duration.map(|duration| {
            div()
                .flex_none()
                .text_size(px(text::METADATA))
                .text_color(secondary())
                .child(time_label(duration as f64))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upcoming_tracks_need_room_and_a_closed_queue() {
        assert!(queue_rail(1272., false, false, true));
        assert!(queue_rail(800., false, false, true));
        assert!(!queue_rail(650., false, false, true));
        assert!(!queue_rail(1000., true, false, true));
        assert!(!queue_rail(1272., false, true, true));
        assert!(!queue_rail(1272., false, false, false));
    }

    #[test]
    fn service_covers_fit_the_available_width() {
        assert_eq!(service_edge(1132., 850.), 200.);
        assert_eq!(service_edge(680., 400.), 144.);
        for (width, columns) in [(255., 1.), (480., 2.), (600., 4.), (1272., 4.)] {
            let edge = service_edge(width, 1080.);
            assert!(edge * columns + space::MD * (columns - 1.) <= width);
            assert!((140. ..=304.).contains(&edge));
        }
    }
}
