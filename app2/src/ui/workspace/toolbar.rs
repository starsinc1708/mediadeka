//! The workspace toolbar: history, global catalog search and window controls.

use gpui::{
    Context, Div, IntoElement, Role, Stateful, Window, WindowControlArea, div, prelude::*, px,
};
use guise::{IconName, Size, Variant};

use crate::ui::{
    MainView,
    components::{
        Activate,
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
            .when(
                geometry.rail_limit(window.viewport_size().width.into()) >= fluid::RAIL_LABEL_WIDTH,
                |toolbar| {
                    let (label, icon) = if compact {
                        (crate::tr!("navigation.expand"), IconName::PanelLeftOpen)
                    } else {
                        (crate::tr!("navigation.collapse"), IconName::PanelLeftClose)
                    };
                    toolbar.child(
                        ControlVariant::GhostIcon
                            .paint(
                                crate::ui::components::button("navigation-toggle", label, 5)
                                    .size(px(size::SM))
                                    .justify_center()
                                    .flex_none()
                                    .tooltip(guise::tooltip(label))
                                    .aria_expanded(!compact)
                                    .aria_description(crate::tr!("navigation.resize-keys"))
                                    .child(guise::Icon::new(icon).pixel_size(px(18.))),
                                material,
                                ControlState::default(),
                            )
                            .on_key_down(cx.listener(
                                move |view, event: &gpui::KeyDownEvent, window, cx| {
                                    let limit =
                                        geometry.rail_limit(window.viewport_size().width.into());
                                    let width = layout.sidebar_width;
                                    let next = match event.keystroke.key.as_str() {
                                        "left" if width - 16. < fluid::RAIL_LABEL_WIDTH => {
                                            Some(fluid::RAIL_COMPACT)
                                        }
                                        "left" => Some(width - 16.),
                                        "right" => Some(
                                            (width + 16.).clamp(fluid::RAIL_LABEL_WIDTH, limit),
                                        ),
                                        "home" => None,
                                        _ => return,
                                    };
                                    view.set_sidebar_width(next, cx);
                                    cx.stop_propagation();
                                },
                            ))
                            .on_activate(cx.listener(move |view, _, _, cx| {
                                let next = if compact {
                                    view.workspace.nav_expanded.or_else(|| {
                                        geometry.compact().then_some(fluid::RAIL_LABEL_WIDTH)
                                    })
                                } else {
                                    Some(fluid::RAIL_COMPACT)
                                };
                                view.set_sidebar_width(next, cx);
                            })),
                    )
                },
            )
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
            .when(
                self.music_page().library_tab().is_some()
                    || matches!(
                        self.music_page(),
                        Page::Playlist | Page::SmartPlaylist | Page::Settings
                    ),
                |toolbar| toolbar.child(self.transfer_toolbar_action(cx)),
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

    fn transfer_toolbar_action(&self, cx: &Context<Self>) -> guise::ActionIcon {
        let enabled = !self.is_settings_login() && !self.disconnecting();
        control(
            "workspace-transfer",
            crate::tr!("transfer.title"),
            IconName::ArrowRightLeft,
            14,
            enabled,
            false,
            false,
        )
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
        ))
        .on_click(cx.listener(|view, _, window, cx| view.open_transfer_settings(window, cx)))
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

    pub(super) fn workspace_history_enabled(&self, forward: bool) -> bool {
        (self.workspace.routes.can_step(forward)
            || (!forward && self.workspace.on_settings() && self.settings_section.is_some()))
            && !self.is_settings_login()
            && !self.disconnecting()
    }

    fn history_button(&self, forward: bool, cx: &Context<Self>) -> guise::ActionIcon {
        let enabled = self.workspace_history_enabled(forward);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        appearance::Appearance,
        model::PublicLink,
        music::{
            ObjectKind,
            independent::{CatalogDetail, CatalogError, CatalogHit},
        },
        ui::workspace::{PublicRelation, Route},
    };
    use gpui::{
        AnyWindowHandle, Entity, FocusHandle, InputEvent as _, KeyUpEvent, Keystroke, Render,
        TestAppContext,
    };

    struct HistoryFixture {
        view: Entity<MainView>,
        external: FocusHandle,
    }

    impl Render for HistoryFixture {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let external = self.external.clone();
            self.view.update(cx, |view, cx| {
                view.restore_workspace_focus(true, window, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("test-external-control")
                            .track_focus(&external)
                            .child("External"),
                    )
                    .child(view.history_button(false, cx))
                    .child(
                        div()
                            .id("test-workspace-page")
                            .track_focus(&view.workspace.page_focus)
                            .child(view.render_public_card_for_focus_test(cx)),
                    )
            })
        }
    }

    fn detail_item(kind: ObjectKind, namespace: &str, id: &str) -> CatalogHit {
        CatalogHit::new(
            PublicLink {
                platform: "musicbrainz".into(),
                kind,
                id: id.into(),
                url: format!("https://musicbrainz.org/{namespace}/{id}"),
            },
            namespace.into(),
        )
    }

    #[test]
    fn disabled_oldest_back_focus_moves_to_page_and_stays_owned_through_loading() {
        let artist = detail_item(
            ObjectKind::Artist,
            "artist",
            "10000000-1111-2222-3333-666666666666",
        );
        let album = detail_item(
            ObjectKind::Album,
            "release",
            "20000000-1111-2222-3333-666666666666",
        );
        let public_route = |hit: &CatalogHit| Route::PublicMusic {
            link: hit.link.clone(),
        };
        let detail = CatalogDetail {
            item: artist.clone(),
            related: vec![album.clone()],
            partial: true,
        };
        let mut context = TestAppContext::single();
        let music = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let (view, back, page) = music
            .update(&mut context, |view, _, cx| {
                (
                    cx.entity(),
                    view.workspace.history_back_focus.clone(),
                    view.workspace.page_focus.clone(),
                )
            })
            .unwrap();
        let external = context.update(|cx| cx.focus_handle().tab_index(3).tab_stop(true));
        let history =
            AnyWindowHandle::from(context.open_window(gpui::size(px(800.), px(400.)), |_, _| {
                HistoryFixture {
                    view: view.clone(),
                    external: external.clone(),
                }
            }));

        for (result, move_before_draw, move_during_load, finds_row) in [
            (Ok(detail.clone()), false, false, true),
            (
                Ok(CatalogDetail {
                    related: Vec::new(),
                    ..detail.clone()
                }),
                false,
                false,
                false,
            ),
            (Err(CatalogError::Unavailable), false, false, false),
            (Ok(detail.clone()), true, false, false),
            (Ok(detail.clone()), false, true, false),
        ] {
            history
                .update(&mut context, |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.workspace.routes.restore(public_route(&artist));
                        view.set_public_detail_for_focus_test(None, cx);
                        view.navigate_with_public_relation(
                            public_route(&album),
                            Some(PublicRelation {
                                link: album.link.clone(),
                                disc_track: None,
                            }),
                            window,
                            cx,
                        );
                        assert!(view.workspace_history_enabled(false));
                    });
                    window.draw(cx).clear(cx);
                    window.focus(&external, cx);
                    window.focus_next(cx);
                    assert!(back.is_focused(window));
                    window.draw(cx).clear(cx);
                    let enter = Keystroke::parse("enter").unwrap();
                    window.dispatch_keystroke(enter.clone(), cx);
                    window.dispatch_event(KeyUpEvent { keystroke: enter }.to_platform_input(), cx);
                    view.update(cx, |view, _| {
                        assert!(!view.workspace_history_enabled(false));
                        assert!(
                            view.workspace
                                .routes
                                .current()
                                .same_destination(&public_route(&artist))
                        );
                    });
                    assert!(back.is_focused(window));
                    if move_before_draw {
                        window.focus(&external, cx);
                    }
                    window.draw(cx).clear(cx);
                    assert_eq!(
                        window.focused(cx),
                        Some(if move_before_draw {
                            external.clone()
                        } else {
                            page.clone()
                        })
                    );
                    if move_during_load {
                        window.focus(&external, cx);
                        window.draw(cx).clear(cx);
                    }

                    view.update(cx, |view, cx| {
                        view.set_public_detail_for_focus_test(Some(result), cx);
                    });
                    window.draw(cx).clear(cx);
                    if finds_row {
                        let focused = window.focused(cx).unwrap();
                        assert!(focused.tab_stop && focused.tab_index == 100);
                    } else {
                        assert_eq!(
                            window.focused(cx),
                            Some(if move_before_draw || move_during_load {
                                external.clone()
                            } else {
                                page.clone()
                            })
                        );
                    }
                })
                .unwrap();
        }
    }
}
