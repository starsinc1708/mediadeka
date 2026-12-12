use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, Role, SharedString, Stateful, Window, div,
    prelude::*, px, relative, rgb,
};

use crate::{
    music::library::LibraryGroup,
    playback::{CollectionKey, can_resolve},
    playlist::{Media, PlaylistKey},
    providers::ProviderId,
    storage::{CollectionRecord, PinnedObject, Store},
    ui::{
        assets::provider_mark,
        components::{
            entity_link,
            glass_control::Tone,
            music::{fluid_cover, time_label},
            track_row,
        },
        fluid_glass::{artwork::Seed, tokens},
        history::HistoryRow,
        playlist::navigation::{self, Destination},
        theme::{secondary, surface_border},
        workspace::{Route, Target, pins},
    },
};

use super::{Activate, FeedSource, Layout, MainView, button, content::section_title, fluid};

pub(super) struct Listening {
    pub spotlight: Option<Stateful<Div>>,
    pub continuation: Option<Stateful<Div>>,
    pub sections: Vec<Stateful<Div>>,
}

impl MainView {
    pub(super) fn home_listening(
        &self,
        visible: &[&FeedSource],
        layout: Layout,
        cx: &Context<Self>,
    ) -> Listening {
        let local = self.home.space.is_all() || self.home.space.is_local();
        let in_scope = |key| source_visible(key, visible, local);
        let mut sections = Vec::new();
        let unfinished: Vec<_> = self
            .history
            .collections
            .iter()
            .filter(|record| record.progress.resumable() && in_scope(record.key.connected_source()))
            .take(layout.quick_columns)
            .collect();
        let recent_count = if layout.editorial {
            layout.columns.min(6)
        } else {
            layout.quick_columns
        };
        let mut additional = unfinished.iter().copied().enumerate().peekable();
        let featured_collection = additional.next();
        let mut spotlight = featured_collection
            .map(|(index, record)| self.continue_tile(index, record, layout, true, cx));
        let continuation = (additional.peek().is_some()).then(|| {
            let stacked = !layout.editorial && layout.continuation_rail() && spotlight.is_some();
            let title = if stacked || layout.editorial {
                crate::tr!("home.resume-more")
            } else {
                crate::tr!("home.resume")
            };
            section("home-continue", title)
                .child(section_title(title))
                .child(tiles().when(stacked, |rail| rail.flex_col()).children(
                    additional.map(|(index, record)| {
                        self.continue_tile(index, record, layout, false, cx)
                    }),
                ))
        });

        let mut seen = Vec::new();
        let mut recent = self
            .history
            .rows()
            .iter()
            .filter(|row| {
                if !in_scope(row.key.connected_source()) || !can_resolve(&row.key, &row.track) {
                    return false;
                }
                let identity = RecentTrackKey::from_row(row);
                if seen.contains(&identity) {
                    return false;
                }
                seen.push(identity);
                true
            })
            .take(recent_count + usize::from(spotlight.is_none() && !layout.editorial))
            .peekable();
        if spotlight.is_none() && !layout.editorial {
            spotlight = recent
                .next()
                .map(|row| self.recent_track_tile(row, layout, true, cx));
        }
        let spotlight = spotlight.map(|tile| {
            if layout.editorial {
                let title = crate::tr!("home.resume");
                section("home-continue-featured", title)
                    .child(fluid::section_heading(
                        "home-continue-featured-title",
                        title,
                    ))
                    .child(tile)
            } else {
                tile
            }
        });
        let recent = recent.collect::<Vec<_>>();
        let mut collections = self
            .history
            .collections
            .iter()
            .filter(|record| {
                in_scope(record.key.connected_source())
                    && !unfinished
                        .iter()
                        .any(|displayed| displayed.key == record.key)
            })
            .take(recent_count.saturating_sub(recent.len()))
            .enumerate()
            .peekable();
        if !recent.is_empty() || collections.peek().is_some() {
            sections.push(
                section("home-recent", crate::tr!("home.recent"))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .child(section_title(crate::tr!("home.recent")))
                            .child(self.home_history_action(layout, cx)),
                    )
                    .child(
                        tiles()
                            .children(
                                recent
                                    .into_iter()
                                    .map(|row| self.recent_track_tile(row, layout, false, cx)),
                            )
                            .children(collections.map(|(index, record)| {
                                let key = record.key.clone();
                                let id = format!("home-recent-collection-{index}");
                                let target = collection_destination(record);
                                let visibility =
                                    self.prefetch_visibility_probe(target.iter().cloned());
                                let open = target.clone();
                                let label = crate::trf!("home.open-item", title = record.title);
                                let content = collection_tile(record);
                                let control = if layout.editorial {
                                    artwork_tile(id.clone(), label, layout, content)
                                } else {
                                    tile(id.clone(), label, layout, content)
                                };
                                let control = control.relative().children(visibility).on_activate(
                                    cx.listener(move |view, _, window, cx| {
                                        view.open_recent_collection(&key, open.clone(), window, cx);
                                    }),
                                );
                                entity_link::hint(control, &id, 38, target, cx)
                            })),
                    ),
            );
        }
        Listening {
            spotlight,
            continuation,
            sections,
        }
    }

    fn home_history_action(&self, layout: Layout, cx: &Context<Self>) -> Stateful<Div> {
        use crate::ui::design_system::controls::{ControlState, ControlVariant};
        let label = crate::tr!("home.open-history");
        let action = button("home-open-history", label, 39)
            .h(px(tokens::size::SM))
            .px(px(tokens::space::SM))
            .text_size(px(tokens::text::CAPTION))
            .child(label);
        ControlVariant::TextAction
            .paint(action, layout.glass, ControlState::default())
            .on_activate(cx.listener(|view, _, window, cx| {
                if !view.is_settings_login() && !view.disconnecting() {
                    view.navigate(Route::History, window, cx);
                }
            }))
    }

    pub(super) fn home_pinned_objects<'a>(
        &'a self,
        visible: &'a [&FeedSource],
        layout: Layout,
    ) -> impl Iterator<Item = &'a PinnedObject> {
        let local = self.home.space.is_all() || self.home.space.is_local();
        self.pins
            .items()
            .iter()
            .filter(move |pin| {
                let profile = (!pin.id.profile.is_empty()).then_some(pin.id.profile.as_str());
                source_visible(
                    pin.id.provider.map(|provider| (provider, profile)),
                    visible,
                    local,
                )
            })
            .take(if layout.editorial {
                if layout.short { 1 } else { 2 }
            } else {
                layout.quick_columns
            })
    }

    pub(super) fn home_pins(
        &self,
        visible: &[&FeedSource],
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let mut items = self.home_pinned_objects(visible, layout).peekable();
        items.peek()?;
        let title = crate::tr!("navigation.pinned");
        Some(
            section("home-pinned-shelf", title)
                .when(layout.editorial, |shelf| {
                    shelf.child(fluid::section_heading("home-pinned-title", title))
                })
                .when(!layout.editorial, |shelf| shelf.child(section_title(title)))
                .child(
                    tiles()
                        .when(layout.editorial, |row| row.flex_col().gap(px(4.)))
                        .children(items.map(|pin| {
                            let id = pin.id.clone();
                            let mut identity = DefaultHasher::new();
                            id.hash(&mut identity);
                            tile(
                                format!("home-pinned-card-{:x}", identity.finish()),
                                crate::trf!("home.open-item", title = pin.title),
                                layout,
                                Tile {
                                    title: &pin.title,
                                    detail: pins::kind_label(pin.id.kind),
                                    artwork: pin.artwork.as_deref(),
                                    fallback: pin
                                        .id
                                        .provider
                                        .is_none()
                                        .then(|| pin.id.object_id.parse::<i64>().ok())
                                        .flatten()
                                        .map(Seed::playlist),
                                    provider: pin.id.provider,
                                    label_elements: None,
                                },
                            )
                            .when(layout.editorial, |pin| pin.w_full())
                            .on_activate(cx.listener(
                                move |view, _, window, cx| {
                                    view.open_pinned(id.clone(), window, cx);
                                },
                            ))
                        })),
                ),
        )
    }

    fn recent_track_tile(
        &self,
        row: &HistoryRow,
        layout: Layout,
        featured: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = row.key.clone();
        let track = row.track.clone();
        let current = self.player.read(cx).recording_status(&key, &track);
        let visibility = self.prefetch_visibility_probe(
            navigation::track_target(&key, &track).map(Destination::Object),
        );
        let id = RecentTrackKey::from_row(row).element_id();
        let label = crate::trf!("home.play-item", title = track.title);
        let content = Tile {
            title: &track.title,
            detail: &track.artist,
            artwork: track.artwork.as_deref(),
            fallback: Seed::track(&track),
            provider: key.provider(),
            label_elements: Some((
                entity_link::track(
                    div().truncate(),
                    &format!("{id}-title"),
                    &key,
                    &track,
                    38,
                    cx,
                ),
                entity_link::artist_names(div(), &format!("{id}-artist"), &key, &track, 38, cx)
                    .into_any_element(),
            )),
        };
        let control = if featured {
            fluid::spotlight(
                button(id, label, 38),
                layout,
                content,
                crate::tr!("home.recent-badge"),
                crate::tr!("home.replay"),
                None,
                false,
            )
        } else if layout.editorial {
            artwork_tile(id, label, layout, content)
        } else {
            tile(id, label, layout, content)
        };
        let row_style = track_row::Style::new(cx, self.fluid_high_contrast(cx));
        row_style
            .surface(control, current.is_some())
            .when_some(current, |tile, status| {
                tile.aria_description(track_row::current_description(status))
            })
            .relative()
            .children(visibility)
            .on_activate(cx.listener(move |view, _, _, cx| {
                view.play_history_entry(key.clone(), track.clone(), cx)
            }))
    }

    fn continue_tile(
        &self,
        index: usize,
        record: &CollectionRecord,
        layout: Layout,
        featured: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let fraction = record.progress.fraction().clamp(0., 1.);
        let progress = format!("{}%", (fraction * 100.).floor() as u32);
        let position = time_label(record.progress.position_ms as f64 / 1000.);
        let key = record.key.clone();
        let pending = self
            .home
            .resume
            .as_ref()
            .is_some_and(|(requested, _)| requested == &key);
        let mut content = collection_tile(record);
        let credit = match &key {
            CollectionKey::LocalAlbum { artist, .. } => Some(artist.as_str()),
            CollectionKey::Playlist(key) if layout.editorial => self
                .history
                .rows()
                .iter()
                .find(|row| row.key == *key && !row.track.artist.trim().is_empty())
                .map(|row| row.track.artist.as_str()),
            CollectionKey::Playlist(_) => None,
        }
        .filter(|artist| !artist.trim().is_empty())
        .unwrap_or(content.detail);
        let detail = if pending {
            crate::tr!("home.restoring-position").to_owned()
        } else if featured {
            let track = record.progress.index + 1;
            crate::trf!(
                "home.listening-track-detail",
                detail = credit,
                track = track,
                position = position,
                progress = progress
            )
        } else {
            format!("{} · {progress}", content.detail)
        };
        content.detail = &detail;
        let id = format!("home-continue-{index}");
        let label = crate::trf!("home.resume-item", title = record.title, detail = detail);
        let target = collection_destination(record);
        let visibility = self.prefetch_visibility_probe(target.iter().cloned());
        let route_key = key.clone();
        let route_title = record.title.clone();
        let route = target.clone();
        let view = cx.weak_entity();
        let title_id = format!("{id}-title");
        content.label_elements = Some((
            entity_link::hint(
                entity_link::activate(
                    div().id(title_id.clone()).child(route_title.clone()),
                    crate::trf!("home.open-item", title = route_title),
                    38,
                    move |window, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.open_recent_collection(&route_key, route.clone(), window, cx);
                        });
                    },
                ),
                &title_id,
                38,
                target,
                cx,
            ),
            div().truncate().child(detail.clone()).into_any_element(),
        ));
        let color: gpui::Hsla = if self.fluid_high_contrast(cx) {
            rgb(tokens::contrast::ACCENT).into()
        } else {
            rgb(tokens::control::SLIDER_LEVEL).into()
        };
        let meter = div()
            .id(format!("home-continue-progress-{index}"))
            .accessibility_id(format!("home-continue-progress-{index}"))
            .role(Role::ProgressIndicator)
            .aria_label(crate::tr!("home.listening-progress"))
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value(f64::from(fraction) * 100.)
            .when(!featured || layout.editorial, |bar| {
                bar.absolute().bottom(px(5.)).left(px(52.)).right(px(9.))
            })
            .when(featured && !layout.editorial, |bar| {
                bar.w_full().max_w(px(240.))
            })
            .h(px(3.))
            .rounded_full()
            .bg(surface_border())
            .child(
                div()
                    .h_full()
                    .w(relative(fraction))
                    .rounded_full()
                    .bg(color),
            );
        let control = if featured && !layout.editorial {
            fluid::spotlight(
                button(id, label, 38),
                layout,
                content,
                crate::tr!("home.resume"),
                crate::tr!("action.continue"),
                Some(meter),
                pending,
            )
        } else {
            tile(id, label, layout, content)
                .relative()
                .when(featured, |tile| {
                    tile.w_full().child(
                        guise::Icon::new(if pending {
                            guise::IconName::LoaderCircle
                        } else {
                            guise::IconName::Play
                        })
                        .pixel_size(px(15.)),
                    )
                })
                .child(meter)
        };
        control
            .relative()
            .children(visibility)
            .when(pending, |control| {
                control
                    .aria_description(crate::tr!("home.restoring-position"))
                    .cursor_default()
            })
            .on_activate(cx.listener(move |view, _, _, cx| {
                view.resume_home_collection(key.clone(), cx);
            }))
    }

    fn open_recent_collection(
        &mut self,
        key: &CollectionKey,
        destination: Option<Destination>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(destination) = destination {
            self.follow_playlist_link(destination, window, cx);
        } else if let CollectionKey::LocalAlbum { title, artist } = key {
            self.open_library_group(
                LibraryGroup::Album {
                    title: title.clone(),
                    artist: artist.clone(),
                },
                window,
                cx,
            );
        }
    }

    fn resume_home_collection(&mut self, key: CollectionKey, cx: &mut Context<Self>) {
        if self.home.resume.is_some() {
            return;
        }
        let playing_before = self.player_snapshot.clone();
        let scope = self.home.space.clone();
        let target = key.clone();
        let job = cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || Store::open_default()?.collection_listening(key))
                .await;
            let _ = view.update(cx, |view, cx| {
                view.home.resume = None;
                cx.notify();
                if view.player_snapshot != playing_before
                    || view.home.space != scope
                    || view.music_page() != super::Page::Home
                {
                    return;
                }
                match result {
                    Ok(Some((plan, progress))) => {
                        let Some((home, _)) = view.state.home_view() else {
                            return;
                        };
                        if plan
                            .key
                            .connected_source()
                            .is_some_and(|(provider, profile)| {
                                !FeedSource::available(home).iter().any(|source| {
                                    source.provider == provider
                                        && source.profile.as_deref() == profile
                                })
                            })
                        {
                            return;
                        }
                        match &plan.key {
                            CollectionKey::Playlist(key) => view.ensure_playlist_favorites(key, cx),
                            CollectionKey::LocalAlbum { .. } => {
                                if let Some(entry) = progress
                                    .resume_index(&plan)
                                    .and_then(|index| plan.entries.get(index))
                                {
                                    view.ensure_playlist_favorites(&entry.playlist, cx);
                                }
                            }
                        }
                        view.player.update(cx, |bar, cx| {
                            bar.command(cx, |playback| {
                                playback.resume_collection(Arc::new(plan), progress)
                            });
                        });
                    }
                    _ => {
                        view.player.update(cx, |bar, cx| {
                            bar.show_notice(crate::tr!("home.resume-not-available").to_owned(), cx)
                        });
                    }
                }
            });
        });
        self.home.resume = Some((target, job));
        cx.notify();
    }
}

#[derive(PartialEq)]
struct RecentTrackKey<'a> {
    source: Option<(ProviderId, Option<&'a str>)>,
    media: Option<&'a Media>,
    fallback: Option<&'a str>,
}

impl<'a> RecentTrackKey<'a> {
    fn from_row(row: &'a HistoryRow) -> Self {
        let media = row.track.media.as_ref();
        Self {
            source: match media {
                Some(Media::File(_)) => None,
                _ => row.key.connected_source(),
            },
            media,
            fallback: media.is_none().then_some(row.track.id.as_str()),
        }
    }

    fn element_id(&self) -> String {
        let mut identity = DefaultHasher::new();
        self.source.hash(&mut identity);
        match self.media {
            Some(Media::File(path)) => (0u8, path).hash(&mut identity),
            Some(Media::Url(url)) => (1u8, url).hash(&mut identity),
            Some(Media::Provider { provider, id }) => (2u8, provider, id).hash(&mut identity),
            None => (3u8, self.fallback).hash(&mut identity),
        }
        format!("home-recent-track-{:x}", identity.finish())
    }
}

fn source_visible(
    source: Option<(ProviderId, Option<&str>)>,
    sources: &[&FeedSource],
    local: bool,
) -> bool {
    source.map_or(local, |(provider, profile)| {
        sources
            .iter()
            .any(|source| source.provider == provider && source.profile.as_deref() == profile)
    })
}

#[cfg(test)]
#[test]
fn overview_keeps_local_and_profile_content_in_their_spaces() {
    let spotify = FeedSource {
        provider: ProviderId::Spotify,
        profile: Some("first".into()),
    };
    assert!(source_visible(
        Some((ProviderId::Spotify, Some("first"))),
        &[&spotify],
        false
    ));
    assert!(!source_visible(
        Some((ProviderId::Spotify, Some("second"))),
        &[&spotify],
        false
    ));
    assert!(!source_visible(
        Some((ProviderId::Spotify, None)),
        &[&spotify],
        false
    ));
    assert!(!source_visible(None, &[&spotify], false));
    assert!(source_visible(None, &[], true));
}

fn collection_destination(record: &CollectionRecord) -> Option<Destination> {
    let CollectionKey::Playlist(key) = &record.key else {
        return None;
    };
    if let Some(Destination::Object(mut target)) = navigation::collection(key) {
        target.title.clone_from(&record.title);
        target.artwork.clone_from(&record.artwork);
        return Some(Destination::Object(target));
    }
    Some(Destination::Playlist(Target {
        key: key.clone(),
        name: record.title.clone(),
        artwork: record.artwork.clone(),
        link: None,
    }))
}

fn collection_tile(record: &CollectionRecord) -> Tile<'_> {
    Tile {
        title: &record.title,
        detail: if record.key.is_album() {
            crate::tr!("home.open-album")
        } else {
            crate::tr!("home.open-playlist")
        },
        artwork: record.artwork.as_deref(),
        fallback: match &record.key {
            CollectionKey::Playlist(PlaylistKey::Local(id)) => Some(Seed::playlist(*id)),
            CollectionKey::LocalAlbum { title, artist } => Seed::entry(
                &crate::music::library::EntryAction::LocalGroup(LibraryGroup::Album {
                    title: title.clone(),
                    artist: artist.clone(),
                }),
            ),
            _ => None,
        },
        provider: record.key.connected_source().map(|(provider, _)| provider),
        label_elements: None,
    }
}

pub(super) fn section(id: &'static str, title: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(title)
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
}

pub(super) fn tiles() -> Div {
    div().w_full().flex().flex_wrap().gap(px(9.))
}

pub(super) struct Tile<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    pub artwork: Option<&'a str>,
    pub fallback: Option<Seed>,
    pub provider: Option<ProviderId>,
    pub label_elements: Option<(AnyElement, AnyElement)>,
}

impl Tile<'_> {
    pub(super) fn labels(&mut self) -> (AnyElement, AnyElement) {
        self.label_elements.take().unwrap_or_else(|| {
            (
                div()
                    .truncate()
                    .child(self.title.to_owned())
                    .into_any_element(),
                div()
                    .truncate()
                    .child(self.detail.to_owned())
                    .into_any_element(),
            )
        })
    }
}

pub(super) fn tile(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    layout: Layout,
    content: Tile<'_>,
) -> Stateful<Div> {
    let tile = tile_base(id, label, layout, content);
    layout.glass.paint(tile, Tone::Quiet)
}

pub(super) fn artwork_tile(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    layout: Layout,
    mut content: Tile<'_>,
) -> Stateful<Div> {
    let (title, detail) = content.labels();
    let label: SharedString = label.into();
    let label = if let Some(provider) = content.provider {
        crate::trf!(
            "home.item-with-provider",
            item = label,
            provider = provider.display_name()
        )
        .into()
    } else {
        label
    };
    let edge = layout.card_width.min(145.);
    let control = button(id, label, 38)
        .w(px(edge))
        .flex_none()
        .min_w_0()
        .flex_col()
        .items_start()
        .gap(px(6.))
        .rounded(px(8.))
        .p(px(4.))
        .child(fluid_cover(
            content.artwork,
            content.fallback,
            (edge - 8.).max(1.),
            6.,
        ))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(tokens::text::BODY))
                                .child(title),
                        )
                        .children(
                            content
                                .provider
                                .map(|provider| provider_mark(provider, 14.)),
                        ),
                )
                .when(!content.detail.is_empty(), |row| {
                    row.child(
                        div()
                            .truncate()
                            .text_size(px(tokens::text::CAPTION))
                            .text_color(secondary())
                            .child(detail),
                    )
                }),
        );
    layout.glass.paint(control, Tone::Quiet)
}

pub(super) fn tile_base(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    layout: Layout,
    mut content: Tile<'_>,
) -> Stateful<Div> {
    let (title_label, detail_label) = content.labels();
    button(id, label, 38)
        .w(px(layout.quick_width))
        .h(px(if layout.short { 45. } else { 55. }))
        .flex_none()
        .min_w_0()
        .gap(px(8.))
        .px(px(7.))
        .rounded(px(8.))
        .child(fluid_cover(
            content.artwork,
            content.fallback,
            if layout.short { 32. } else { 36. },
            5.,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tokens::PRIMARY))
                        .text_size(px(tokens::text::BODY))
                        .child(title_label),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(secondary())
                        .child(detail_label),
                ),
        )
        .children(
            content
                .provider
                .map(|provider| provider_mark(provider, 14.)),
        )
}
