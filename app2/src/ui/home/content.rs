mod shelf;

use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, IntoElement, Role, SharedString, Stateful, div,
    prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use crate::{
    music::{ObjectKind, ObjectRef},
    providers::{ErrorKind, Home, HomeItem, HomeSection, HomeSectionPage, ProviderId},
    state::{HomeContent, HomeView, Issue},
    ui::{
        assets::provider_mark,
        components::{
            entity_link,
            glass_control::{Material, Tone},
            music::card_title,
            track_row,
        },
        design_system::controls::ControlVariant,
        fluid_glass::{artwork as fluid_artwork, tokens},
        music::detail::hero_motion::{cover_span, shared_artwork},
        playlist::navigation::Destination,
        theme::secondary,
        workspace::MusicTarget,
    },
};

use super::{Activate, Feed, FeedContext, Layout, MainView, button, open_track, openable};
use shelf::ShelfSurface;

const CARD_LABEL_HEIGHT: f32 = 50.;
const RELEASE_LABEL_HEIGHT: f32 = 56.;
const COLLECTION_LABEL_HEIGHT: f32 = 46.;

#[derive(Clone, Copy)]
enum ItemStyle {
    Card,
    Artist,
    Release,
    Collection,
    Quick,
    Row,
}

impl ItemStyle {
    fn square_cover(self) -> bool {
        matches!(
            self,
            Self::Card | Self::Artist | Self::Release | Self::Collection
        )
    }

    fn label_height(self) -> f32 {
        match self {
            Self::Release => RELEASE_LABEL_HEIGHT,
            Self::Collection => COLLECTION_LABEL_HEIGHT,
            _ => CARD_LABEL_HEIGHT,
        }
    }
}

impl MainView {
    pub(super) fn music_content(
        &self,
        view: &HomeView,
        source: FeedContext<'_>,
        feed: Feed<'_>,
        layout: Layout,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        if feed.cold() {
            return super::skeleton::loading(
                layout,
                Some(source.provider),
                (!self.reduced_motion).then(|| self.presentation_time()),
            )
            .into_any_element();
        }
        let collection = feed.snapshot().map(|snapshot| &snapshot.home);
        let mut content = section();
        content = if source.provider == ProviderId::SoundCloud {
            content.child(self.soundcloud_home(collection, source, layout, cx))
        } else {
            content.child(self.feed(collection, source, ShelfSurface::Home, layout, cx))
        };
        content
            .children(home_switch_notice(view, self.home_notice_rule(cx)))
            .children(self.feed_notice(source, feed, cx))
            .when(
                feed.issue().is_none() && collection.is_some_and(|home| home.items.is_empty()),
                |body| {
                    body.child(crate::ui::components::content_state::empty_state(
                        "home-empty-tracks",
                        crate::tr!("home.feed-empty"),
                        None,
                        IconName::Music2,
                        cx,
                    ))
                },
            )
            .into_any_element()
    }

    pub(super) fn combined_music_content(
        &self,
        view: &HomeView,
        mut feeds: Vec<(FeedContext<'_>, Feed<'_>)>,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Div {
        feeds.sort_unstable_by_key(|(source, _)| (source.provider, source.profile));
        let has_content = feeds.iter().any(|(_, feed)| {
            feed.snapshot()
                .is_some_and(|snapshot| !snapshot.home.items.is_empty())
        });
        let cold = feeds.iter().any(|(_, feed)| feed.cold());
        let known_empty = !feeds.is_empty()
            && feeds.iter().all(|(_, feed)| {
                feed.issue().is_none() && feed.snapshot().is_some_and(|s| s.home.items.is_empty())
            });
        let switches = home_switch_notice(view, self.home_notice_rule(cx));
        let notices = self.home_feed_notices(&feeds, cx);
        if cold && !has_content {
            return section()
                .children(switches)
                .children(notices)
                .child(super::skeleton::loading(
                    layout,
                    None,
                    (!self.reduced_motion).then(|| self.presentation_time()),
                ));
        }
        section()
            .child(
                self.combined_feed(
                    feeds
                        .iter()
                        .filter_map(|(source, feed)| Some((*source, &feed.snapshot()?.home))),
                    layout,
                    cx,
                ),
            )
            .children(switches)
            .children(notices)
            .when(known_empty && !has_content, |body| {
                body.child(crate::ui::components::content_state::empty_state(
                    "home-empty-tracks",
                    crate::tr!("home.feeds-empty"),
                    Some(crate::tr!("home.feeds-empty-help")),
                    guise::IconName::Music2,
                    cx,
                ))
            })
    }

    /// SoundCloud keeps the platform's own shelf order: recommendations,
    /// the subscription feed and the library shelves.
    fn soundcloud_home(
        &self,
        collection: Option<&Home>,
        source: FeedContext<'_>,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Div {
        let activity = collection.is_some_and(soundcloud_activity_visible);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(layout.section_gap()))
            .child(self.feed(collection, source, ShelfSurface::SoundCloudHome, layout, cx))
            .when(activity, |body| {
                body.children(
                    collection
                        .map(|home| soundcloud_activity(self, home, source, layout.glass, cx)),
                )
            })
            .child(self.feed(
                collection,
                source,
                ShelfSurface::SoundCloudLibrary,
                layout,
                cx,
            ))
    }

    pub(super) fn home_feed_notices(
        &self,
        feeds: &[(FeedContext<'_>, Feed<'_>)],
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let partial = feeds.iter().any(|(_, feed)| feed.snapshot().is_some())
            && feeds
                .iter()
                .any(|(_, feed)| feed.issue().is_some() && feed.snapshot().is_none());
        let mut notices = Vec::new();
        if partial && feeds.len() > 1 {
            notices.push(notice(
                "home-sources-partial".into(),
                crate::tr!("home.discovery-partial").into(),
                self.home_notice_rule(cx),
            ));
        }
        notices.extend(
            feeds
                .iter()
                .enumerate()
                .filter_map(|(index, (source, feed))| {
                    self.feed_notice_with_id(*source, *feed, Some(index), cx)
                }),
        );
        notices
    }

    fn feed_notice(
        &self,
        source: FeedContext<'_>,
        feed: Feed<'_>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        self.feed_notice_with_id(source, feed, None, cx)
    }

    fn feed_notice_with_id(
        &self,
        source: FeedContext<'_>,
        feed: Feed<'_>,
        index: Option<usize>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let issue = feed.issue()?;
        let friendly = friendly_issue(issue);
        let (id, detail) = match feed.content? {
            HomeContent::Partial { .. } => (
                "home-partial-notice",
                crate::trf!("home.partial-refresh", issue = friendly),
            ),
            HomeContent::Cached { .. } => (
                "home-cache-notice",
                crate::trf!("home.cached-refresh", issue = friendly),
            ),
            _ => ("home-empty-notice", friendly.to_owned()),
        };
        let is_combined = source.combined;
        let (id, detail) = match index {
            Some(index) if is_combined => (
                format!("{id}-{}-{index}", source.provider.as_str()),
                format!("{} · {detail}", source.provider.display_name()),
            ),
            _ => (id.to_owned(), detail),
        };
        let retry = source.key();
        let reconnect = retry.profile.is_some()
            && matches!(issue, Issue::Provider(error) if error.needs_sign_in());
        let label = if reconnect {
            crate::tr!("home.reconnect")
        } else {
            crate::tr!("action.retry")
        };
        let accessible_name = if is_combined {
            format!("{label} · {}", source.provider.display_name())
        } else {
            label.to_owned()
        };
        let retry_id = index.filter(|_| is_combined).map_or_else(
            || "home-retry".to_owned(),
            |i| format!("home-retry-{}-{i}", source.provider.as_str()),
        );
        Some(notice(id, detail, self.home_notice_rule(cx)).when(
            !feed.refreshing && (reconnect || feed.can_refresh()),
            |row| {
                row.child(
                    ControlVariant::TextAction
                        .text_button(
                            guise::Button::new(SharedString::from(retry_id), label)
                                .variant(guise::Variant::Default)
                                .accessible_name(accessible_name)
                                .size(guise::Size::Xs)
                                .tab_order(31),
                            self.glass_controls(cx),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if reconnect {
                                view.show_music_page(
                                    crate::ui::workspace::Page::Settings,
                                    window,
                                    cx,
                                );
                                view.open_settings_connection(retry.provider, window, cx);
                            } else {
                                view.refresh_home_source(retry.clone(), cx);
                            }
                        })),
                )
            },
        ))
    }

    fn home_notice_rule(&self, cx: &Context<Self>) -> Hsla {
        rgb(if self.fluid_high_contrast(cx) {
            tokens::contrast::RULE
        } else {
            tokens::RULE
        })
        .into()
    }
}

fn home_switch_notice(view: &HomeView, rule: Hsla) -> Option<Div> {
    view.switch_issue.as_ref().map(|issue| {
        notice(
            "home-switch-notice".into(),
            friendly_issue(issue).into(),
            rule,
        )
    })
}

fn friendly_issue(issue: &Issue) -> &'static str {
    match issue {
        Issue::Provider(error) if error.needs_sign_in() => crate::tr!("home.discovery-sign-in"),
        Issue::Provider(error) => match &error.kind {
            ErrorKind::Network => crate::tr!("home.discovery-offline"),
            ErrorKind::RateLimited { .. } => crate::tr!("home.discovery-rate-limit"),
            _ => crate::tr!("home.discovery-unavailable"),
        },
        Issue::Storage(_) => crate::tr!("home.discovery-storage-error"),
    }
}

fn notice(id: String, detail: String, rule: Hsla) -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .pl(px(10.))
        .py(px(4.))
        .border_l_1()
        .border_color(rule)
        .child(label(SharedString::from(id), detail).min_w_0().flex_1())
}

fn section_items<'a>(home: &'a Home, group: &HomeSection) -> Option<&'a [HomeItem]> {
    home.items
        .get(group.start..group.start.checked_add(group.len)?)
}

/// The subscription feed appears on the SoundCloud home when it has tracks.
/// An empty collection is announced once by the common empty label instead.
fn soundcloud_activity_visible(home: &Home) -> bool {
    if home.sections.is_empty() {
        !home.items.is_empty()
    } else {
        home.sections
            .iter()
            .any(|section| section.page == HomeSectionPage::Activity && section.len > 0)
    }
}

fn soundcloud_activity(
    view: &MainView,
    home: &Home,
    source: FeedContext<'_>,
    glass: Material,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    let legacy = home
        .sections
        .is_empty()
        .then_some(home.items.iter().enumerate())
        .into_iter()
        .flatten();
    let tracks = home
        .sections
        .iter()
        .filter(|group| group.page == HomeSectionPage::Activity)
        .filter_map(|group| section_items(home, group).map(|items| (group.start, items)))
        .flat_map(|(start, items)| {
            items
                .iter()
                .enumerate()
                .map(move |(offset, item)| (start + offset, item))
        });
    section()
        .id("home-activity-feed")
        .accessibility_id("home-activity-feed")
        .role(Role::Group)
        .aria_label(crate::tr!("home.soundcloud-activity"))
        .child(
            section_title(crate::tr!("home.soundcloud-activity"))
                .id("home-activity-title")
                .accessibility_id("home-activity-title")
                .role(Role::Heading)
                .aria_label(crate::tr!("home.soundcloud-activity")),
        )
        .children(legacy.chain(tracks).map(|(index, track)| {
            track_item(
                view,
                source,
                index,
                track,
                (ItemStyle::Row, glass),
                true,
                cx,
            )
        }))
}

fn section() -> Div {
    div().w_full().flex().flex_col().gap(px(9.))
}

pub(super) fn section_title(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(px(tokens::text::SECTION_TITLE))
        .line_height(px(28.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

fn label(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    let text = text.into();
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(secondary())
        .child(text)
}

fn track_item(
    view: &MainView,
    source: FeedContext<'_>,
    index: usize,
    item: &HomeItem,
    (style, glass): (ItemStyle, Material),
    interactive: bool,
    cx: &Context<MainView>,
) -> AnyElement {
    let identity = source.id("home-item", index);
    let order = (40 + index) as isize;
    let object = ObjectRef::from_item(source.provider, item);
    let current = object.as_ref().and_then(|object| {
        view.player
            .read(cx)
            .catalogue_track_status(object, source.profile)
    });
    let origin_span = interactive
        .then_some(object.as_ref())
        .flatten()
        .filter(|object| {
            matches!(
                object.kind,
                ObjectKind::Album | ObjectKind::Artist | ObjectKind::Playlist | ObjectKind::Track
            )
        })
        .map(|_| cover_span(("home-feed-artwork", &identity, &item.id)));
    let opens_page = openable(source.provider, item);
    let _card = style.square_cover();
    let body = track_layout(source, index, item, style, opens_page, origin_span);
    let control = if !interactive {
        div().id(identity.clone()).border_1()
    } else if opens_page {
        let item = item.clone();
        let origin = source.key();
        let control =
            button(identity.clone(), item.title.clone(), order).aria_description(crate::trf!(
                "home.open-in-app",
                provider = source.provider.display_name()
            ));
        glass
            .paint(control, Tone::Quiet)
            .on_activate(cx.listener(move |view, _, window, cx| {
                if let Some(span) = origin_span {
                    view.navigate_from_artwork(span, window, cx, |view, window, cx| {
                        open_track(&origin, item.clone(), view, window, cx)
                    });
                } else {
                    open_track(&origin, item.clone(), view, window, cx)
                }
            }))
    } else {
        div()
            .id(identity.clone())
            .accessibility_id(identity.clone())
            .role(Role::ListItem)
            .aria_label(item.title.clone())
            .border_1()
    };
    let row_style = track_row::Style::new(cx, view.fluid_high_contrast(cx));
    let control = row_style
        .surface(control, current.is_some())
        .when_some(current, |tile, status| {
            tile.aria_description(track_row::current_description(status))
        })
        .min_w_0()
        .relative()
        .w_full()
        .rounded(px(6.))
        .overflow_hidden()
        .child(body);
    if !interactive {
        return control.into_any_element();
    }
    let hint = object.map(|object| {
        Destination::Object(MusicTarget {
            object,
            profile: source.profile.map(str::to_owned),
            title: item.title.clone(),
            artwork: item.artwork.clone(),
        })
    });
    let visibility = view.prefetch_visibility_probe(hint.iter().cloned());
    entity_link::hint(control.children(visibility), &identity, order, hint, cx)
}

fn track_layout(
    source: FeedContext<'_>,
    index: usize,
    item: &HomeItem,
    style: ItemStyle,
    opens_page: bool,
    origin: Option<gpui::SpanId>,
) -> Div {
    let feature_tile = matches!(style, ItemStyle::Release | ItemStyle::Collection);
    let description = div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            card_title(item.title.clone())
                .when(!style.square_cover(), |title| {
                    title.text_size(px(tokens::text::BODY))
                })
                .text_color(rgb(tokens::PRIMARY)),
        )
        .when(!item.subtitle.is_empty(), |body| {
            body.child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(secondary())
                    .child(item.subtitle.clone()),
            )
        });
    let details = div()
        .w_full()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(description)
        .child(provider_mark(source.provider, 14.))
        .when(opens_page && !style.square_cover(), |body| {
            body.child(
                Icon::new(IconName::ChevronRight)
                    .pixel_size(px(13.))
                    .color(secondary()),
            )
        });
    let art = cover(source, index, item, style);
    let art = if let Some(span) = origin {
        shared_artwork(art, span, None)
    } else {
        art.into_any_element()
    };
    match style {
        ItemStyle::Card | ItemStyle::Artist | ItemStyle::Release | ItemStyle::Collection => div()
            .w_full()
            .flex()
            .flex_col()
            .when(feature_tile, |tile| tile.p(px(10.)))
            .child(art)
            .child(details.px(px(8.)).py(px(7.)).h(px(style.label_height()))),
        ItemStyle::Quick | ItemStyle::Row => div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(6.))
            .py(px(5.))
            .child(art)
            .child(details),
    }
}

fn cover(
    source: FeedContext<'_>,
    index: usize,
    item: &HomeItem,
    style: ItemStyle,
) -> Stateful<Div> {
    let card = style.square_cover();
    let is_wave = item.id.starts_with("wave:");
    let artist_tile = matches!(style, ItemStyle::Artist);
    let edge = if matches!(style, ItemStyle::Quick) {
        42.
    } else {
        34.
    };
    let art = div()
        .id(source.id("track-artwork", index))
        .accessibility_id(source.id("home-artwork", index))
        .role(Role::Image)
        .aria_label(crate::tr!("home.cover"))
        .relative()
        .flex_none()
        .flex()
        .justify_center()
        .items_center()
        .overflow_hidden()
        .when(card, |art| art.w_full().aspect_ratio(1.).rounded(px(6.)))
        .when(!card, |art| art.size(px(edge)).rounded(px(5.)))
        .bg(rgb(tokens::SURFACE));
    art.when(!is_wave || item.artwork.is_none(), |art| {
        art.child(
            Icon::new(if artist_tile {
                IconName::UserRound
            } else {
                IconName::Headphones
            })
            .pixel_size(px(if card { 31. } else { 15. }))
            .color(gpui::Hsla::from(rgb(tokens::SECONDARY))),
        )
    })
    .child(fluid_artwork::thumbnail(
        item.artwork.as_deref(),
        card.then(|| ObjectRef::from_item(source.provider, item))
            .flatten()
            .as_ref()
            .map(fluid_artwork::Seed::object),
        px(if card { 6. } else { 5. }),
        card,
    ))
}
