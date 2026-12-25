use gpui::{
    Context, Div, FocusHandle, IntoElement, Pixels, Role, Stateful, Window, div, prelude::*, px,
};

use crate::{
    music::{ObjectKind, ScopedPage},
    playlist::PlaylistKey,
    ui::{
        MainView,
        components::{Activate, button, scrollbar::set_handle_offset, section_tab},
        design_system::controls::{ControlDensity, ControlState, ControlVariant},
        fluid_glass::tokens::{space, text},
    },
};

use super::{Detail, TrackListLayout};

const NAV_ORDER: isize = 80;
pub(in crate::ui::music) const RELATED_TAB_ORDER: isize = 32_000;
pub(in crate::ui::music) const ARTIST_CONTENT_WIDTH: f32 = 800.;
const OVERVIEW_MIN_WIDTH: f32 = 1000.;
const OVERVIEW_MAX_WIDTH: f32 = 1240.;
const OVERVIEW_TRACK_SHARE: f32 = 0.70;

pub(in crate::ui::music) fn split_overview(compact: bool, width: f32) -> Option<(f32, f32)> {
    if compact || width < OVERVIEW_MIN_WIDTH {
        return None;
    }
    let columns = width.min(OVERVIEW_MAX_WIDTH) - space::XL;
    let tracks = (columns * OVERVIEW_TRACK_SHARE).round();
    Some((tracks, columns - tracks))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui::music) enum ArtistTab {
    #[default]
    Overview,
    Tracks,
    Releases,
    Information,
}

impl ArtistTab {
    const ALL: [Self; 4] = [
        Self::Overview,
        Self::Tracks,
        Self::Releases,
        Self::Information,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Overview => crate::tr!("catalog.overview"),
            Self::Tracks => crate::tr!("library.tracks"),
            Self::Releases => crate::tr!("catalog.discography"),
            Self::Information => crate::tr!("catalog.artist-information"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Overview => "artist-section-overview",
            Self::Tracks => "artist-section-tracks",
            Self::Releases => "artist-section-releases",
            Self::Information => "artist-section-information",
        }
    }

    fn panel_id(self) -> &'static str {
        match self {
            Self::Overview => "artist-section-overview-content",
            Self::Tracks => "artist-section-tracks-content",
            Self::Releases => "artist-section-releases-content",
            Self::Information => "artist-section-information-content",
        }
    }

    fn order(self) -> isize {
        NAV_ORDER + self as isize
    }
}

pub(in crate::ui::music) struct ArtistTabFocus([FocusHandle; ArtistTab::ALL.len()]);

impl ArtistTabFocus {
    pub(in crate::ui::music) fn new(cx: &Context<MainView>) -> Self {
        Self(ArtistTab::ALL.map(|tab| cx.focus_handle().tab_index(tab.order()).tab_stop(true)))
    }

    fn get(&self, tab: ArtistTab) -> &FocusHandle {
        &self.0[tab as usize]
    }
}

impl MainView {
    pub(super) fn artist_sections(
        &self,
        detail: &Detail,
        data: &ScopedPage,
        key: &PlaylistKey,
        (compact, width): (bool, f32),
        pinned_header: Option<Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        #[cfg(all(test, windows, feature = "capture"))]
        self.music.artist_release_focus_bounds.set(None);
        let clearance = pinned_header.map_or(Pixels::ZERO, |_| {
            super::CollapsingMediaHero::collapsed_height()
        });
        let releases = detail
            .artist
            .as_ref()
            .is_some_and(|profile| !profile.releases.is_empty());
        let related = self.artist_related_items(data);
        let information = detail.artist.as_ref().map_or_else(
            || {
                self.artist_biography(&data.page, cx)
                    .map(IntoElement::into_any_element)
            },
            |profile| {
                self.artist_information(profile)
                    .map(IntoElement::into_any_element)
            },
        );
        let mut available = [
            true,
            !data.page.tracks.is_empty(),
            releases || self.has_artist_release_cards(data) || detail.spotify_discography_partial(),
            information.is_some() || !related.is_empty(),
        ];
        let no_media = !available[ArtistTab::Tracks as usize]
            && !available[ArtistTab::Releases as usize]
            && !self.music_request_pending()
            && detail.error.is_none();
        if self.music_request_pending() {
            available[detail.artist_tab as usize] = true;
        }
        let active = if available[detail.artist_tab as usize] {
            detail.artist_tab
        } else {
            ArtistTab::Overview
        };
        let tabs: Vec<_> = ArtistTab::ALL
            .into_iter()
            .filter(|tab| available[*tab as usize])
            .collect();
        let content = div().flex().flex_col().gap(px(space::LG));
        let panel = match active {
            ArtistTab::Overview => {
                let content = content.when(no_media, |body| {
                    let label = crate::tr!("catalog.artist-no-media");
                    body.child(
                        div()
                            .id("artist-overview-no-media")
                            .accessibility_id("artist-overview-no-media")
                            .role(Role::Label)
                            .aria_label(label)
                            .text_color(crate::ui::theme::secondary())
                            .text_size(px(text::BODY))
                            .child(label),
                    )
                });
                let split = (!data.page.tracks.is_empty() && releases)
                    .then(|| split_overview(compact, width))
                    .flatten();
                let track_width =
                    split.map_or(width.min(ARTIST_CONTENT_WIDTH), |(tracks, _)| tracks);
                let tracks = self.object_tracks(
                    detail,
                    &data.page,
                    key,
                    TrackListLayout {
                        compact,
                        width: track_width,
                        overview: true,
                    },
                    pinned_header,
                    cx,
                );
                if let Some((track_width, side_width)) = split {
                    content
                        .w_full()
                        .max_w(px(OVERVIEW_MAX_WIDTH))
                        .child(
                            div()
                                .id("artist-overview-columns")
                                .accessibility_id("artist-overview-columns")
                                .role(Role::Group)
                                .flex()
                                .items_start()
                                .gap(px(space::XL))
                                .child(
                                    div()
                                        .w(px(track_width))
                                        .min_w_0()
                                        .flex_none()
                                        .children(tracks),
                                )
                                .child(
                                    div()
                                        .w(px(side_width))
                                        .min_w_0()
                                        .flex_none()
                                        .flex()
                                        .flex_col()
                                        .gap(px(space::LG))
                                        .children(
                                            self.artist_featured_release(detail, clearance, cx),
                                        )
                                        .children(
                                            self.related_artists(
                                                data, related, side_width, true, cx,
                                            ),
                                        ),
                                ),
                        )
                        .children(self.artist_overview_discography(
                            detail,
                            width.min(OVERVIEW_MAX_WIDTH),
                            clearance,
                            cx,
                        ))
                } else {
                    let width = width.min(ARTIST_CONTENT_WIDTH);
                    let releases = self
                        .artist_release_preview(detail, compact, width, clearance, cx)
                        .or_else(|| self.object_releases(detail, data, compact, Some(width), cx));
                    content
                        .w_full()
                        .max_w(px(ARTIST_CONTENT_WIDTH))
                        .children(tracks)
                        .children(releases)
                        .children(self.related_artists(data, related, width, true, cx))
                }
            }
            ArtistTab::Tracks => content.children(self.object_tracks(
                detail,
                &data.page,
                key,
                TrackListLayout {
                    compact,
                    width,
                    overview: false,
                },
                pinned_header,
                cx,
            )),
            ArtistTab::Releases => content.children(
                self.artist_releases(detail, compact, width, clearance, cx)
                    .or_else(|| self.object_releases(detail, data, compact, None, cx)),
            ),
            ArtistTab::Information => content
                .max_w(px(760.))
                .children(self.related_artists(data, related, width.min(760.), false, cx))
                .children(information),
        };
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(if compact { space::SM } else { space::LG }))
            .when(tabs.len() > 1, |body| {
                body.child(self.artist_tab_bar(tabs, active, cx))
            })
            .child(
                panel
                    .id(active.panel_id())
                    .accessibility_id(active.panel_id())
                    .role(Role::TabPanel)
                    .aria_label(active.label()),
            )
    }

    fn artist_tab_bar(
        &self,
        tabs: Vec<ArtistTab>,
        active: ArtistTab,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let glass = self.glass_controls(cx);
        div()
            .id("artist-section-navigation")
            .accessibility_id("artist-section-navigation")
            .role(Role::TabList)
            .aria_label(crate::tr!("catalog.artist-sections"))
            .flex()
            .flex_wrap()
            .gap(px(space::XS))
            .children(tabs.iter().copied().map(|tab| {
                section_tab(tab.id(), tab.label(), tab == active, tab.order(), glass)
                    .aria_keyshortcuts("ArrowLeft ArrowRight Home End")
                    .track_focus(self.music.artist_tab_focus.get(tab))
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        view.select_artist_tab(tab, window, cx);
                    }))
            }))
            .on_key_down(
                cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let Some(index) = tabs
                        .iter()
                        .position(|tab| view.music.artist_tab_focus.get(*tab).is_focused(window))
                    else {
                        return;
                    };
                    let next = match event.keystroke.key.as_str() {
                        "left" => (index + tabs.len() - 1) % tabs.len(),
                        "right" => (index + 1) % tabs.len(),
                        "home" => 0,
                        "end" => tabs.len() - 1,
                        _ => return,
                    };
                    window.prevent_default();
                    cx.stop_propagation();
                    view.select_artist_tab(tabs[next], window, cx);
                }),
            )
    }

    pub(in crate::ui::music) fn artist_release_heading(
        &self,
        label: &'static str,
        preview: bool,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::SM))
            .child(
                super::heading("music-object-releases", label).text_size(px(text::SECTION_TITLE)),
            )
            .when(preview, |header| {
                header.child(self.open_artist_tab_action(
                    "artist-show-releases",
                    crate::tr!("catalog.all-releases"),
                    374,
                    ArtistTab::Releases,
                    cx,
                ))
            })
    }

    pub(in crate::ui::music) fn open_artist_tab_action(
        &self,
        id: &'static str,
        label: &'static str,
        order: isize,
        tab: ArtistTab,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let variant = ControlVariant::TextAction;
        let control = variant.with_density(button(id, label, order), ControlDensity::Compact);
        variant
            .paint(control, self.glass_controls(cx), ControlState::default())
            .flex_none()
            .text_size(px(text::CAPTION))
            .child(label)
            .on_activate(cx.listener(move |view, _, window, cx| {
                view.select_artist_tab(tab, window, cx);
            }))
    }

    fn select_artist_tab(&mut self, tab: ArtistTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self
            .music
            .object
            .as_mut()
            .filter(|detail| detail.target.object.kind == ObjectKind::Artist)
        else {
            return;
        };
        window.focus(self.music.artist_tab_focus.get(tab), cx);
        if detail.artist_tab != tab {
            detail.artist_tab = tab;
            detail.artist_return = None;
            detail.artist_restore = None;
            self.cancel_workspace_scroll_restore();
            self.stop_workspace_scrolling();
            set_handle_offset(&self.scroll, Pixels::ZERO);
            self.reset_list_prefetch(cx);
            cx.notify();
        }
    }
}

pub(in crate::ui::music) fn shelf_count(width: f32, card_width: f32, gap: f32) -> usize {
    ((width + gap) / (card_width + gap)).floor().clamp(1., 5.) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_overview_reserves_most_of_the_wide_page_for_popular_tracks() {
        assert!(split_overview(false, 999.).is_none());
        assert!(split_overview(true, 1400.).is_none());
        for width in [1000., 1150., 1400.] {
            let (tracks, aside) = split_overview(false, width).unwrap();
            assert!((0.65..=0.75).contains(&(tracks / (tracks + aside))));
            assert_eq!(tracks + aside + space::XL, width.min(OVERVIEW_MAX_WIDTH));
        }
    }
}
