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
    Error,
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
        Tone::Error => rgb(tokens::ERROR).into(),
    };
    div()
        .id(gpui::ElementId::Name(id.clone()))
        .accessibility_id(id)
        .role(if matches!(tone, Tone::Error) { Role::Alert } else { Role::Status })
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap(px(space::XS))
        .text_size(px(text::CAPTION))
        .text_color(palette.dimmed())
        .child(div().size(px(5.)).flex_none().rounded_full().bg(dot))
        .child(label)
}

pub(super) fn intro(
    title: &'static str,
    description: &'static str,
    cx: &Context<MainView>,
) -> Div {
    div().flex().flex_col().gap(px(space::XS))
        .child(div().text_size(px(text::CARD_TITLE)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_size(px(text::CAPTION)).text_color(theme(cx).dimmed()).child(description))
}
