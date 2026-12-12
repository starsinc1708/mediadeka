//! The first screen of the Fluid Glass home, above the existing music shelves.

use gpui::{AnyElement, Context, Div, FontWeight, Role, Stateful, div, prelude::*, px, rgb};
use guise::{Icon, IconName};

use crate::ui::{
    assets::provider_mark,
    components::{glass_control::Tone, music::fluid_cover},
    design_system::controls::{ControlState, ControlVariant},
    fluid_glass::tokens::{self, space},
};

use super::{Activate, HomeMode, Layout, MainView, Page, button, listening::Tile};

const SPOTLIGHT_WIDTH: f32 = 880.;
const SPOTLIGHT_ACTION_GROUP: &str = "home-spotlight-action";

pub(super) fn heading(layout: Layout, mode: HomeMode) -> Stateful<Div> {
    let title = if mode == HomeMode::ForYou {
        crate::tr!("home.for-you")
    } else {
        crate::tr!("navigation.home")
    };
    div()
        .id("home-title")
        .accessibility_id("home-title")
        .role(Role::Heading)
        .aria_label(title)
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(if layout.short {
            tokens::text::PAGE_TITLE_COMPACT
        } else {
            tokens::text::PAGE_TITLE
        }))
        .child(title)
}

pub(super) fn section_heading(id: &'static str, title: &'static str) -> AnyElement {
    div()
        .id(id)
        .role(Role::Heading)
        .aria_label(title)
        .min_w_0()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(tokens::text::SECTION_TITLE))
        .line_height(px(28.))
        .child(title)
        .into_any_element()
}

pub(super) fn spotlight(
    control: Stateful<Div>,
    layout: Layout,
    mut content: Tile<'_>,
    subtitle: &'static str,
    action: &'static str,
    progress: Option<Stateful<Div>>,
    loading: bool,
) -> Stateful<Div> {
    let (title_label, detail_label) = content.labels();
    let compact = layout.short || layout.content_width < 500.;
    let edge = if compact { 56. } else { 96. };
    let control = control
        .group(SPOTLIGHT_ACTION_GROUP)
        .w_full()
        .max_w(px(SPOTLIGHT_WIDTH))
        .rounded(px(8.))
        .gap(px(if compact { space::MD } else { space::LG }))
        .p(px(if compact { space::XS } else { space::SM }));
    let control = layout.glass.paint(control, Tone::Quiet);
    control
        .child(fluid_cover(content.artwork, content.fallback, edge, 6.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(if compact { 3. } else { 5. }))
                .child(
                    div()
                        .text_size(px(tokens::text::CAPTION))
                        .truncate()
                        .child(subtitle),
                )
                .child(
                    div()
                        .text_color(rgb(tokens::PRIMARY))
                        .text_size(px(if compact { 20. } else { 29. }))
                        .line_height(px(if compact { 24. } else { 34. }))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(1)
                        .text_ellipsis()
                        .child(title_label),
                )
                .when(!content.detail.is_empty(), |details| {
                    details.child(
                        div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.))
                            .children(
                                content
                                    .provider
                                    .map(|provider| provider_mark(provider, 13.)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(tokens::text::BODY))
                                    .child(detail_label),
                            ),
                    )
                })
                .children(progress)
                .when(!compact, |details| {
                    details.child(spotlight_action(action, false, loading, layout))
                }),
        )
        .when(compact, |control| {
            control.child(
                spotlight_action(action, true, loading, layout)
                    .flex_none()
                    .self_center(),
            )
        })
}

fn spotlight_action(
    action: &'static str,
    compact: bool,
    loading: bool,
    layout: Layout,
) -> Stateful<Div> {
    let icon_only = compact && layout.content_width < 360.;
    let label = div()
        .id("home-spotlight-cta-face")
        .self_start()
        .h(px(if compact { 26. } else { 32. }))
        .px(px(if icon_only { space::SM } else { space::MD }))
        .flex()
        .items_center()
        .gap(px(space::SM))
        .text_size(px(tokens::text::BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            Icon::new(if loading {
                IconName::LoaderCircle
            } else {
                IconName::Play
            })
            .pixel_size(px(16.)),
        )
        .when(!icon_only, |face| face.child(action))
        .tooltip(guise::tooltip(action));
    let material = layout.glass;
    let state = ControlState {
        loading,
        ..Default::default()
    };
    let rest = ControlVariant::DialogAction.resolve(material, state);
    let hover = ControlVariant::DialogAction.resolve(
        material,
        ControlState {
            hovered: true,
            ..state
        },
    );
    let down = ControlVariant::DialogAction.resolve(
        material,
        ControlState {
            pressed: true,
            ..state
        },
    );
    label
        .rounded(px(rest.radius))
        .bg(rest.bg)
        .text_color(rest.fg)
        .group_hover(SPOTLIGHT_ACTION_GROUP, move |label| label.bg(hover.bg))
        .group_active(SPOTLIGHT_ACTION_GROUP, move |label| label.bg(down.bg))
}

impl MainView {
    pub(super) fn home_discovery_entry(
        &self,
        layout: Layout,
        order: isize,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.for_you_supported() {
            return None;
        }
        let title = if layout.editorial {
            crate::tr!("home.mix-settings")
        } else {
            crate::tr!("home.for-you")
        };
        let control = button("home-open-for-you", title, order)
            .flex_none()
            .h(px(tokens::size::SM))
            .px(px(space::SM))
            .gap(px(space::SM))
            .tooltip(guise::tooltip(crate::tr!("home.discovery-short")))
            .text_size(px(tokens::text::BODY))
            .when(!layout.editorial, |control| {
                control.child(Icon::new(IconName::Sparkles).pixel_size(px(16.)))
            })
            .child(title)
            .child(Icon::new(IconName::ChevronRight).pixel_size(px(14.)));
        Some(
            ControlVariant::TextAction
                .paint(control, layout.glass, ControlState::default())
                .on_activate(cx.listener(|view, _, window, cx| {
                    view.select_home_mode_from_content(HomeMode::ForYou, window, cx);
                })),
        )
    }

    pub(super) fn home_overview_action(&self, layout: Layout, cx: &Context<Self>) -> Stateful<Div> {
        let label = crate::tr!("home.discovery-overview");
        let control = button("home-back-overview", label, 36)
            .h(px(tokens::size::SM))
            .px(px(space::SM))
            .child(label);
        ControlVariant::SecondaryButton
            .paint(control, layout.glass, ControlState::default())
            .on_activate(cx.listener(|view, _, window, cx| {
                view.select_home_mode_from_content(HomeMode::Overview, window, cx);
            }))
    }

    pub(super) fn home_library_action(&self, layout: Layout, cx: &Context<Self>) -> Stateful<Div> {
        let open = button("home-open-library", crate::tr!("home.open-library"), 37)
            .self_start()
            .gap(px(7.))
            .h(px(36.))
            .px(px(10.))
            .rounded(px(6.))
            .text_size(px(tokens::text::BODY))
            .child(Icon::new(IconName::Music).pixel_size(px(16.)))
            .child(crate::tr!("home.open-library"));
        ControlVariant::SecondaryButton
            .paint(open, layout.glass, ControlState::default())
            .flex_none()
            .on_activate(cx.listener(|view, _, window, cx| {
                if view.home.space.is_local() {
                    view.open_local_tracks(window, cx);
                } else {
                    view.show_music_page(Page::Tracks, window, cx);
                }
            }))
    }

    pub(super) fn home_library_intro(&self, layout: Layout, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::XS))
            .when(
                self.home.space.is_local()
                    && !self.history_loading()
                    && self.playlist.local.is_empty(),
                |body| {
                    body.child(
                        div()
                            .text_size(px(tokens::text::BODY))
                            .text_color(crate::ui::theme::secondary())
                            .child(crate::tr!("home.local-empty-help")),
                    )
                },
            )
            .child(self.home_library_action(layout, cx))
    }
}
