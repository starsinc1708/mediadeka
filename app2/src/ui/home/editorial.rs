use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, PathBuilder, Role, Stateful, canvas, div,
    linear_color_stop, linear_gradient, point, prelude::*, px, relative,
};

use crate::{
    music::recommendations::daily::Category,
    state::HomeView,
    ui::{
        design_system::materials,
        fluid_glass::{
            artwork::Seed,
            tokens::{space, text},
        },
        theme::secondary,
        workspace::Target,
    },
};

use super::{
    Activate, FeedSource, Layout, MainView, fluid,
    listening::{Listening, Tile, artwork_tile, section, tiles},
};

pub(super) struct Feed<'a> {
    pub visible: &'a [&'a FeedSource],
    pub active: &'a FeedSource,
    pub home: &'a HomeView,
    pub refreshing: bool,
    pub has_service_content: bool,
    pub content: Option<AnyElement>,
}

fn side_rail(width: f32, short: bool) -> bool {
    width >= if short { 800. } else { 700. }
}

impl MainView {
    pub(super) fn home_editorial(
        &self,
        header: AnyElement,
        feed: Feed<'_>,
        layout: Layout,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Listening {
            spotlight,
            continuation,
            sections,
        } = self.home_listening(feed.visible, layout, cx);
        let pins = self.home_pins(feed.visible, layout, cx);
        let combined_rail = pins.is_some() && spotlight.is_some();
        let beside_wave = side_rail(layout.content_width, layout.short);
        let rail_inline = !beside_wave && combined_rail && layout.content_width >= 470.;
        let rail = (pins.is_some() || spotlight.is_some()).then(|| {
            div()
                .flex()
                .min_w_0()
                .gap(px(if layout.short { space::SM } else { space::LG }))
                .when(beside_wave, |rail| {
                    rail.w(px((layout.content_width * 0.29).clamp(244., 356.)))
                        .flex_none()
                })
                .when(!beside_wave, |rail| rail.w_full())
                .when(!rail_inline, |rail| rail.flex_col())
                .children(spotlight.into_iter().chain(pins).map(|section| {
                    div()
                        .min_w_0()
                        .when(rail_inline, |slot| slot.flex_1())
                        .child(section)
                }))
        });
        let wave = self.home_wave_lead(&feed, layout, cx);
        let recommendations = self.home_editorial_recommendations(layout, cx);
        let favorite_artists = self.home_editorial_mix(Category::FavoriteArtists, layout, cx);
        let playlists = self.home_editorial_playlists(layout, cx);
        let discovery = self.home_editorial_mix(Category::WeeklyDiscoveries, layout, cx);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(layout.section_gap()))
            .child(header)
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap(px(if beside_wave { space::LG } else { space::MD }))
                    .when(!beside_wave, |row| row.flex_col())
                    .child(
                        div()
                            .min_w_0()
                            .when(beside_wave, |column| column.flex_1())
                            .when(!beside_wave, |column| column.w_full())
                            .child(wave),
                    )
                    .children(rail),
            )
            .children(sections)
            .children(continuation)
            .children(recommendations)
            .when(favorite_artists.is_some() || playlists.is_some(), |page| {
                page.child(
                    div()
                        .flex()
                        .gap(px(space::LG))
                        .when(layout.content_width < 760., |shelves| shelves.flex_col())
                        .children(favorite_artists.map(|shelf| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(editorial_card(shelf, layout))
                        }))
                        .children(playlists.map(|shelf| div().flex_1().min_w_0().child(shelf))),
                )
            })
            .when(feed.content.is_some(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(space::SM))
                        .when(feed.has_service_content, |section| {
                            section.child(fluid::section_heading(
                                "home-discovery-title",
                                crate::tr!("home.combined-feed"),
                            ))
                        })
                        .children(feed.content),
                )
            })
            .children(discovery.map(|shelf| editorial_card(shelf, layout)))
            .into_any_element()
    }

    fn home_wave_lead(&self, feed: &Feed<'_>, layout: Layout, cx: &Context<Self>) -> Div {
        let wave =
            self.home_editorial_wave(feed.visible, feed.active, feed.home, feed.refreshing, cx);
        let enabled = self.home_personalization_enabled();
        let personalize = (!enabled)
            .then(|| self.home_discovery_entry(layout, 34, cx))
            .flatten();
        let status = enabled.then(|| self.home.mix.status(cx)).flatten();
        let heading = crate::tr!("home.wave-editorial");
        let (action, detail): (AnyElement, &str) = if let Some((action, detail)) = wave {
            (action.into_any_element(), detail)
        } else if let Some(personalize) = personalize {
            (
                personalize.into_any_element(),
                crate::tr!("home.wave-editorial-off"),
            )
        } else {
            (
                self.home_library_action(layout, cx).into_any_element(),
                crate::tr!("home.wave-editorial-empty"),
            )
        };
        let accent = materials::accent(cx);
        let high_contrast = layout.glass.contrast();
        let lead = div()
            .id("home-editorial-wave")
            .accessibility_id("home-editorial-wave")
            .role(Role::Group)
            .aria_label(heading)
            .relative()
            .w_full()
            .min_w_0()
            .min_h(px(if layout.short { 122. } else { 204. }))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(11.))
            .border_1()
            .p(px(if layout.short { space::MD } else { space::XL }))
            .when(!high_contrast, |hero| {
                let edge = Hsla {
                    l: 0.49,
                    s: 0.33,
                    ..accent
                };
                let shadow = Hsla {
                    l: 0.105,
                    s: 0.29,
                    ..accent
                };
                let light = Hsla {
                    l: 0.19,
                    s: 0.32,
                    ..accent
                };
                hero.border_color(edge.opacity(0.39))
                    .bg(linear_gradient(
                        110.,
                        linear_color_stop(shadow, 0.),
                        linear_color_stop(light, 1.),
                    ))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .w(relative(if layout.content_width < 420. {
                                0.43
                            } else {
                                0.58
                            }))
                            .child(wave_art(accent)),
                    )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .items_start()
                    .w_full()
                    .min_w_0()
                    .gap(px(if layout.short { space::XS } else { space::SM }))
                    .child(
                        div()
                            .id("home-editorial-wave-title")
                            .accessibility_id("home-editorial-wave-title")
                            .role(Role::Heading)
                            .aria_label(heading)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(if layout.short { 28. } else { 44. }))
                            .line_height(px(if layout.short { 33. } else { 49. }))
                            .child(heading),
                    )
                    .child(
                        div()
                            .id("home-editorial-wave-detail")
                            .accessibility_id("home-editorial-wave-detail")
                            .role(Role::Status)
                            .aria_label(detail)
                            .max_w(px(if layout.short { 290. } else { 355. }))
                            .text_size(px(text::BODY))
                            .text_color(secondary())
                            .child(detail.to_owned()),
                    )
                    .child(div().mt(px(space::XS)).child(action)),
            );
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(if high_contrast {
                layout.glass.group(lead)
            } else {
                lead
            })
            .children(status)
    }

    fn home_editorial_recommendations(
        &self,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let categories = [
            Category::Daily,
            Category::OnRepeat,
            Category::ForgottenFavorites,
            Category::RecentlyAdded,
        ];
        let mut mixes = categories
            .into_iter()
            .filter_map(|category| self.home_editorial_mix(category, layout, cx))
            .peekable();
        let save = self.home_save_mix(cx);
        let settings = self
            .home_personalization_enabled()
            .then(|| self.home_discovery_entry(layout, 43, cx))
            .flatten();
        if mixes.peek().is_none() && save.is_none() && settings.is_none() {
            return None;
        }
        let title = crate::tr!("home.mediadeka-picks");
        Some(
            section("home-mediadeka-picks", title)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap(px(space::XS))
                        .child(fluid::section_heading("home-mediadeka-picks-title", title))
                        .children(settings),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::SM))
                        .children(mixes.map(|shelf| {
                            editorial_card(shelf, layout).w(px(if layout.content_width < 570. {
                                layout.content_width
                            } else {
                                ((layout.content_width - space::SM) / 2.).min(420.)
                            }))
                        })),
                )
                .children(save),
        )
    }

    fn home_editorial_mix(
        &self,
        category: Category,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        self.home_personal_mix(category, cx)?;
        self.home_personal_mix_section(category, layout, cx)
    }

    fn home_editorial_playlists(
        &self,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let mut playlists = self
            .playlist
            .local
            .iter()
            .filter(|playlist| {
                !self.pins.items().iter().any(|pin| {
                    pin.id.provider.is_none() && pin.id.object_id.parse::<i64>() == Ok(playlist.id)
                })
            })
            .take(if layout.content_width >= 760. { 2 } else { 3 })
            .peekable();
        playlists.peek()?;
        let title = crate::tr!("home.your-playlists");
        Some(
            section("home-your-playlists", title)
                .child(fluid::section_heading("home-your-playlists-title", title))
                .child(tiles().children(playlists.map(|playlist| {
                    let target = Target::local(playlist.id, playlist.name.clone());
                    let label = crate::trf!("home.open-item", title = playlist.name);
                    artwork_tile(
                        format!("home-local-playlist-{}", playlist.id),
                        label,
                        layout,
                        Tile {
                            title: &playlist.name,
                            detail: "",
                            artwork: None,
                            fallback: Some(Seed::playlist(playlist.id)),
                            provider: None,
                            label_elements: None,
                        },
                    )
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        view.show_playlist(target.clone(), window, cx);
                    }))
                }))),
        )
    }
}

fn editorial_card(card: Stateful<Div>, layout: Layout) -> Stateful<Div> {
    layout
        .glass
        .group(card.p(px(space::MD)).rounded(px(8.)).border_1())
}

fn wave_art(accent: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let paint_wave = |ribbon: usize| {
                let ribbon = ribbon as f32;
                let highlight = (1. - (ribbon - 9.).abs() / 16.).max(0.3);
                let mut path = PathBuilder::stroke(px(0.8 + highlight * 0.48));
                for segment in 0..=48 {
                    let t = segment as f32 / 48.;
                    let amplitude = 0.015 + 0.22 * t;
                    let ripple = (t * 8.3 - ribbon * 0.068).sin() * amplitude;
                    let spread = ribbon * (0.008 + t * 0.018);
                    let y = 0.60 + ripple + spread - t * 0.25;
                    let position = point(
                        bounds.left() + bounds.size.width * t,
                        bounds.top() + bounds.size.height * y,
                    );
                    if segment == 0 {
                        path.move_to(position);
                    } else {
                        path.line_to(position);
                    }
                }
                path.build()
                    .ok()
                    .map(|path| (path, accent.opacity(0.10 + highlight * 0.40)))
            };
            for (path, color) in (0..20).filter_map(paint_wave) {
                window.paint_path(path, color);
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::side_rail;

    #[test]
    fn listening_rail_flows_below_the_wave_with_compact_workspace_width() {
        assert!(!side_rail(600., true));
        assert!(!side_rail(690., false));
        assert!(side_rail(700., false));
        assert!(!side_rail(760., true));
        assert!(side_rail(800., true));
    }
}
