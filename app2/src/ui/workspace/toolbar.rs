//! The workspace toolbar: history, global catalog search and window controls.

use gpui::{
    Context, Div, IntoElement, Role, Stateful, Window, WindowControlArea, div, prelude::*, px,
};
use guise::{IconName, Size, Variant};

use crate::ui::{
    MainView,
    components::{
        content_state::refresh_indicator,
        music::control,
        search_input::{Scope, SearchInput},
    },
    design_system::controls::{ControlState, ControlVariant},
    fluid_glass::{
        Geometry,
        tokens::{self as fluid, size, space},
    },
    theme::secondary,
    window_controls,
};

use super::WorkspaceLayout;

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
        let editor_bounds = self.workspace.search.editor_bounds.clone();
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
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(if compact { 120. } else { 200. }))
                    .max_w(px(search_width))
                    .capture_key_down(cx.listener(Self::on_search_suggestion_key))
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(&editor) = children.first() {
                            editor_bounds.set(editor);
                        }
                    })
                    .child(search)
                    .children(self.palette_results(window, material, cx)),
            )
            .when(!compact || self.global_search_pending(), |toolbar| {
                toolbar.child(div().flex_none().size(px(24.)).when(
                    self.global_search_pending(),
                    |slot| {
                        slot.child(refresh_indicator(
                            "workspace-search-progress",
                            crate::tr!("search.loading"),
                            cx,
                        ))
                    },
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(space::MD))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .when(self.workspace.routes.video_section(), |toolbar| {
                toolbar.child(self.local_video_button(cx)).child(
                    div()
                        .debug_selector(|| "open-torrserver-video".into())
                        .child(self.torrserver_video_button(cx)),
                )
            })
            .child(window_controls(window, cx))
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
            .when(!forward, |control| {
                control.track_focus(&self.workspace.history_back_focus)
            })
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
}
