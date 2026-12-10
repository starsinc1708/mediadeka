//! Shared presentation of absent data, initial loads, and refreshes.

use gpui::{App, Div, FontWeight, Role, SharedString, Stateful, div, prelude::*, px, rgb};
use guise::{Icon, IconName, theme};

use crate::ui::{
    fluid_glass::tokens::{self, space, text},
    theme::fluid_high_contrast,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum NoticeTone {
    Neutral,
    Warning,
    Error,
}

impl NoticeTone {
    fn glyph(self) -> IconName {
        match self {
            Self::Neutral => IconName::Info,
            Self::Warning => IconName::TriangleAlert,
            Self::Error => IconName::CircleAlert,
        }
    }

    fn ink(self, cx: &App) -> gpui::Hsla {
        if fluid_high_contrast(cx) {
            return rgb(tokens::contrast::PRIMARY).into();
        }
        match self {
            Self::Neutral => theme(cx).dimmed().hsla(),
            Self::Warning => rgb(tokens::WARNING).into(),
            Self::Error => rgb(tokens::ERROR).into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ContentAvailability {
    Missing,
    Visible,
}

impl From<bool> for ContentAvailability {
    fn from(visible: bool) -> Self {
        if visible {
            Self::Visible
        } else {
            Self::Missing
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct ContentActivity {
    loading: bool,
    notice: Option<NoticeTone>,
}

impl ContentActivity {
    pub(in crate::ui) const fn new(loading: bool, notice: Option<NoticeTone>) -> Self {
        Self { loading, notice }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ContentPresentation {
    Visible,
    Empty,
    ColdLoading,
    Refreshing,
    Blocking(NoticeTone),
    Retained(NoticeTone),
}

impl ContentPresentation {
    pub(in crate::ui) const fn resolve(
        availability: ContentAvailability,
        activity: ContentActivity,
    ) -> Self {
        match (availability, activity.loading, activity.notice) {
            (ContentAvailability::Visible, _, Some(tone)) => Self::Retained(tone),
            (ContentAvailability::Visible, true, None) => Self::Refreshing,
            (ContentAvailability::Visible, false, None) => Self::Visible,
            (ContentAvailability::Missing, true, _) => Self::ColdLoading,
            (ContentAvailability::Missing, false, Some(tone)) => Self::Blocking(tone),
            (ContentAvailability::Missing, false, None) => Self::Empty,
        }
    }

    pub(in crate::ui) fn render_status(
        self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        detail: Option<&'static str>,
        cx: &App,
    ) -> Option<Stateful<Div>> {
        Some(match self {
            Self::Visible | Self::Empty => return None,
            Self::ColdLoading => loading_state(id, title, cx),
            Self::Refreshing => refresh_indicator(id, title, cx),
            Self::Blocking(NoticeTone::Error) => error_state(id, title, detail, cx),
            Self::Blocking(tone) => empty_state(id, title, detail, tone.glyph(), cx),
            Self::Retained(tone) => inline_notice(id, title, tone, cx),
        })
    }
}

pub(in crate::ui) fn inline_notice(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    tone: NoticeTone,
    cx: &App,
) -> Stateful<Div> {
    let id = id.into();
    let title = title.into();
    let ink = tone.ink(cx);
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(title.clone())
        .min_h(px(space::XL))
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::SM))
        .text_size(px(text::METADATA))
        .text_color(ink)
        .child(
            div()
                .flex_none()
                .child(Icon::new(tone.glyph()).pixel_size(px(space::LG)).color(ink)),
        )
        .child(div().min_w_0().child(title))
}

pub(in crate::ui) fn empty_state(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    detail: Option<&'static str>,
    icon: IconName,
    cx: &App,
) -> Stateful<Div> {
    let id = id.into();
    let title = title.into();
    let ink = theme(cx);
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(title.clone())
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::SM))
        .py(px(space::MD))
        .px(px(space::MD))
        .text_center()
        .child(
            Icon::new(icon)
                .pixel_size(px(space::XL))
                .color(ink.dimmed().hsla()),
        )
        .child(
            div()
                .text_size(px(text::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.text())
                .child(title),
        )
        .children(detail.map(|detail| {
            div()
                .max_w(px(300.))
                .text_size(px(text::CAPTION))
                .line_height(px(text::CAPTION + space::XS))
                .text_color(ink.dimmed())
                .child(detail)
        }))
}

pub(in crate::ui) fn loading_state(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    empty_state(id, title, None, IconName::LoaderCircle, cx)
}

pub(in crate::ui) fn error_state(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    detail: Option<&'static str>,
    cx: &App,
) -> Stateful<Div> {
    empty_state(id, title, detail, IconName::CircleAlert, cx).role(Role::Alert)
}

pub(in crate::ui) fn refresh_indicator(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let id = id.into();
    let title = title.into();
    div()
        .id(id.clone())
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(title.clone())
        .size(px(space::XL))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .tooltip(guise::tooltip(title))
        .child(
            Icon::new(IconName::RefreshCw)
                .pixel_size(px(space::LG))
                .color(NoticeTone::Neutral.ink(cx)),
        )
}
