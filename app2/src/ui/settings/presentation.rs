use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, px, rgb};
use guise::theme;

use crate::ui::{
    MainView,
    fluid_glass::tokens::{self, space, text},
};

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Neutral,
    Good,
    Caution,
    ValidationError,
    Error,
}

pub(super) fn stack() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::SM))
}

pub(super) fn subgroup(cx: &Context<MainView>) -> Div {
    stack()
        .gap(px(space::MD))
        .when(crate::ui::theme::fluid_high_contrast(cx), |group| {
            group.border_t_1().border_color(theme(cx).border())
        })
        .pt(px(space::SM))
}

pub(super) fn actions() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::SM))
}

pub(in crate::ui) fn control_row() -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::SM))
}

pub(in crate::ui) fn row_actions() -> Div {
    div()
        .ml_auto()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(space::XS))
}

pub(super) fn note(label: impl Into<gpui::SharedString>, cx: &Context<MainView>) -> Div {
    let label: gpui::SharedString = label.into();
    div()
        .min_w_0()
        .max_w(px(640.))
        .text_size(px(text::METADATA))
        .line_height(px(text::METADATA * 1.45))
        .text_color(theme(cx).dimmed())
        .child(label)
}

pub(super) fn state(
    id: impl Into<gpui::SharedString>,
    label: impl Into<gpui::SharedString>,
    tone: Tone,
    cx: &Context<MainView>,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let palette = theme(cx);
    let dot: gpui::Hsla = match tone {
        Tone::Neutral => palette.dimmed().hsla(),
        Tone::Good => rgb(tokens::SUCCESS).into(),
        Tone::Caution => rgb(tokens::WARNING).into(),
        Tone::Error | Tone::ValidationError => rgb(tokens::ERROR).into(),
    };
    let alert = matches!(tone, Tone::Error | Tone::ValidationError);
    div()
        .id(gpui::ElementId::Name(id.clone()))
        .accessibility_id(id)
        .role(if alert { Role::Alert } else { Role::Status })
        .aria_label(label.clone())
        .flex()
        .min_w_0()
        .items_start()
        .gap(px(space::SM))
        .text_size(px(text::CAPTION))
        .line_height(px(text::CAPTION * 1.4))
        .text_color(if alert {
            palette.text()
        } else {
            palette.dimmed()
        })
        .child(
            div()
                .size(px(6.))
                .mt(px(5.))
                .flex_none()
                .rounded_full()
                .bg(dot),
        )
        .child(div().min_w_0().child(label))
}

pub(in crate::ui) fn intro(
    title: &'static str,
    description: &'static str,
    cx: &Context<MainView>,
) -> Div {
    stack()
        .gap(px(space::XS))
        .child(
            div()
                .text_size(px(text::CARD_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(note(description, cx))
}
