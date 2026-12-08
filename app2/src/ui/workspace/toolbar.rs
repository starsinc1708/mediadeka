//! The workspace toolbar: history, global catalog search and window controls.

use gpui::{
    AnyElement, Context, Div, IntoElement, Role, Stateful, Window, WindowControlArea, deferred,
    div, prelude::*, px, relative,
};
use guise::{Icon, IconName, Size, Variant};

use crate::ui::{
    MainView,
    components::{
        Activate, button,
        content_state::refresh_indicator,
        glass_control::Material,
        music::control,
        overlay::{active_descendant, menu_surface},
        search_input::{Scope, SearchInput},
    },
    design_system::controls::{ControlState, ControlVariant},
    fluid_glass::{
        Geometry,
        tokens::{self as fluid, radius, size, space, text},
    },
    theme::secondary,
    window_controls,
};

use super::{Page, WorkspaceLayout};

impl MainView {
    pub(super) fn music_toolbar(
        &self,
        layout: WorkspaceLayout,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let WorkspaceLayout {
            compact, margin, ..
        } = layout;
        let material = self.glass_controls(cx);
        let geometry = Geometry::for_window(window);
        let search_width = geometry.search_max();
        let gap = geometry.responsive_width(space::XS, space::MD);
        let search = SearchInput::new(
            "home-search",
            self.workspace.search.field(),
            material,
            Scope::Global,
            12,
            compact,
        )
        .submit(cx.listener(|view, _, window, cx| view.submit_toolbar_search(window, cx)))
        .into_any_element();
        div()
            .id("workspace-toolbar")
            .accessibility_id("workspace-toolbar")
            .role(Role::Toolbar)
            .aria_label(crate::tr!("navigation.toolbar"))
            .h(px(fluid::TITLEBAR))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(margin))
            .gap(px(gap))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(space::XS))
                    .child(self.history_button(false, cx))
                    .child(self.history_button(true, cx)),
            )
            .children(self.global_space_button(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(if compact { 120. } else { 200. }))
                    .max_w(px(search_width))
                    .capture_key_down(cx.listener(Self::on_search_suggestion_key))
                    .child(search)
                    .children(self.search_suggestions(window, material, cx))
                    .children(self.palette_results(window, material, cx)),
            )
            .child(
                div()
                    .size(px(24.))
                    .flex_none()
                    .when(self.global_search_pending(), |slot| {
                        slot.child(refresh_indicator(
                            "workspace-search-progress",
                            crate::tr!("search.loading"),
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(space::MD))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(self.local_video_button(cx))
            .child(
                div()
                    .debug_selector(|| "open-torrserver-video".into())
                    .child(self.torrserver_video_button(cx)),
            )
            .child(window_controls(window, cx))
    }

    fn global_space_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let page = self.music_page();
        if self.is_settings_login()
            || self.disconnecting()
            || page == Page::Home
            || page.library_tab().is_some()
        {
            return None;
        }
        Some(
            div()
                .debug_selector(|| "open-space-switcher".into())
                .child(
                    control(
                        "open-space-switcher",
                        crate::tr!("space.label"),
                        IconName::Library,
                        10,
                        true,
                        false,
                        false,
                    )
                    .size(Size::Md)
                    .radius(Size::Sm)
                    .variant(Variant::Subtle)
                    .color(secondary())
                    .pixel_size(px(size::SM))
                    .glyph_size(px(18.))
                    .surface_style(
                        ControlVariant::GhostIcon
                            .surface(self.glass_controls(cx), ControlState::default()),
                    )
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.open_space_switcher(window, cx);
                    })),
                )
                .into_any_element(),
        )
    }

    fn local_video_button(&self, cx: &Context<Self>) -> guise::ActionIcon {
        control(
            "open-local-video",
            crate::tr!("video.open"),
            IconName::Video,
            14,
            true,
            false,
            false,
        )
        .size(Size::Md)
        .radius(Size::Sm)
        .variant(Variant::Subtle)
        .color(secondary())
        .pixel_size(px(size::SM))
        .glyph_size(px(18.))
        .surface_style(
            ControlVariant::GhostIcon.surface(self.glass_controls(cx), ControlState::default()),
        )
        .on_click(cx.listener(|view, _, window, cx| view.choose_local_video(window, cx)))
    }

    fn torrserver_video_button(&self, cx: &Context<Self>) -> guise::ActionIcon {
        control(
            "open-torrserver-video",
            crate::tr!("video.open-torrserver"),
            IconName::Link,
            15,
            true,
            false,
            false,
        )
        .size(Size::Md)
        .radius(Size::Sm)
        .variant(Variant::Subtle)
        .color(secondary())
        .pixel_size(px(size::SM))
        .glyph_size(px(18.))
        .surface_style(
            ControlVariant::GhostIcon.surface(self.glass_controls(cx), ControlState::default()),
        )
        .on_click(cx.listener(|view, _, window, cx| view.begin_torrserver_input(window, cx)))
    }

    fn history_button(&self, forward: bool, cx: &Context<Self>) -> guise::ActionIcon {
        let enabled = self.workspace.routes.can_step(forward)
            && !self.is_settings_login()
            && !self.disconnecting();
        let (id, title, glyph, order) = if forward {
            (
                "workspace-forward",
                crate::tr!("navigation.forward"),
                IconName::ChevronRight,
                9,
            )
        } else {
            (
                "workspace-back",
                crate::tr!("navigation.back"),
                IconName::ChevronLeft,
                8,
            )
        };
        let control = control(id, title, glyph, order, enabled, false, false)
            .size(Size::Md)
            .radius(Size::Sm)
            .variant(Variant::Subtle)
            .color(secondary())
            .pixel_size(px(size::SM))
            .glyph_size(px(18.))
            .surface_style(ControlVariant::GhostIcon.surface(
                self.glass_controls(cx),
                ControlState {
                    disabled: !enabled,
                    ..Default::default()
                },
            ));
        if enabled {
            control.on_click(cx.listener(move |view, _, window, cx| {
                view.step_workspace_route(forward, window, cx);
            }))
        } else {
            control
        }
    }

    fn search_suggestions(
        &self,
        window: &Window,
        material: Material,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let search = &self.workspace.search;
        let suggestions = search.suggestions(window, cx);
        if suggestions.is_empty() {
            return None;
        }
        let popup = div()
            .id("workspace-search-suggestions")
            .accessibility_id("workspace-search-suggestions")
            .role(Role::ListBox)
            .aria_label(crate::tr!("search.recent"))
            .aria_size_of_set(suggestions.len())
            .track_focus(&search.suggestions_focus)
            .tab_stop(false)
            .absolute()
            .top(relative(1.))
            .mt(px(space::XS))
            .w_full()
            .p(px(space::XS))
            .border_1()
            .rounded(px(radius::POPOVER))
            .occlude()
            .flex()
            .flex_col()
            .shadow_lg()
            .child(
                div()
                    .px(px(space::SM))
                    .py(px(space::XS))
                    .text_size(px(text::CAPTION))
                    .child(crate::tr!("search.recent")),
            )
            .children(suggestions.into_iter().enumerate().map(|(index, query)| {
                let query = query.to_owned();
                let selected = search.highlighted == Some(index);
                ControlVariant::MenuItem
                    .paint(
                        active_descendant(
                            button(("workspace-search-suggestion", index), query.clone(), 11)
                                .role(Role::ListBoxOption)
                                .aria_selected(selected),
                            selected,
                            &search.suggestions_focus,
                            window,
                        )
                        .tab_stop(false)
                        .h(px(size::SM))
                        .gap(px(space::SM))
                        .px(px(space::SM))
                        .text_size(px(text::METADATA)),
                        material,
                        ControlState {
                            active: selected,
                            ..Default::default()
                        },
                    )
                    .child(Icon::new(IconName::History).pixel_size(px(16.)))
                    .child(div().min_w_0().truncate().child(query.clone()))
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        view.choose_search_suggestion(&query, window, cx);
                    }))
            }));
        Some(
            deferred(menu_surface(popup, material))
                .priority(1)
                .into_any_element(),
        )
    }
}
