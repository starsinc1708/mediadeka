use crate::tr;

use gpui::{
    Context, Div, FocusHandle, FontWeight, MouseButton, Role, SharedString, Stateful, Window,
    accesskit::Toggled, div, hsla, prelude::*, px, rgb,
};
use guise::{Button, Icon, IconName, Variant};

use crate::{
    music::likes::Match,
    providers::ProviderId,
    ui::{
        MainView,
        assets::provider_mark,
        components::{Activate, button, heading, music::time_label, overlay},
        design_system::controls::{ControlState, ControlVariant},
        theme::{ACCENT, ELEVATED, primary, secondary, surface_border},
    },
};

use super::{Arc, Destination, Dialog, Mutation, Presentation, Provider, State};

#[derive(Clone, Copy)]
pub(in crate::ui) enum TrackLikeChoice {
    Destination(usize),
    Candidate(usize),
}

impl MainView {
    pub(in crate::ui) fn like_menu_focus(&self) -> Option<&FocusHandle> {
        self.likes
            .dialog
            .as_ref()
            .filter(|dialog| dialog.presentation == Presentation::Modal)?;
        self.likes.focus.as_ref()
    }

    pub(super) fn focus_likes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.likes.focus.get_or_insert_with(|| cx.focus_handle());
        window.focus(focus, cx);
    }

    pub(in crate::ui) fn close_like_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .likes
            .dialog
            .as_ref()
            .is_none_or(|dialog| dialog.presentation != Presentation::Modal)
        {
            return false;
        }
        if let Some(dialog) = self.likes.dialog.take()
            && let Some(restore) = dialog.return_focus
        {
            window.focus(&restore, cx);
        }
        self.likes.held = None;
        cx.notify();
        true
    }

    pub(in crate::ui) fn like_overlay(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let dialog = self
            .likes
            .dialog
            .as_ref()
            .filter(|dialog| dialog.presentation == Presentation::Modal)?;
        let max_height = (f32::from(window.viewport_size().height) - 58.).max(285.);
        let material = self.glass_controls(cx);
        let overlay = div()
            .id("like-destinations-overlay")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.56))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.close_like_menu(window, cx);
                    cx.stop_propagation();
                }),
            );
        let panel = div()
            .id("like-destinations-menu")
            .debug_selector(|| "like-destinations-menu".into())
            .accessibility_id("like-destinations-menu")
            .role(Role::Menu)
            .aria_label(tr!("likes.destinations"))
            .when_some(self.likes.focus.as_ref(), |panel, focus| {
                panel.track_focus(focus)
            })
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(440.))
            .max_h(px(max_height))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .rounded(px(13.))
            .border_1()
            .border_color(surface_border())
            .bg(rgb(ELEVATED));
        let panel = overlay::menu_surface(panel, material)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading(tr!("likes.destinations"), 21.))
                    .child(
                        Button::new("like-menu-close", tr!("likes.close"))
                            .variant(Variant::Subtle)
                            .tab_order(751)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.close_like_menu(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(secondary())
                    .child(format!(
                        "{} · {}",
                        dialog.subject.track.title, dialog.subject.track.artist
                    )),
            )
            .child(
                div()
                    .id("like-menu-scroll")
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .when_some(dialog.error.as_ref(), |body, error| {
                        body.child(notice("like-menu-error", error.clone()))
                    })
                    .when(dialog.choices.is_none() && dialog.error.is_none(), |body| {
                        body.child(notice("like-loading", tr!("likes.loading").into()))
                    })
                    .children(
                        dialog
                            .choices
                            .iter()
                            .flatten()
                            .enumerate()
                            .map(|(index, row)| self.like_destination_row(index, row, None, cx)),
                    ),
            );
        Some(overlay.child(panel))
    }

    fn can_activate_like_destination(&self, dialog: &Dialog, row: &Destination) -> bool {
        row.can_retry()
            && row.profile.as_deref() == self.likes.profile(row.provider)
            && dialog
                .search
                .as_ref()
                .is_none_or(|(provider, _)| Some(*provider) != row.provider)
            && self
                .likes
                .pending_mark(
                    &dialog.subject.identity,
                    row.provider,
                    row.profile.as_deref(),
                )
                .is_none()
    }

    pub(in crate::ui) fn track_like_status(&self) -> Option<Stateful<Div>> {
        let dialog = self
            .likes
            .dialog
            .as_ref()
            .filter(|dialog| dialog.presentation == Presentation::TrackSubmenu);
        if let Some(error) = dialog.and_then(|dialog| dialog.error.as_ref()) {
            return Some(notice("like-menu-error", error.clone()));
        }
        dialog
            .is_some_and(|dialog| dialog.choices.is_none())
            .then(|| notice("like-loading", tr!("likes.loading").into()))
    }

    pub(in crate::ui) fn track_like_choices(&self) -> Vec<(TrackLikeChoice, bool)> {
        let Some(dialog) = self
            .likes
            .dialog
            .as_ref()
            .filter(|dialog| dialog.presentation == Presentation::TrackSubmenu)
        else {
            return Vec::new();
        };
        let mut choices = Vec::new();
        for (index, row) in dialog.choices.iter().flatten().enumerate() {
            let enabled = self.can_activate_like_destination(dialog, row);
            choices.push((TrackLikeChoice::Destination(index), enabled));
            if let Some((_, candidates)) = dialog
                .candidates
                .as_ref()
                .filter(|(search, _)| search.provider == row.provider)
            {
                choices.extend(
                    (0..candidates.len()).map(|index| (TrackLikeChoice::Candidate(index), enabled)),
                );
            }
        }
        choices
    }

    pub(in crate::ui) fn track_like_row(
        &self,
        choice: TrackLikeChoice,
        layout: overlay::MenuLayout,
        pointed: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let Some(dialog) = self.likes.dialog.as_ref() else {
            return div().into_any_element();
        };
        let submenu = Some((layout, pointed));
        match choice {
            TrackLikeChoice::Destination(index) => dialog
                .choices
                .as_ref()
                .and_then(|rows| rows.get(index))
                .map(|row| {
                    self.like_destination_row(index, row, submenu, cx)
                        .into_any_element()
                }),
            TrackLikeChoice::Candidate(index) => dialog
                .candidates
                .as_ref()
                .and_then(|(_, rows)| rows.get(index))
                .map(|row| {
                    self.like_candidate_row(index, row, submenu, cx)
                        .into_any_element()
                }),
        }
        .unwrap_or_else(|| div().into_any_element())
    }

    pub(in crate::ui) fn activate_like_choice(
        &mut self,
        choice: TrackLikeChoice,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.likes.dialog.as_ref() else {
            return;
        };
        let subject = dialog.subject.clone();
        let (row, mutation) = match choice {
            TrackLikeChoice::Destination(index) => {
                let Some(row) = dialog
                    .choices
                    .as_ref()
                    .and_then(|rows| rows.get(index))
                    .filter(|row| self.can_activate_like_destination(dialog, row))
                else {
                    return;
                };
                if let Some(failed) = self.likes.failed_write(&subject.identity, row).cloned() {
                    return self.save_like(subject, failed.row, failed.mutation, window, cx);
                }
                let mutation = match &row.state {
                    State::Local { liked } => Mutation {
                        recording: None,
                        liked: !liked,
                        explicit_match: false,
                        resume: None,
                    },
                    State::Ready { recording, liked } => Mutation {
                        recording: Some(recording.clone()),
                        liked: *liked != Some(true),
                        explicit_match: false,
                        resume: None,
                    },
                    State::Unmatched => return self.search_like_tracks(row.clone(), cx),
                    State::Error(_) => return,
                };
                (row.clone(), mutation)
            }
            TrackLikeChoice::Candidate(index) => {
                let Some((row, candidates)) = &dialog.candidates else {
                    return;
                };
                let Some(recording) = candidates
                    .get(index)
                    .filter(|_| self.can_activate_like_destination(dialog, row))
                else {
                    return;
                };
                let value = (
                    row.clone(),
                    Mutation {
                        recording: Some(Arc::new(recording.clone())),
                        liked: true,
                        explicit_match: true,
                        resume: None,
                    },
                );
                self.likes.dialog.as_mut().unwrap().candidates = None;
                value
            }
        };
        self.save_like(subject, row, mutation, window, cx);
    }

    fn like_candidate_row(
        &self,
        index: usize,
        candidate: &Match,
        submenu: Option<(overlay::MenuLayout, bool)>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut info = [
            candidate.track.artist.as_str(),
            candidate.track.album.as_deref().unwrap_or(""),
        ]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        if let Some(duration) = candidate.track.duration {
            if !info.is_empty() {
                info.push_str(" · ");
            }
            info.push_str(&time_label(f64::from(duration)));
        }
        let title = candidate.track.title.clone();
        let material = self.glass_controls(cx);
        let row = button(
            ("like-candidate", index),
            format!("{title} · {info}"),
            790 + index as isize,
        )
        .role(Role::MenuItem)
        .w_full()
        .flex_col()
        .items_start();
        let row = if let Some((layout, pointed)) = submenu {
            overlay::menu_item(
                row.tab_stop(false)
                    .when(pointed, |row| row.aria_active_descendant()),
                layout,
                material,
                pointed,
            )
            .gap_0()
            .justify_center()
        } else {
            ControlVariant::MenuItem.paint(
                row.px(px(7.)).py(px(5.)).gap(px(1.)),
                material,
                ControlState::default(),
            )
        };
        row.child(div().w_full().truncate().text_size(px(13.)).child(title))
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_color(secondary())
                    .text_size(px(11.))
                    .child(info),
            )
            .on_activate(cx.listener(move |view, _, window, cx| {
                view.activate_like_choice(TrackLikeChoice::Candidate(index), window, cx);
            }))
    }

    fn like_destination_row(
        &self,
        index: usize,
        row: &Destination,
        submenu: Option<(overlay::MenuLayout, bool)>,
        cx: &Context<Self>,
    ) -> Div {
        let Some(dialog) = self.likes.dialog.as_ref() else {
            return div();
        };
        let provider = row.provider;
        let failed = self.likes.failed_write(&dialog.subject.identity, row);
        let pending =
            self.likes
                .pending_mark(&dialog.subject.identity, provider, row.profile.as_deref());
        let retry = self
            .likes
            .writes
            .get(&(dialog.subject.identity.clone(), provider))
            .and_then(|write| write.retry_caption());
        let searching = dialog
            .search
            .as_ref()
            .is_some_and(|(active, _)| Some(*active) == provider);
        let (caption, liked) = match (pending, &row.state) {
            (Some(true), _) => (tr!("playlist.saving-short"), Some(true)),
            (Some(false), _) => (tr!("likes.removing"), Some(false)),
            _ if failed.is_some() => (
                tr!("action.retry"),
                match &row.state {
                    State::Ready { liked, .. } => *liked,
                    _ => None,
                },
            ),
            _ if searching => (tr!("likes.searching"), None),
            (
                _,
                State::Local { liked }
                | State::Ready {
                    liked: Some(liked), ..
                },
            ) => (
                if *liked {
                    tr!("likes.saved")
                } else {
                    tr!("likes.save")
                },
                Some(*liked),
            ),
            (_, State::Ready { liked: None, .. }) => (tr!("likes.save"), None),
            (_, State::Unmatched) => (tr!("likes.find-track"), None),
            (_, State::Error(_)) => (tr!("likes.source-unavailable"), None),
        };
        let caption = match (pending, retry.as_deref()) {
            (Some(_), Some(retry)) => SharedString::from(retry),
            _ => SharedString::from(caption),
        };
        let name = row
            .profile_name()
            .filter(|profile| !profile.trim().is_empty())
            .map_or_else(
                || display_name(provider).to_owned(),
                |profile| format!("{} · {profile}", display_name(provider)),
            );
        let id = format!("like-destination-{}", slug(provider));
        let material = self.glass_controls(cx);
        let enabled = self.can_activate_like_destination(dialog, row);
        let row_button = button(id, format!("{name} · {caption}"), 760 + index as isize)
            .role(Role::MenuItem)
            .when_some(liked, |button, liked| {
                button.aria_toggled(Toggled::from(liked))
            })
            .when(provider.is_none(), |button| {
                button.debug_selector(|| "like-destination-mediadeka".into())
            })
            .when(
                pending.is_none()
                    && failed.is_none()
                    && matches!(row.state, State::Ready { liked: None, .. }),
                |button| button.aria_description(tr!("likes.unknown-status")),
            )
            .px(px(9.))
            .gap(px(8.))
            .min_h(px(35.))
            .justify_between()
            .w_full()
            .rounded(px(7.));
        let row_button = if let Some((layout, pointed)) = submenu {
            let row = row_button
                .tab_stop(false)
                .when(pointed, |row| row.aria_active_descendant());
            if enabled {
                overlay::menu_item(row, layout, material, pointed)
            } else {
                overlay::menu_item_disabled(row, layout, material)
            }
        } else {
            ControlVariant::MenuItem.paint(
                row_button,
                material,
                ControlState {
                    disabled: !enabled,
                    ..ControlState::default()
                },
            )
        };
        let row_button = row_button
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(destination_icon(provider))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(if submenu.is_some() { 13. } else { 14. }))
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(if submenu.is_some() { 12. } else { 13. }))
                    .when(liked.is_some(), |side| side.child(like_mark(liked)))
                    .when(
                        liked.is_none() || retry.is_some() || failed.is_some(),
                        |side| side.child(div().text_color(secondary()).child(caption)),
                    ),
            )
            .when(enabled, |element| {
                element.on_activate(cx.listener(move |view, _, window, cx| {
                    view.activate_like_choice(TrackLikeChoice::Destination(index), window, cx);
                }))
            });
        let error = dialog.named_errors.get(&row.provider).or(match &row.state {
            State::Error(error) => Some(error),
            _ => None,
        });
        div()
            .w_full()
            .child(row_button)
            .when_some(error, |entry, error| {
                entry.child(notice(
                    format!("like-error-{}", slug(provider)),
                    error.clone(),
                ))
            })
            .when_some(
                dialog.candidates.as_ref().filter(|(search, candidates)| {
                    search.provider == provider && (submenu.is_none() || candidates.is_empty())
                }),
                |entry, (_, candidates)| {
                    entry.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .pl(px(12.))
                            .when(candidates.is_empty(), |group| {
                                group.child(notice(
                                    "like-empty-candidates",
                                    tr!("likes.no-matches").into(),
                                ))
                            })
                            .when(submenu.is_none(), |group| {
                                group.children(candidates.iter().enumerate().map(
                                    |(index, candidate)| {
                                        self.like_candidate_row(index, candidate, None, cx)
                                    },
                                ))
                            }),
                    )
                },
            )
    }
}

pub(super) fn display_name(provider: Provider) -> &'static str {
    provider.map_or("Mediadeka", ProviderId::display_name)
}

pub(super) fn slug(provider: Provider) -> &'static str {
    provider.map_or("mediadeka", ProviderId::as_str)
}

pub(super) fn like_mark(checked: Option<bool>) -> Div {
    let on = checked == Some(true);
    let edge = if on {
        gpui::Hsla::from(rgb(ELEVATED))
    } else {
        surface_border().alpha(0.7)
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded(px(5.))
        .border_1()
        .border_color(edge)
        .when(on, |mark| {
            mark.bg(gpui::Hsla::from(rgb(ELEVATED))).child(
                Icon::new(IconName::Check)
                    .pixel_size(px(13.))
                    .color(primary()),
            )
        })
}

pub(super) fn destination_icon(provider: Provider) -> gpui::AnyElement {
    match provider {
        Some(provider) => provider_mark(provider, 17.).into_any_element(),
        None => Icon::new(IconName::Library)
            .pixel_size(px(16.))
            .color(gpui::Hsla::from(rgb(ACCENT)))
            .into_any_element(),
    }
}

pub(super) fn notice(id: impl Into<gpui::ElementId>, message: String) -> Stateful<Div> {
    let id = id.into();
    let automation_id = id.to_string();
    div()
        .id(id)
        .accessibility_id(automation_id)
        .role(Role::Status)
        .aria_label(message.clone())
        .px(px(9.))
        .py(px(4.))
        .w_full()
        .text_size(px(12.))
        .text_color(secondary())
        .child(message)
}
