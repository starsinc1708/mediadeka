use gpui::{Context, Div, Role, Stateful, Toggled, Window, div, prelude::*, px};
use guise::{Icon, IconName};

use crate::{
    music::library::{TrackAdded, TrackEncoding, TrackFilters, TrackVersion},
    tr, trf,
    ui::{
        Escape, MainView,
        components::{Activate, button, overlay::MenuLayout},
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::tokens::{size, space, text},
        theme::secondary,
    },
};

impl MainView {
    pub(in crate::ui::music::collections) fn close_track_filters(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let table = &mut self.music.track_table;
        if !table.filters_open {
            return false;
        }
        table.filters_open = false;
        window.focus(&table.filters_trigger, cx);
        cx.notify();
        true
    }

    pub(super) fn track_filters_trigger(&self, window: &Window, cx: &Context<Self>) -> Div {
        let table = &self.music.track_table;
        let material = self.glass_controls(cx);
        let location = &self.music.collections.location;
        let count = location.track_filters.count()
            + usize::from(location.downloaded)
            + usize::from(!location.sources.is_empty());
        let label = if count > 0 {
            trf!("library.filters-count", count = count)
        } else {
            tr!("library.filters").to_owned()
        };
        let trigger = ControlVariant::SelectTrigger
            .paint(
                button("tracks-filters-trigger", label.clone(), 32)
                    .track_focus(&table.filters_trigger)
                    .size(px(size::SM))
                    .flex_none()
                    .justify_center()
                    .tooltip(guise::tooltip(label))
                    .child(Icon::new(IconName::SlidersHorizontal).pixel_size(px(space::LG))),
                material,
                ControlState {
                    active: count > 0,
                    expanded: table.filters_open,
                    ..ControlState::default()
                },
            )
            .on_toggle(
                table.filters_open,
                cx.listener(|view, _, window, cx| {
                    if !view.close_track_filters(window, cx) {
                        let table = &mut view.music.track_table;
                        table.filters_open = true;
                        window.focus(&table.filters_first, cx);
                        cx.notify();
                    }
                }),
            );
        table
            .filters_anchor
            .capture(trigger)
            .when(table.filters_open, |trigger| {
                let layout = MenuLayout::new(window, 442.).with_viewport_budget(0.65, px(244.));
                trigger.child(layout.place(
                    table.filters_anchor.get(),
                    false,
                    (7, 0),
                    self.track_filters_panel(layout, cx),
                    !self.reduced_motion && !material.contrast(),
                    cx.listener(|view, _, window, cx| {
                        view.close_track_filters(window, cx);
                        cx.stop_propagation();
                    }),
                ))
            })
    }

    fn track_filters_panel(&self, layout: MenuLayout, cx: &Context<Self>) -> Stateful<Div> {
        let location = &self.music.collections.location;
        let filters = location.track_filters;
        let has_accounts = self
            .state
            .home_view()
            .is_some_and(|(home, _)| !home.accounts.is_empty());
        let quality = [
            (
                TrackEncoding::Lossless,
                "track-filter-lossless",
                tr!("library.filter.lossless"),
            ),
            (
                TrackEncoding::Lossy,
                "track-filter-lossy",
                tr!("library.filter.lossy"),
            ),
            (
                TrackEncoding::Unknown,
                "track-filter-quality-unknown",
                tr!("library.filter.unknown"),
            ),
        ];
        let version = [
            (
                TrackVersion::Live,
                "track-filter-live",
                tr!("library.filter.live"),
            ),
            (
                TrackVersion::Remaster,
                "track-filter-remaster",
                tr!("library.filter.remaster"),
            ),
            (
                TrackVersion::Remix,
                "track-filter-remix",
                tr!("library.filter.remix"),
            ),
            (
                TrackVersion::Acoustic,
                "track-filter-acoustic",
                tr!("library.filter.acoustic"),
            ),
            (
                TrackVersion::Unmarked,
                "track-filter-unmarked",
                tr!("library.filter.unmarked"),
            ),
        ];
        let added = [
            (
                TrackAdded::Recent,
                "track-filter-month",
                tr!("library.filter.last-month"),
            ),
            (
                TrackAdded::Year,
                "track-filter-year",
                tr!("library.filter.last-year"),
            ),
            (
                TrackAdded::Unknown,
                "track-filter-undated",
                tr!("library.filter.unknown"),
            ),
        ];
        let material = self.glass_controls(cx);
        layout
            .frame(
                "tracks-filter-options",
                tr!("library.filter-panel"),
                material,
            )
            .role(Role::Group)
            .gap(px(space::XS))
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                view.close_track_filters(window, cx);
                cx.stop_propagation();
            }))
            .child(
                track_filter_row(tr!("library.filter.availability")).child(
                    self.library_download_filter(false, 33, cx)
                        .track_focus(&self.music.track_table.filters_first),
                ),
            )
            .when(has_accounts, |panel| {
                panel.child(
                    track_filter_row(tr!("library.services-column"))
                        .child(self.track_source_filters(cx)),
                )
            })
            .child(track_filter_row(tr!("library.filter.quality")).children(
                self.track_filter_options(
                    quality,
                    filters.quality,
                    61,
                    |filters| &mut filters.quality,
                    cx,
                ),
            ))
            .child(track_filter_row(tr!("library.filter.version")).children(
                self.track_filter_options(
                    version,
                    filters.version,
                    64,
                    |filters| &mut filters.version,
                    cx,
                ),
            ))
            .child(
                track_filter_row(tr!("playlist.column.date-added")).children(
                    self.track_filter_options(
                        added,
                        filters.added,
                        69,
                        |filters| &mut filters.added,
                        cx,
                    ),
                ),
            )
            .when(
                filters.count() > 0 || location.downloaded || !location.sources.is_empty(),
                |panel| {
                    let reset = tr!("library.reset-filters");
                    panel.child(
                        ControlVariant::TextAction
                            .paint(
                                button("tracks-clear-filters", reset, 72)
                                    .flex_none()
                                    .h(px(size::SM))
                                    .px(px(space::SM))
                                    .text_size(px(text::CAPTION))
                                    .child(reset),
                                material,
                                ControlState::default(),
                            )
                            .on_activate(cx.listener(|view, _, window, cx| {
                                let mut preset = crate::ui::workspace::SpaceView::from_location(
                                    &view.music.collections.location,
                                );
                                preset.downloaded = false;
                                view.change_library_view(
                                    |location| {
                                        location.sources.clear();
                                        location.track_filters = TrackFilters::default();
                                    },
                                    Some(preset),
                                    cx,
                                );
                                view.close_track_filters(window, cx);
                            })),
                    )
                },
            )
    }

    fn track_filter_options<T: Copy + Eq + 'static, const N: usize>(
        &self,
        options: [(T, &'static str, &'static str); N],
        selected: Option<T>,
        tab_order: isize,
        field: fn(&mut TrackFilters) -> &mut Option<T>,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let material = self.glass_controls(cx);
        options
            .into_iter()
            .enumerate()
            .map(|(index, (value, id, label))| {
                let active = selected == Some(value);
                let button = button(id, label, tab_order + index as isize)
                    .role(Role::CheckBox)
                    .aria_toggled(Toggled::from(active))
                    .flex_none()
                    .h(px(size::SM))
                    .text_size(px(text::CAPTION))
                    .px(px(space::SM))
                    .child(label);
                ControlVariant::TextAction
                    .paint(
                        button,
                        material,
                        ControlState {
                            active,
                            ..ControlState::default()
                        },
                    )
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.change_library_filters(
                            |location| {
                                let option = field(&mut location.track_filters);
                                *option = if *option == Some(value) {
                                    None
                                } else {
                                    Some(value)
                                };
                            },
                            cx,
                        );
                    }))
            })
            .collect()
    }
}

fn track_filter_row(title: &'static str) -> Div {
    div()
        .w_full()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(space::XS))
        .child(
            div()
                .w(px(90.))
                .flex_none()
                .text_size(px(text::CAPTION))
                .text_color(secondary())
                .child(title),
        )
}
