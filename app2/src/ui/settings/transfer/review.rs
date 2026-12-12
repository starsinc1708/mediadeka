use std::{
    ops::{Bound, Range},
    rc::Rc,
};

use gpui::{
    App, AppContext, Context, Div, Entity, FocusHandle, FontWeight, Hsla, IntoElement,
    KeyDownEvent, Role, ScrollHandle, ScrollStrategy, Stateful, Subscription, Toggled,
    UniformListScrollHandle, Window, div, point, prelude::*, px, relative, rgb, uniform_list,
};
use guise::{Icon, IconName, TextInput, TextInputEvent, theme};

use crate::{
    localization,
    model::{SearchQuery, normalized_search},
    providers::ProviderId,
    tr,
    transfer::{Direction, Row, Status, Track},
    trf,
    ui::{
        MainView,
        assets::provider_mark,
        components::{
            Activate, button, fluid_selection_marker,
            glass_control::{Material, Tone},
            music::{fluid_cover, time_label},
            search_input::{self, Scope, SearchInput},
        },
        design_system::materials::{Interaction, Kind},
        fluid_glass::tokens::{self, radius, size, space, text},
        theme::{focus_ring, transparent},
    },
};

use super::{Preview, status_index};

const SOURCE_ORDER: isize = 104;
const SEARCH_ORDER: isize = SOURCE_ORDER - 2;
const FILTERS: [Option<Status>; 5] = [
    None,
    Some(Status::Exact),
    Some(Status::Ambiguous),
    Some(Status::Missing),
    Some(Status::Present),
];

pub(in crate::ui) struct ReviewUi {
    field: Entity<TextInput>,
    _subscription: Subscription,
    source_focus: FocusHandle,
    first_candidate: FocusHandle,
    skip_focus: FocusHandle,
    source_scroll: UniformListScrollHandle,
    candidate_scroll: ScrollHandle,
    filter: Option<Status>,
    search_index: Vec<String>,
    query: Option<SearchQuery>,
    visible: Rc<[usize]>,
    current: Option<usize>,
}

impl ReviewUi {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let field = cx.new(|cx| {
            search_input::editor(
                "transfer-match-search",
                tr!("transfer.review.search"),
                SEARCH_ORDER,
                cx,
            )
            .accessible_name(tr!("transfer.review.search"))
        });
        let subscription =
            cx.subscribe_in(
                &field,
                window,
                |view, field, event, window, cx| match event {
                    TextInputEvent::Change(_) => {
                        let query = field.read(cx).text();
                        let transfer = &mut view.transfer;
                        if let Some(preview) = &transfer.preview {
                            transfer.review.query = SearchQuery::parse(&query);
                            transfer.review.update_projection(preview);
                            cx.notify();
                        }
                    }
                    TextInputEvent::Submit(_) => {
                        view.transfer.review.source_focus.focus(window, cx);
                    }
                },
            );
        Self {
            field,
            _subscription: subscription,
            source_focus: cx.focus_handle(),
            first_candidate: cx.focus_handle(),
            skip_focus: cx.focus_handle(),
            source_scroll: UniformListScrollHandle::new(),
            candidate_scroll: ScrollHandle::new(),
            filter: None,
            search_index: Vec::new(),
            query: None,
            visible: Rc::default(),
            current: None,
        }
    }

    pub(super) fn set_preview(&mut self, preview: Option<&Preview>, cx: &mut Context<MainView>) {
        self.query = None;
        self.current = None;
        self.source_scroll = UniformListScrollHandle::new();
        self.candidate_scroll = ScrollHandle::new();
        self.field.update(cx, |field, cx| {
            field.set_placeholder(tr!("transfer.review.search"), cx);
            field.clear(cx);
        });
        if let Some(preview) = preview {
            self.filter = (!preview.unresolved.is_empty()).then_some(Status::Ambiguous);
            self.search_index = preview
                .plan
                .rows
                .iter()
                .map(|row| {
                    let track = &row.source;
                    normalized_search(&format!(
                        "{} {} {} {}",
                        track.title,
                        track.artist,
                        track.album.as_deref().unwrap_or_default(),
                        row.collection
                    ))
                })
                .collect();
            self.update_projection(preview);
        } else {
            self.filter = None;
            self.search_index.clear();
            self.visible = Rc::default();
        }
    }

    fn update_projection(&mut self, preview: &Preview) {
        let matches = |index: &usize| {
            self.query.as_ref().is_none_or(|query| {
                self.search_index
                    .get(*index)
                    .is_some_and(|text| query.matches_index(text))
            })
        };
        self.visible = if let Some(status) = self.filter {
            preview.rows[status_index(status)]
                .iter()
                .copied()
                .filter(matches)
                .collect()
        } else {
            (0..preview.plan.rows.len()).filter(matches).collect()
        };
        let current = self
            .current
            .filter(|index| self.visible.binary_search(index).is_ok())
            .or_else(|| {
                self.visible
                    .iter()
                    .copied()
                    .find(|index| preview.unresolved.contains(index))
            })
            .or_else(|| self.visible.first().copied());
        self.set_current(current, ScrollStrategy::Top);
    }

    fn set_current(&mut self, current: Option<usize>, strategy: ScrollStrategy) {
        if self.current != current {
            self.candidate_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.current = current;
        if let Some(current) = current
            && let Ok(position) = self.visible.binary_search(&current)
        {
            if strategy == ScrollStrategy::Top {
                self.source_scroll.scroll_to_item_strict(position, strategy);
            } else {
                self.source_scroll.scroll_to_item(position, strategy);
            }
        }
    }

    fn next_unresolved(&self, preview: &Preview, current: usize) -> Option<usize> {
        preview
            .unresolved
            .range((Bound::Excluded(current), Bound::Unbounded))
            .chain(preview.unresolved.range(..current))
            .copied()
            .find(|index| self.visible.binary_search(index).is_ok())
    }
}

impl MainView {
    pub(super) fn transfer_review(
        &self,
        preview: &Preview,
        enabled: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let material = self.glass_controls(cx);
        let compact = f32::from(window.viewport_size().width) < 980.
            || f32::from(window.viewport_size().height) < 500.;
        let (source, destination) = review_endpoints(preview.plan.request.direction);
        let selected = self
            .transfer
            .review
            .current
            .and_then(|index| preview.plan.rows.get(index).map(|row| (index, row)));
        div()
            .id("transfer-review")
            .accessibility_id("transfer-review")
            .role(Role::Group)
            .aria_label(tr!("transfer.review.title"))
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .flex_1()
            .gap(px(space::SM))
            .child(self.transfer_review_filters(preview, enabled, material, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(space::SM))
                    .child(self.transfer_review_source(source, enabled, compact, material, cx))
                    .child(self.transfer_review_candidates(
                        selected,
                        destination,
                        enabled,
                        compact,
                        material,
                        cx,
                    )),
            )
    }

    fn transfer_review_filters(
        &self,
        preview: &Preview,
        enabled: bool,
        material: Material,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let filter = self.transfer.review.filter;
        div()
            .id("transfer-review-filters")
            .role(Role::Group)
            .aria_label(tr!("transfer.review.filters"))
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::XS))
            .children(FILTERS.into_iter().enumerate().map(|(index, status)| {
                let count = status.map_or(preview.plan.rows.len(), |status| {
                    preview.rows[status_index(status)].len()
                });
                let name = filter_label(status);
                let label = trf!("transfer.filter-count", label = name, count = number(count));
                let active = status == filter;
                material
                    .paint_enabled(
                        button(
                            format!("transfer-review-filter-{index}"),
                            label,
                            90 + index as isize,
                        )
                        .role(Role::RadioButton)
                        .aria_toggled(toggled(active))
                        .h(px(size::XS))
                        .gap(px(space::XS))
                        .px(px(space::SM))
                        .rounded(px(radius::CONTROL))
                        .text_size(px(text::CAPTION))
                        .when(status == Some(Status::Ambiguous), |control| {
                            control.aria_description(trf!(
                                "transfer.unresolved",
                                count = number(preview.unresolved.len())
                            ))
                        })
                        .child(name)
                        .child(div().text_size(px(text::UTILITY)).child(number(count))),
                        if active { Tone::Selected } else { Tone::Quiet },
                        enabled,
                    )
                    .when(enabled, |control| {
                        control.on_activate(cx.listener(move |view, _, _, cx| {
                            if let Some(preview) = &view.transfer.preview {
                                view.transfer.review.filter = status;
                                view.transfer.review.update_projection(preview);
                                cx.notify();
                            }
                        }))
                    })
            }))
            .when(!preview.unresolved.is_empty(), |row| {
                let label = trf!(
                    "transfer.unresolved",
                    count = number(preview.unresolved.len())
                );
                row.child(
                    div()
                        .id("transfer-unresolved")
                        .accessibility_id("transfer-unresolved")
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .ml_auto()
                        .px(px(space::XS))
                        .text_size(px(text::CAPTION))
                        .text_color(rgb(tokens::WARNING))
                        .child(label),
                )
            })
    }

    fn transfer_review_source(
        &self,
        provider: ProviderId,
        enabled: bool,
        compact: bool,
        material: Material,
        cx: &Context<Self>,
    ) -> Div {
        let review = &self.transfer.review;
        let visible = review.visible.clone();
        let weak = cx.entity().downgrade();
        let count = visible.len();
        let list = uniform_list(
            "transfer-review-source-rows",
            count,
            move |indices: Range<usize>, _, cx| {
                let Some(entity) = weak.upgrade() else {
                    return Vec::new();
                };
                let view = entity.read(cx);
                let Some(preview) = &view.transfer.preview else {
                    return Vec::new();
                };
                indices
                    .filter_map(|position| {
                        let &index = visible.get(position)?;
                        let row = preview.plan.rows.get(index)?;
                        let entity = weak.clone();
                        Some(
                            source_row(
                                row,
                                index,
                                view.transfer.review.current == Some(index),
                                compact,
                                material,
                                cx,
                            )
                            .when(enabled, |row| {
                                row.on_activate(move |_, window, cx| {
                                    let _ = entity.update(cx, |view, cx| {
                                        view.review_select_source(index, window, cx);
                                    });
                                })
                            }),
                        )
                    })
                    .collect()
            },
        )
        .track_scroll(&review.source_scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        let caption = trf!("transfer.review.track-count", count = number(count));
        review_pane(material)
            .w(relative(if compact { 0.46 } else { 0.43 }))
            .flex_none()
            .child(pane_heading(
                "transfer-review-source",
                tr!("transfer.review.source"),
                provider,
                Some(caption),
                cx,
            ))
            .child(div().flex_none().px(px(space::SM)).child(SearchInput::new(
                "transfer-match-search",
                review.field.clone(),
                material,
                Scope::Local,
                SEARCH_ORDER + 1,
                true,
            )))
            .child(
                div()
                    .id("transfer-review-source-list")
                    .accessibility_id("transfer-review-source-list")
                    .role(Role::ListBox)
                    .aria_label(tr!("transfer.review.source"))
                    .aria_description(tr!("transfer.review.list-keys"))
                    .track_focus(
                        &review
                            .source_focus
                            .clone()
                            .tab_index(SOURCE_ORDER)
                            .tab_stop(enabled && count > 0),
                    )
                    .tab_index(SOURCE_ORDER)
                    .tab_stop(enabled && count > 0)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .p(px(space::XS))
                    .border_1()
                    .border_color(transparent())
                    .focus_visible(|style| style.border_color(focus_ring()))
                    .rounded(px(radius::CONTROL))
                    .on_key_down(cx.listener(move |view, event, window, cx| {
                        if enabled {
                            view.review_source_key(event, window, cx);
                        }
                    }))
                    .when(count > 0, |content| content.child(list))
                    .when(count == 0, |content| {
                        let query = review.query.is_some();
                        content.child(empty_review(
                            "transfer-review-source-empty",
                            if query {
                                tr!("transfer.review.empty-search")
                            } else {
                                tr!("transfer.no-matches")
                            },
                            cx,
                        ))
                    }),
            )
    }

    fn transfer_review_candidates(
        &self,
        selected: Option<(usize, &Row)>,
        provider: ProviderId,
        enabled: bool,
        compact: bool,
        material: Material,
        cx: &Context<Self>,
    ) -> Div {
        let review = &self.transfer.review;
        let pane = review_pane(material).flex_1().child(pane_heading(
            "transfer-review-destination",
            tr!("transfer.review.candidates"),
            provider,
            None,
            cx,
        ));
        let Some((index, row)) = selected else {
            return pane.child(empty_review(
                "transfer-review-no-selection",
                tr!("transfer.review.choose-track"),
                cx,
            ));
        };
        let selectable = row.status == Status::Ambiguous && enabled;
        let scroll = review.candidate_scroll.clone();
        let source_details = track_details(&row.source, Some(&row.collection));
        let body = div()
            .id("transfer-review-candidate-controls")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(space::XS))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "left"
                    && event.keystroke.modifiers == Default::default()
                {
                    view.transfer.review.source_focus.focus(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("transfer-review-context")
                    .accessibility_id("transfer-review-context")
                    .role(Role::Heading)
                    .aria_label(format!("{} \u{b7} {}", row.source.title, source_details))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(space::SM))
                    .mx(px(space::SM))
                    .pb(px(space::XS))
                    .border_b_1()
                    .border_color(theme(cx).border())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(text::METADATA))
                                    .child(row.source.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(text::CAPTION))
                                    .text_color(theme(cx).dimmed())
                                    .child(if compact {
                                        source_details
                                    } else {
                                        row.source.artist.clone()
                                    }),
                            )
                            .when(!compact, |d| d.child(recording_line(&row.source, cx))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(text::CAPTION))
                            .child(track_duration(&row.source)),
                    )
                    .child(status_glyph(row, cx)),
            )
            .child(
                div()
                    .id("transfer-review-candidate-scroll")
                    .track_scroll(&scroll)
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .px(px(space::XS))
                    .when(row.candidates.is_empty(), |list| {
                        list.child(empty_review(
                            "transfer-review-no-candidates",
                            tr!("transfer.review.no-candidates"),
                            cx,
                        ))
                    })
                    .children(row.candidates.iter().enumerate().map(|(choice, track)| {
                        let key = format!("transfer-candidate-{index}-{choice}");
                        let selected = row.selected == Some(choice);
                        let details = track_details(track, None);
                        let duration = track_duration(track);
                        let metadata = format!("{details} \u{b7} {duration}");
                        let label =
                            trf!("transfer.candidate", title = track.title, info = metadata);
                        let action = button(key, label.clone(), SOURCE_ORDER + 1 + choice as isize)
                            .role(if row.status == Status::Ambiguous {
                                Role::RadioButton
                            } else {
                                Role::ListItem
                            })
                            .tab_stop(selectable)
                            .when(row.status == Status::Ambiguous, |control| {
                                control.aria_toggled(toggled(selected))
                            })
                            .when(selectable && choice == 0, |control| {
                                control.track_focus(
                                    &review
                                        .first_candidate
                                        .clone()
                                        .tab_index(SOURCE_ORDER + 1)
                                        .tab_stop(true),
                                )
                            })
                            .w_full()
                            .min_w_0()
                            .h(px(if compact {
                                size::LG
                            } else {
                                size::PLAY + space::LG
                            }))
                            .px(px(space::SM))
                            .gap(px(space::SM))
                            .rounded(px(radius::CONTROL))
                            .tooltip(guise::tooltip(label))
                            .child(
                                fluid_cover(
                                    track.cover.as_deref(),
                                    Some(crate::ui::fluid_glass::artwork::Seed::scene(
                                        "transfer",
                                        &[&track.artist, &track.title],
                                    )),
                                    size::XS,
                                    radius::THUMB,
                                )
                                .flex_none(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(text::METADATA))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(track.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(text::CAPTION))
                                            .text_color(theme(cx).dimmed())
                                            .child(if compact {
                                                details
                                            } else {
                                                track.artist.clone()
                                            }),
                                    )
                                    .when(!compact, |d| d.child(recording_line(track, cx))),
                            )
                            .when(track.duration_ms > 0, |control| {
                                control.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(text::CAPTION))
                                        .text_color(theme(cx).dimmed())
                                        .child(duration),
                                )
                            })
                            .when(selected, |control| {
                                control.child(
                                    Icon::new(IconName::Check)
                                        .pixel_size(px(text::METADATA))
                                        .color(Hsla::from(rgb(tokens::SUCCESS))),
                                )
                            });
                        let tone = if selected {
                            Tone::Selected
                        } else {
                            Tone::Quiet
                        };
                        let action = if row.status == Status::Ambiguous {
                            material.paint_enabled(action, tone, selectable)
                        } else {
                            material.paint(action.cursor_default(), tone)
                        };
                        let action = action.when(selectable, |control| {
                            control.on_activate(cx.listener(move |view, _, window, cx| {
                                view.review_resolve(index, Some(choice), window, cx);
                            }))
                        });
                        crate::ui::components::focus_reveal::RevealFocusedItem {
                            id: format!("transfer-review-candidate-reveal-{index}-{choice}").into(),
                            item: action.into_any_element(),
                            scroll: scroll.clone(),
                            top_clearance: gpui::Pixels::ZERO,
                            #[cfg(all(test, windows, feature = "capture"))]
                            capture: None,
                        }
                    })),
            )
            .when(row.status == Status::Ambiguous, |body| {
                body.child(
                    div().flex_none().px(px(space::SM)).pb(px(space::XS)).child(
                        material
                            .paint_enabled(
                                button(
                                    format!("transfer-skip-{index}"),
                                    tr!("transfer.skip-match"),
                                    SOURCE_ORDER + 50,
                                )
                                .track_focus(
                                    &review
                                        .skip_focus
                                        .clone()
                                        .tab_index(SOURCE_ORDER + 20)
                                        .tab_stop(selectable),
                                )
                                .role(Role::RadioButton)
                                .aria_toggled(toggled(row.skipped))
                                .h(px(size::XS))
                                .px(px(space::SM))
                                .rounded(px(radius::CONTROL))
                                .text_size(px(text::CAPTION))
                                .child(tr!("transfer.skip-match")),
                                if row.skipped {
                                    Tone::Selected
                                } else {
                                    Tone::Quiet
                                },
                                selectable,
                            )
                            .when(selectable, |control| {
                                control.on_activate(cx.listener(move |view, _, window, cx| {
                                    view.review_resolve(index, None, window, cx);
                                }))
                            }),
                    ),
                )
            });
        pane.child(body)
    }

    fn review_select_source(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let review = &mut self.transfer.review;
        if review.visible.binary_search(&index).is_ok() {
            review.set_current(Some(index), ScrollStrategy::Nearest);
            review.source_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn review_source_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers != Default::default() {
            return;
        }
        let review = &self.transfer.review;
        let Some(index) = review.current else {
            return;
        };
        let Ok(position) = review.visible.binary_search(&index) else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let next = match key {
            "up" => position.saturating_sub(1),
            "down" => position.saturating_add(1),
            "home" => 0,
            "end" => review.visible.len().saturating_sub(1),
            "enter" | "right" => {
                if let Some(row) = self
                    .transfer
                    .preview
                    .as_ref()
                    .and_then(|preview| preview.plan.rows.get(index))
                    && row.status == Status::Ambiguous
                {
                    if row.candidates.is_empty() {
                        review.skip_focus.focus(window, cx);
                    } else {
                        review.first_candidate.focus(window, cx);
                    }
                    cx.stop_propagation();
                }
                return;
            }
            _ => return,
        };
        if let Some(&next) = review.visible.get(next) {
            self.review_select_source(next, window, cx);
        }
        cx.stop_propagation();
    }

    fn review_resolve(
        &mut self,
        index: usize,
        selected: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.transfer.review.current != Some(index) {
            return;
        }
        self.choose_transfer_candidate(index, selected, cx);
        if let Some(preview) = &self.transfer.preview {
            let review = &mut self.transfer.review;
            if let Some(next) = review.next_unresolved(preview, index) {
                review.set_current(Some(next), ScrollStrategy::Nearest);
            }
            review.source_focus.focus(window, cx);
            cx.notify();
        }
    }
}

fn review_pane(material: Material) -> Div {
    let surface = material.kind(Kind::SmokedGlass).style(Interaction::Rest);
    div()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(radius::INPUT))
        .border_1()
        .border_color(surface.edge.unwrap_or_else(transparent))
        .bg(surface.flat)
        .gap(px(space::XS))
}

fn pane_heading(
    id: &'static str,
    label: &'static str,
    provider: ProviderId,
    count: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Heading)
        .aria_label(format!("{label} \u{b7} {}", provider.display_name()))
        .flex_none()
        .flex()
        .items_center()
        .min_w_0()
        .h(px(size::SM))
        .px(px(space::SM))
        .gap(px(space::SM))
        .child(div().flex_none().child(provider_mark(provider, 16.)))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(text::METADATA))
                .child(label),
        )
        .children(count.map(|count| {
            div()
                .ml_auto()
                .flex_none()
                .text_size(px(text::CAPTION))
                .text_color(theme(cx).dimmed())
                .child(count)
        }))
}

fn source_row(
    row: &Row,
    index: usize,
    active: bool,
    compact: bool,
    material: Material,
    cx: &App,
) -> Stateful<Div> {
    let track = &row.source;
    let details = track_details(track, Some(&row.collection));
    let label = format!(
        "{} \u{b7} {details} \u{b7} {} \u{b7} {}",
        track.title,
        track_duration(track),
        row_label(row),
    );
    let entry = button(
        format!("transfer-match-{index}"),
        label.clone(),
        SOURCE_ORDER,
    )
    .role(Role::ListBoxOption)
    .aria_selected(active)
    .tab_stop(false)
    .w_full()
    .relative()
    .min_w_0()
    .h(px(if compact { size::LG } else { size::PLAY }))
    .px(px(space::SM))
    .gap(px(space::SM))
    .rounded(px(radius::CONTROL))
    .tooltip(guise::tooltip(label))
    .child(
        fluid_cover(
            track.cover.as_deref(),
            Some(crate::ui::fluid_glass::artwork::Seed::scene(
                "transfer",
                &[&track.artist, &track.title],
            )),
            size::XS,
            radius::THUMB,
        )
        .flex_none(),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(px(text::METADATA))
                    .font_weight(FontWeight::MEDIUM)
                    .child(track.title.clone()),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(text::CAPTION))
                    .text_color(theme(cx).dimmed())
                    .child(details),
            ),
    )
    .when(!compact, |d| {
        d.child(
            div()
                .flex_none()
                .text_size(px(text::CAPTION))
                .text_color(theme(cx).dimmed())
                .child(track_duration(track)),
        )
    })
    .child(status_glyph(row, cx))
    .when(active, |entry| {
        entry
            .aria_active_descendant()
            .child(fluid_selection_marker(material.contrast()))
    });
    material.paint(entry, if active { Tone::Selected } else { Tone::Quiet })
}

fn status_glyph(row: &Row, cx: &App) -> Div {
    let (glyph, color) = if row.skipped {
        (IconName::Minus, theme(cx).dimmed().hsla())
    } else {
        match row.status {
            Status::Exact => (IconName::Check, rgb(tokens::SUCCESS).into()),
            Status::Ambiguous if row.selected.is_some() => {
                (IconName::Check, rgb(tokens::SUCCESS).into())
            }
            Status::Ambiguous => (IconName::CircleHelp, rgb(tokens::WARNING).into()),
            Status::Missing => (IconName::CircleMinus, theme(cx).dimmed().hsla()),
            Status::Present => (IconName::CheckCheck, rgb(tokens::SUCCESS).into()),
        }
    };
    status_icon(glyph, color)
}

fn status_icon(glyph: IconName, color: Hsla) -> Div {
    div()
        .flex_none()
        .size(px(size::XS))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(glyph).pixel_size(px(text::BODY)).color(color))
}

fn empty_review(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(label)
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(space::SM))
        .text_size(px(text::CAPTION))
        .text_color(theme(cx).dimmed())
        .child(label)
}

fn filter_label(status: Option<Status>) -> &'static str {
    match status {
        None => tr!("transfer.all-matches"),
        Some(Status::Exact) => tr!("transfer.review.exact"),
        Some(Status::Ambiguous) => tr!("transfer.review.ambiguous"),
        Some(Status::Missing) => tr!("transfer.missing"),
        Some(Status::Present) => tr!("transfer.present"),
    }
}

fn row_label(row: &Row) -> &'static str {
    if row.skipped {
        tr!("transfer.review.skipped")
    } else if row.status == Status::Ambiguous && row.selected.is_some() {
        tr!("transfer.review.chosen")
    } else {
        filter_label(Some(row.status))
    }
}

fn rating(track: &Track) -> &'static str {
    match track.explicit {
        Some(true) => tr!("transfer.explicit"),
        Some(false) => tr!("transfer.clean"),
        None => tr!("transfer.unknown-rating"),
    }
}
fn recording_line(track: &Track, cx: &App) -> Div {
    div()
        .truncate()
        .text_size(px(text::CAPTION))
        .text_color(theme(cx).dimmed())
        .child(
            [Some(rating(track)), track.album.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
        )
}
fn track_details(track: &Track, attributed_to: Option<&str>) -> String {
    [
        Some(track.artist.as_str()),
        track.album.as_deref(),
        attributed_to,
        Some(rating(track)),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.trim().is_empty())
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

fn track_duration(track: &Track) -> String {
    if track.duration_ms > 0 {
        time_label(track.duration_ms as f64 / 1000.)
    } else {
        tr!("transfer.unknown-duration").to_owned()
    }
}

fn review_endpoints(direction: Direction) -> (ProviderId, ProviderId) {
    match direction {
        Direction::SpotifyToYandex | Direction::Both => {
            (ProviderId::Spotify, ProviderId::YandexMusic)
        }
        Direction::YandexToSpotify => (ProviderId::YandexMusic, ProviderId::Spotify),
    }
}

fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

fn number(count: usize) -> String {
    localization::active().integer(count as u64)
}
