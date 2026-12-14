mod layout;
mod space_switcher;

use std::time::Instant;

use gpui::{
    AnyElement, Context, Div, FontWeight, Role, Stateful, Window, WindowControlArea,
    accesskit::Toggled, div, prelude::*, px, rgb,
};
use guise::{Icon, IconName};

use crate::{
    state::HomeView,
    ui::{
        MainView,
        assets::mark,
        components::{Activate, button, focus_reveal::RevealFocusedItem, paint_section_tab},
        design_system::controls::{ControlState, ControlVariant, selection_surface},
        fluid_glass::tokens::{self as fluid, radius, space, text},
    },
};

use super::{Page, Workspace, WorkspaceLayout};
use crate::ui::theme::playlist::metrics::{CONTROL, CONTROL_SMALL, GAP, NAV_INSET, NAV_LABEL_GAP};
#[cfg(feature = "capture")]
use crate::ui::theme::playlist::metrics::{NAV_COMPACT, NAV_WIDTH};
pub(super) use layout::SidebarLayout;
use layout::{Destination, PRIMARY, SETTINGS, TRANSFER};

const FULL_NAV_TOP_PADDING: f32 = space::LG;
const FULL_NAV_LINK_MARGIN: f32 = space::SM;

struct RailDrag;

impl gpui::Render for RailDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) struct SidebarMotion {
    pub(super) from: f32,
    to: f32,
    started: Instant,
    layout: SidebarLayout,
    #[cfg(feature = "capture")]
    sample: Option<f32>,
}

impl SidebarMotion {
    fn progress(&self, now: Instant) -> f32 {
        #[cfg(feature = "capture")]
        if let Some(sample) = self.sample {
            return sample;
        }
        (now.duration_since(self.started).as_secs_f32() / self.layout.duration().as_secs_f32())
            .min(1.)
    }

    fn position(&self, fraction: f32) -> f32 {
        self.from + (self.to - self.from) * (1. - (1. - fraction).powi(3))
    }
}

impl Workspace {
    pub(super) fn select_page(&mut self, page: Page, immediate: bool, high_contrast: bool) {
        self.transitions.select(self.nav_at, page, immediate);
        if immediate || high_contrast {
            self.nav_motion = None;
        } else if self.nav_at != page {
            let now = Instant::now();
            let layout = self.nav_layout.get();
            self.nav_motion = layout.selection_offset(page).and_then(|to| {
                let from = self
                    .nav_visible
                    .get()
                    .or_else(|| layout.selection_offset(self.nav_at))?;
                (from != to).then_some(SidebarMotion {
                    from,
                    to,
                    started: now,
                    layout,
                    #[cfg(feature = "capture")]
                    sample: None,
                })
            });
        }
        self.nav_at = page;
    }
}

impl MainView {
    #[cfg(feature = "capture")]
    pub fn sample_sidebar_motion_for_capture(
        &mut self,
        progress: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        if let Some(motion) = self.workspace.nav_motion.as_mut() {
            motion.sample = progress.map(|progress| progress.clamp(0., 1.));
            cx.notify();
        }
    }

    #[cfg(feature = "capture")]
    pub fn sidebar_motion_targets_for_capture(
        &self,
        window: &Window,
    ) -> [(gpui::Point<gpui::Pixels>, f32); 2] {
        let layout = self.workspace.nav_layout.get();
        let workspace = self.workspace_layout(window);
        let inset = crate::ui::fluid_glass::Geometry::for_window(window).inset();
        let mut top = inset + layout.titlebar_height();
        top += section_tabs_height(workspace.compact) + space::SM;
        top += fluid::size::SM + space::SM;
        if layout == SidebarLayout::Full {
            top += FULL_NAV_TOP_PADDING + FULL_NAV_LINK_MARGIN;
        }
        [Page::Tracks, Page::Playlists].map(|page| {
            let offset = layout.selection_offset(page).expect("library link");
            let center = gpui::point(
                px(inset + workspace.sidebar_width / 2.),
                px(top + offset + layout.row() / 2.),
            );
            (center, offset)
        })
    }

    pub(super) fn set_sidebar_width(&mut self, width: Option<f32>, cx: &mut Context<Self>) {
        if self.workspace.nav_width == width {
            return;
        }
        self.workspace.nav_width = width;
        if width != Some(fluid::RAIL_COMPACT) {
            self.workspace.nav_expanded = width;
        }
        self.music.library_source_select.set_rail_width(width);
        self.player
            .update(cx, |bar, cx| bar.set_rail_width(width, cx));
        cx.notify();
    }

    pub(super) fn sidebar_splitter(
        &self,
        layout: WorkspaceLayout,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let geometry = self.workspace_geometry(window);
        let limit = geometry.rail_limit(window.viewport_size().width.into());
        if limit < fluid::RAIL_LABEL_WIDTH {
            return None;
        }
        let left = geometry.inset() + layout.sidebar_width;
        Some(
            div()
                .id("navigation-width")
                .absolute()
                .left(px(left - 4.))
                .w(px(8.))
                .top(px(geometry.inset() + fluid::TITLEBAR))
                .bottom(px(geometry.inset() + geometry.player()))
                .cursor_col_resize()
                .hover(|style| style.bg(gpui::rgba(0xffffff12)))
                .on_drag(RailDrag, |_, _, _, cx| cx.new(|_| RailDrag))
                .on_drag_move(cx.listener(
                    move |view, event: &gpui::DragMoveEvent<RailDrag>, _, cx| {
                        let width = f32::from(event.event.position.x) - geometry.inset();
                        let width = if width < 144. {
                            fluid::RAIL_COMPACT
                        } else {
                            width.round().clamp(fluid::RAIL_LABEL_WIDTH, limit)
                        };
                        view.set_sidebar_width(Some(width), cx);
                    },
                )),
        )
    }

    fn downloads_link(
        &self,
        compact: bool,
        layout: SidebarLayout,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let label = crate::tr!("acq.download-title");
        ControlVariant::TextAction
            .paint(
                button("home-downloads", label, 19)
                    .h(px(layout.row()))
                    .w_full()
                    .flex_none()
                    .gap(px(NAV_LABEL_GAP))
                    .rounded(px(radius::CONTROL))
                    .text_size(crate::ui::theme::interface_px(text::NAVIGATION, cx))
                    .when(compact, |button| {
                        button.justify_center().tooltip(guise::tooltip(label))
                    })
                    .when(!compact, |button| button.px(px(NAV_INSET)))
                    .child(Icon::new(IconName::Download).pixel_size(px(18.)))
                    .when(!compact, |button| {
                        button.child(div().min_w_0().truncate().child(label))
                    }),
                self.glass_controls(cx),
                ControlState::default(),
            )
            .on_activate(cx.listener(|view, _, window, cx| view.show_downloads(window, cx)))
    }

    pub(super) fn music_navigation(
        &self,
        home: Option<&HomeView>,
        layout: WorkspaceLayout,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let compact = layout.compact;
        let video = self.workspace.routes.video_section();
        let sidebar = if self.has_full_fluid_navigation(layout, window) {
            SidebarLayout::Full
        } else if self.has_pins()
            && window.viewport_size().height < px(fluid::NAV_DENSE_PINNED_MAX_HEIGHT)
        {
            SidebarLayout::Dense
        } else {
            SidebarLayout::Short
        };
        let full = sidebar == SidebarLayout::Full;
        let dense = sidebar == SidebarLayout::Dense;
        self.workspace.nav_layout.set(sidebar);
        let outer_inset = if !compact { space::LG } else { GAP };
        let brand_name = !compact;
        // Keep compact icons near the existing control column as the glass
        // widens. Their neighbouring space can then fit the full labels.
        let trailing_inset = if compact {
            outer_inset + layout.sidebar_width - fluid::RAIL_COMPACT
        } else {
            outer_inset
        };
        let brand = div()
            .h(px(sidebar.titlebar_height()))
            .flex_none()
            .flex()
            .items_center()
            .when(!brand_name, |brand| brand.justify_center())
            .when(brand_name, |brand| brand.px(px(GAP)).gap(px(NAV_LABEL_GAP)))
            .window_control_area(WindowControlArea::Drag)
            .child(mark("mediadeka.svg", px(CONTROL)))
            .when(brand_name, |brand| {
                brand.child(
                    div()
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Mediadeka"),
                )
            });
        let pinned = (!video)
            .then(|| self.pinned_group(compact, !dense, cx))
            .flatten();
        div()
            .id("home-navigation")
            .accessibility_id("home-navigation")
            .role(Role::Navigation)
            .aria_label(crate::tr!("navigation.region"))
            .w(px(layout.sidebar_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .pl(px(outer_inset))
            .pr(px(trailing_inset))
            .when(full, |nav| nav.pt(px(FULL_NAV_TOP_PADDING)))
            .child(brand)
            .child(self.global_section_tabs(compact, cx))
            .when(!video, |nav| {
                nav.child(
                    div()
                        .h(px(fluid::size::SM))
                        .flex_none()
                        .mt(px(space::SM))
                        .mb(px(space::SM))
                        .children(self.sidebar_space_switcher(home, window, cx)),
                )
            })
            .when(video, |nav| {
                nav.child(
                    self.video_sidebar(
                        compact,
                        if compact {
                            fluid::NAV_DENSE_ROW
                        } else {
                            sidebar.row()
                        },
                        if compact {
                            fluid::NAV_DENSE_GAP
                        } else {
                            sidebar.gap()
                        },
                        cx,
                    )
                    .mt(px(space::SM))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll(),
                )
            })
            .when(!video, |nav| {
                nav.child(
                    div()
                        .id("music-navigation-scroll")
                        .track_scroll(&self.workspace.nav_scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap(px(sidebar.gap()))
                                .when(full, |links| links.mt(px(FULL_NAV_LINK_MARGIN)))
                                .children(self.sidebar_highlight(sidebar, window, cx))
                                .children(PRIMARY.into_iter().enumerate().map(|(index, link)| {
                                    self.reveal_sidebar_focus(
                                        link.id,
                                        self.music_nav_link(
                                            link,
                                            12 + index as isize,
                                            compact,
                                            sidebar,
                                            cx,
                                        ),
                                    )
                                }))
                                .when(full, |links| {
                                    links
                                        .child(section_label(crate::tr!("navigation.library")))
                                        .child(
                                            div()
                                                .id("studio-library-links")
                                                .role(Role::Group)
                                                .aria_label(crate::tr!("navigation.library"))
                                                .tab_index(15)
                                                .tab_group()
                                                .tab_stop(false)
                                                .flex()
                                                .flex_col()
                                                .gap(px(sidebar.gap()))
                                                .children(
                                                    sidebar
                                                        .library()
                                                        .iter()
                                                        .copied()
                                                        .enumerate()
                                                        .map(|(index, link)| {
                                                            self.music_nav_link(
                                                                link,
                                                                index as isize,
                                                                compact,
                                                                sidebar,
                                                                cx,
                                                            )
                                                        }),
                                                ),
                                        )
                                })
                                .when(!full, |links| {
                                    links.children(
                                        sidebar.library().iter().copied().enumerate().map(
                                            |(index, link)| {
                                                self.reveal_sidebar_focus(
                                                    link.id,
                                                    self.music_nav_link(
                                                        link,
                                                        15 + index as isize,
                                                        compact,
                                                        sidebar,
                                                        cx,
                                                    ),
                                                )
                                            },
                                        ),
                                    )
                                }),
                        )
                        .child(self.reveal_sidebar_focus(
                            "home-downloads",
                            self.downloads_link(compact, sidebar, cx),
                        ))
                        .when_some(pinned, |nav, pinned| nav.child(pinned))
                        .when(!self.has_pins(), |nav| nav.child(div().flex_1().min_h_0()))
                        .when(full && home.is_some(), |nav| {
                            nav.child(section_label(crate::tr!("navigation.connections")))
                        })
                        .when(home.is_some(), |nav| {
                            nav.child(div().flex_none().child(self.reveal_sidebar_focus(
                                "home-accounts",
                                self.accounts_card(home, compact, cx),
                            )))
                        })
                        .child(self.reveal_sidebar_focus(
                            TRANSFER.id,
                            self.music_nav_link(TRANSFER, 20, compact, sidebar, cx),
                        )),
                )
            })
            .child(div().h(px(GAP)).flex_none())
            .child(self.music_nav_link(SETTINGS, 21, compact, sidebar, cx))
            .pb(px(if dense { GAP } else { outer_inset }))
    }

    fn reveal_sidebar_focus(&self, id: &'static str, item: impl IntoElement) -> AnyElement {
        RevealFocusedItem {
            id: (gpui::ElementId::from("reveal-sidebar-focus"), id).into(),
            item: item.into_any_element(),
            scroll: self.workspace.nav_scroll.clone(),
            top_clearance: gpui::Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
        .into_any_element()
    }

    fn global_section_tabs(&self, compact: bool, cx: &Context<Self>) -> Stateful<Div> {
        let video = self.workspace.routes.video_section();
        let material = self.glass_controls(cx);
        div()
            .id("app-sections")
            .role(Role::TabList)
            .aria_label(crate::tr!("navigation.sections"))
            .h(px(section_tabs_height(compact)))
            .flex_none()
            .flex()
            .when(compact, |tabs| tabs.flex_col())
            .gap(px(space::XS))
            .children(
                [
                    (
                        "app-section-music",
                        crate::tr!("navigation.music"),
                        IconName::Music2,
                        false,
                    ),
                    (
                        "app-section-video",
                        crate::tr!("navigation.video"),
                        IconName::Video,
                        true,
                    ),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (id, label, glyph, target_video))| {
                    let selected = video == target_video;
                    paint_section_tab(
                        button(id, label, 6 + index as isize)
                            .role(Role::Tab)
                            .aria_selected(selected)
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .justify_center()
                            .gap(px(space::SM))
                            .text_size(crate::ui::theme::interface_px(text::NAVIGATION, cx))
                            .when(compact, |tab| tab.w_full().tooltip(guise::tooltip(label)))
                            .when(!compact, |tab| tab.h_full()),
                        material,
                        selected,
                    )
                    .child(Icon::new(glyph).pixel_size(px(16.)))
                    .when(!compact, |tab| {
                        tab.child(div().min_w_0().truncate().child(label))
                    })
                    .on_activate(cx.listener(move |view, _, window, cx| {
                        if view.is_settings_login() || view.disconnecting() {
                            return;
                        }
                        if target_video {
                            if view.music_page() != Page::Video {
                                view.show_video_page(window, cx);
                            }
                        } else if view.workspace.routes.video_section() {
                            view.remember_page_state(cx);
                            view.workspace.routes.resume_music();
                            view.show_route(window, cx);
                        }
                    }))
                }),
            )
    }

    fn sidebar_highlight(
        &self,
        layout: SidebarLayout,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if self.pinned_current().is_some() {
            self.workspace.nav_visible.set(None);
            return None;
        }
        let Some(end) = layout.selection_offset(self.music_page()) else {
            self.workspace.nav_visible.set(None);
            return None;
        };
        let now = Instant::now();
        let high_contrast = self.fluid_high_contrast(cx);
        let position = self
            .workspace
            .nav_motion
            .as_ref()
            .filter(|motion| {
                !self.reduced_motion
                    && !high_contrast
                    && !crate::ui::native::minimized(window)
                    && motion.layout == layout
                    && motion.to == end
            })
            .and_then(|motion| {
                let progress = motion.progress(now);
                if progress >= 1. {
                    return None;
                }
                window.request_animation_frame();
                Some(motion.position(progress))
            })
            .unwrap_or(end);
        self.workspace.nav_visible.set(Some(position));
        Some(selection_surface(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(position))
                .h(px(layout.row()))
                .rounded(px(radius::CONTROL)),
            high_contrast,
        ))
    }

    fn music_nav_link(
        &self,
        destination: Destination,
        order: isize,
        compact: bool,
        layout: SidebarLayout,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Destination {
            page,
            id,
            label_key,
            glyph,
        } = destination;
        let label = crate::localization::text(label_key);
        let current = layout.current(self.music_page());
        let high_contrast = self.fluid_high_contrast(cx);
        let pinned_current = self.pinned_current().is_some();
        let selected = current == page && !(pinned_current && page == Page::Playlists);
        let link = button(id, label, order)
            .debug_selector(|| id.into())
            .aria_toggled(if selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(selected, |link| {
                link.aria_description(crate::tr!("navigation.current-section"))
            })
            .when(layout == SidebarLayout::Full, |link| {
                link.when_some(page.library_tab(), |link, tab| {
                    link.track_focus(self.library_tab_focus(tab))
                })
            })
            .h(px(layout.row()))
            .flex_none()
            .gap(px(NAV_LABEL_GAP))
            .rounded(px(radius::CONTROL))
            .when(compact, |link| {
                link.justify_center().tooltip(guise::tooltip(label))
            })
            .when(!compact, |link| link.px(px(NAV_INSET)))
            .when(
                selected && matches!(page, Page::Settings | Page::Transfer),
                |link| selection_surface(link, high_contrast),
            )
            .text_color(if selected {
                if high_contrast {
                    gpui::Hsla::from(rgb(fluid::contrast::PRIMARY))
                } else {
                    gpui::Hsla::from(rgb(fluid::PRIMARY))
                }
            } else if high_contrast {
                gpui::Hsla::from(rgb(fluid::contrast::SECONDARY))
            } else {
                gpui::Hsla::from(rgb(fluid::SECONDARY))
            })
            .text_size(crate::ui::theme::interface_px(text::NAVIGATION, cx))
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            });
        let link = link
            .child(Icon::new(glyph).pixel_size(px(18.)))
            .when(!compact, |link| {
                link.child(div().min_w_0().truncate().child(label))
            });
        let material = self.glass_controls(cx);
        let style = |hovered, pressed, focused| {
            ControlVariant::TextAction.resolve(
                material,
                ControlState {
                    hovered,
                    pressed,
                    focused,
                    ..ControlState::default()
                },
            )
        };
        let hover = style(true, false, false);
        let press = style(false, true, false);
        let focus = style(false, false, true);
        let link = link
            .hover(move |style| style.bg(hover.bg))
            .active(move |style| style.bg(press.bg))
            .focus_visible(move |style| style.border_color(focus.border));
        link.on_activate(cx.listener(move |this, _, window, cx| {
            if page == Page::Video {
                this.show_video_page(window, cx);
            } else {
                this.show_music_page(page, window, cx);
            }
        }))
    }
}

fn section_tabs_height(compact: bool) -> f32 {
    if compact {
        2. * fluid::size::SM + space::XS
    } else {
        fluid::size::SM
    }
}

fn section_label(label: &'static str) -> Div {
    div()
        .h(px(CONTROL_SMALL))
        .flex_none()
        .flex()
        .items_center()
        .px(px(NAV_INSET))
        .text_size(px(text::CAPTION))
        .text_color(rgb(fluid::SECONDARY))
        .child(label)
}

#[cfg(feature = "capture")]
pub(super) fn sidebar_width(progress: f32) -> f32 {
    NAV_COMPACT + (NAV_WIDTH - NAV_COMPACT) * progress
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::{
        appearance::Appearance,
        state::{ActiveSession, HomeContent, Intent, Screen},
        ui::components::scrollbar::scroll_offset,
    };
    use gpui::{Modifiers, TestAppContext, VisualTestContext, size};

    #[test]
    fn tab_reveals_compact_music_rail_destinations() {
        const CHILD: &str = "MEDIADEKA_COMPACT_MUSIC_RAIL_TEST";
        if std::env::var_os(CHILD).is_none() {
            let profile = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "ui::workspace::navigation::tests::tab_reveals_compact_music_rail_destinations",
                    "--exact",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let mut context = TestAppContext::single();
        let window = context.open_window(size(px(800.), px(400.)), |window, cx| {
            crate::ui::theme::install(cx);
            cx.bind_keys([gpui::KeyBinding::new("tab", crate::ui::Tab, None)]);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut context, |view, _, cx| {
                let startup = view.state.begin(Intent::Startup);
                assert!(view.state.finish(
                    &startup,
                    Screen::Home(HomeView {
                        session: ActiveSession::Guest,
                        content: HomeContent::Loading,
                        accounts: Vec::new(),
                        switch_issue: None,
                    })
                ));
                cx.notify();
            })
            .unwrap();
        context.run_until_parked();
        let mut visual = VisualTestContext::from_window(window.into(), &context);
        let visible = |visual: &mut VisualTestContext, target| {
            visual.debug_bounds(target).unwrap().bottom()
                <= visual.debug_bounds("home-settings").unwrap().top()
        };
        assert!(!visible(&mut visual, "home-playlists"));
        let start = visual.debug_bounds("home-history").unwrap().center();
        visual.simulate_click(start, Modifiers::default());
        visual.simulate_keystrokes("tab tab");
        context.run_until_parked();
        assert!(visible(&mut visual, "home-playlists"));
        let playlist_offset = window
            .update(&mut context, |view, _, _| {
                scroll_offset(&view.workspace.nav_scroll)
            })
            .unwrap();
        assert!(playlist_offset > px(0.));
        visual.simulate_keystrokes("tab");
        context.run_until_parked();
        assert!(visible(&mut visual, "home-accounts"));
        let accounts_offset = window
            .update(&mut context, |view, _, _| {
                scroll_offset(&view.workspace.nav_scroll)
            })
            .unwrap();
        assert!(accounts_offset > playlist_offset);
    }
}
