//! Layout and actions shared by Fluid Glass musical detail pages.

use gpui::{
    Div, FontWeight, Hsla, Role, SharedString, Stateful, div, linear_color_stop, linear_gradient,
    prelude::*, px, rgb,
};
use guise::IconName;

use crate::{
    music::{ArtistDetails, ReleaseKind},
    providers::ProviderId,
    ui::{
        assets::provider_mark,
        components::{
            button,
            glass_control::{Material, Tone},
            music::fluid_cover_slot,
        },
        design_system::controls::{ControlState, ControlVariant},
        fluid_glass::{
            artwork::{self, Seed},
            tokens::{self, contrast, size, space, text},
        },
        theme,
    },
};

#[derive(Clone, Copy)]
pub(in crate::ui) struct Ink {
    pub primary: Hsla,
    pub secondary: Hsla,
    pub rule: Hsla,
}

impl Ink {
    pub(in crate::ui) fn new(fluid: bool, high_contrast: bool) -> Self {
        let (primary, secondary, rule) = match (fluid, high_contrast) {
            (true, true) => (contrast::PRIMARY, contrast::SECONDARY, contrast::RULE),
            (true, false) => (tokens::PRIMARY, tokens::SECONDARY, tokens::RULE),
            (false, _) => (theme::PRIMARY, theme::SECONDARY, theme::DIVIDER),
        };
        Self {
            primary: rgb(primary).into(),
            secondary: rgb(secondary).into(),
            rule: rgb(rule).into(),
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct HeroSize {
    pub cover: f32,
    pub title: f32,
    pub gap: f32,
    pub vertical_inset: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReleasePresentation {
    Single,
    Ep,
    Album,
}

impl ReleasePresentation {
    pub(super) fn from_kind(kind: ReleaseKind) -> Self {
        match kind {
            ReleaseKind::Album => Self::Album,
            ReleaseKind::Single => Self::Single,
            ReleaseKind::Ep => Self::Ep,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Album => crate::tr!("track.album"),
            Self::Single => crate::tr!("catalog.single"),
            Self::Ep => "EP",
        }
    }

    #[cfg(feature = "capture")]
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Single => "single",
            Self::Ep => "ep",
        }
    }
}

impl HeroSize {
    pub(in crate::ui) fn album(width: f32, compact: bool) -> Self {
        let room = hero_room(width);
        Self {
            cover: if compact { 92. } else { 190. + 36. * room },
            title: if compact {
                text::PAGE_TITLE_COMPACT
            } else {
                45. + 9. * room
            },
            gap: if compact {
                space::LG
            } else {
                space::XL + room * space::SM
            },
            vertical_inset: if compact { space::SM } else { space::LG },
        }
    }

    pub(in crate::ui) fn catalog(width: f32, compact: bool) -> Self {
        let room = hero_room(width);
        let edge: f32 = if compact { 92. } else { 178. + 32. * room };
        Self {
            cover: edge.min((width * 0.34).max(44.)),
            title: if compact {
                text::PAGE_TITLE_COMPACT
            } else {
                40. + 8. * room
            },
            gap: if compact { space::MD } else { space::XL },
            vertical_inset: if compact { space::MD } else { space::XL },
        }
    }

    pub(super) fn artist(width: f32, compact: bool) -> Self {
        let room = hero_room(width);
        let edge: f32 = if compact { 94. } else { 176. + 40. * room };
        Self {
            cover: edge.min((width * 0.34).max(44.)),
            title: if compact { 36. } else { 40. + 4. * room },
            gap: if compact { space::MD } else { space::XL },
            vertical_inset: if compact { space::SM } else { space::LG },
        }
    }

    pub(in crate::ui) fn expanded_height(self) -> f32 {
        self.cover + self.vertical_inset * 2.
    }

    pub(in crate::ui) fn fluid(width: f32, compact: bool, portrait: bool) -> Self {
        if compact {
            return Self {
                cover: if portrait { 88. } else { 100. },
                title: text::PAGE_TITLE_COMPACT,
                gap: space::LG,
                vertical_inset: if portrait { space::XS } else { space::SM },
            };
        }

        let room = ((width - 700.) / 700.).clamp(0., 1.);
        let (cover, title) = if portrait {
            (192. + room * 56., text::HERO_TITLE + room * 8.)
        } else {
            (224. + room * 72., text::HERO_TITLE + room * 12.)
        };
        Self {
            cover,
            title,
            gap: space::XL + room * space::SM,
            vertical_inset: space::LG + room * space::SM,
        }
    }

    /// The quieter hero used by track and station pages, where the page is
    /// about one recording rather than a catalogue object.
    pub(in crate::ui) fn detail(width: f32, compact: bool) -> Self {
        if compact {
            return Self {
                cover: 82.,
                title: 28.,
                gap: 16.,
                vertical_inset: 8.,
            };
        }
        let room = ((width - 680.) / 640.).clamp(0., 1.);
        Self {
            cover: 144. + room * 104.,
            title: text::PAGE_TITLE + room * 18.,
            gap: 24. + room * 14.,
            vertical_inset: 20. + room * 13.,
        }
    }
}

fn hero_room(width: f32) -> f32 {
    ((width - 750.) / 650.).clamp(0., 1.)
}

pub(in crate::ui) fn title_size(nominal: f32, full_title: &str) -> f32 {
    let length = full_title.chars().count() as f32;
    if length <= 34. {
        nominal
    } else {
        nominal * (34. / length).powf(0.24).max(0.72)
    }
}

pub(in crate::ui) fn title(element: Stateful<Div>, size: f32, lines: usize) -> Stateful<Div> {
    element
        .font_family(tokens::FONT)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(size))
        .line_height(px(size * 1.04))
        .letter_spacing(if size >= 48. { -0.018 } else { -0.008 })
        .line_clamp(lines)
        .text_ellipsis()
}

pub(in crate::ui) fn cover(url: Option<&str>, fallback: Option<Seed>, size: HeroSize) -> Div {
    let radius = (size.cover * 0.035).clamp(8., 16.);
    fluid_cover_slot(size.cover, radius)
        .child(artwork::thumbnail(url, fallback, px(radius), true))
        .child(
            // A hairline keeps the large cover from dissolving into the field
            // without reading as an outline.
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(Hsla::from(rgb(tokens::ACCENT)).alpha(0.10)),
        )
}

/// The uppercase section marker above a display title.
pub(in crate::ui) fn eyebrow(label: impl Into<SharedString>, ink: Ink, compact: bool) -> Div {
    let label = label.into();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(if compact { 10. } else { 11. }))
        .line_height(px(if compact { 12. } else { 14. }))
        .font_weight(FontWeight::MEDIUM)
        .letter_spacing(if compact { 0.12 } else { 0.18 })
        .text_color(ink.secondary)
        .when(!compact, |row| {
            row.child(
                div()
                    .w(px(20.))
                    .h(px(1.))
                    .flex_none()
                    .bg(ink.secondary.opacity(0.55)),
            )
        })
        .child(label.as_ref().to_uppercase())
}

/// A quiet catalogue column that turns bare metadata into spatial composition.
pub(in crate::ui) fn catalogue(rows: Vec<(&'static str, String)>, ink: Ink) -> Div {
    div()
        .flex_none()
        .w(px(196.))
        .pl(px(24.))
        .border_l_1()
        .border_color(ink.rule.opacity(0.55))
        .flex()
        .flex_col()
        .gap(px(16.))
        .children(rows.into_iter().map(|(label, value)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .letter_spacing(0.16)
                        .text_color(ink.secondary)
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(20.))
                        .line_height(px(24.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink.primary)
                        .child(value),
                )
        }))
}

pub(in crate::ui) fn catalog_artwork_frame(
    content: Div,
    edge: f32,
    radius: f32,
    strength: f32,
    high_contrast: bool,
) -> Div {
    let light = strength.clamp(0., 1.);
    let accent = Hsla::from(rgb(tokens::ACCENT));
    let spread = (edge * 0.035).clamp(2., space::SM);
    let rim = if high_contrast {
        rgb(contrast::RULE).into()
    } else {
        Hsla::from(rgb(tokens::PRIMARY)).alpha(0.06 + 0.07 * light)
    };
    div()
        .relative()
        .size(px(edge))
        .flex_none()
        .when(!high_contrast, |frame| {
            frame.child(
                div()
                    .absolute()
                    .top(px(-spread))
                    .left(px(-spread))
                    .right(px(-spread))
                    .bottom(px(-spread))
                    .rounded(px(radius + spread))
                    .bg(linear_gradient(
                        160.,
                        linear_color_stop(accent.alpha(0.11 * light), 0.),
                        linear_color_stop(accent.alpha(0.), 0.83),
                    )),
            )
        })
        .child(content)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(rim),
        )
}

pub(in crate::ui) fn catalog_metadata_row() -> Div {
    div().flex().items_center().min_w_0().gap(px(space::SM))
}

pub(in crate::ui) fn catalog_fact(
    id: &'static str,
    caption: String,
    ink: Ink,
    compact: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(caption.clone())
        .min_w_0()
        .text_size(px(if compact {
            text::CAPTION
        } else {
            text::METADATA
        }))
        .line_height(px(if compact { 16. } else { 18. }))
        .text_color(ink.secondary)
        .truncate()
        .tooltip(guise::tooltip(caption.clone()))
        .child(caption)
}

pub(in crate::ui) fn catalog_duration_label(seconds: u64) -> String {
    if seconds >= 3600 {
        duration_label(seconds)
    } else {
        crate::trf!(
            "units.minutes-seconds",
            minutes = seconds / 60,
            seconds = seconds % 60
        )
    }
}

pub(in crate::ui) fn source_mark(id: &'static str, provider: ProviderId) -> Stateful<Div> {
    let name = crate::trf!("catalog.current-source", name = provider.display_name());
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Label)
        .aria_label(name.clone())
        .flex_none()
        .tooltip(guise::tooltip(name))
        .child(provider_mark(provider, 15.))
}

pub(in crate::ui) fn duration_label(seconds: u64) -> String {
    if seconds >= 3600 {
        crate::trf!(
            "units.hours-minutes",
            hours = seconds / 3600,
            minutes = seconds / 60 % 60
        )
    } else {
        crate::trf!("units.minutes", minutes = (seconds / 60).max(1))
    }
}

pub(in crate::ui) fn group_number(value: u64) -> String {
    crate::localization::active().integer(value)
}

pub(in crate::ui) fn monthly_audience(details: &ArtistDetails) -> Option<String> {
    details.monthly_listeners.map_or_else(
        || details.monthly_listeners_caption.clone(),
        |count| {
            Some(crate::localization::format_count(
                crate::localization::active(),
                count,
                "count.monthly-listener",
            ))
        },
    )
}

pub(super) fn artist_audience(details: &ArtistDetails) -> Option<(String, String)> {
    if let Some(count) = details.monthly_listeners {
        let stem = "count.monthly-listener";
        return Some((
            crate::localization::format_count(crate::localization::active(), count, stem),
            editorial_count(count, stem),
        ));
    }
    if let Some(caption) = &details.monthly_listeners_caption {
        return Some((caption.clone(), caption.clone()));
    }
    let count = details.followers?;
    let stem = "count.follower";
    Some((
        crate::localization::format_count(crate::localization::active(), count, stem),
        editorial_count(count, stem),
    ))
}

pub(super) fn editorial_count(count: u64, stem: &str) -> String {
    editorial_count_for(crate::localization::active(), count, stem)
}

fn editorial_count_for(locale: crate::localization::Locale, count: u64, stem: &str) -> String {
    use crate::localization::{format_count, format_for, text_for};

    let units = [
        (1_000_000_000_000, "catalog.number-trillions"),
        (1_000_000_000, "catalog.number-billions"),
        (1_000_000, "catalog.number-millions"),
        (1_000, "catalog.number-thousands"),
    ];
    let Some((base, unit)) = units
        .into_iter()
        .find(|&(base, _)| count >= 100_000 && count >= base - base / 2_000)
    else {
        return format_count(locale, count, stem);
    };
    let value = count as f64 / base as f64;
    let precision = usize::from(value < 100. && (value * 10.).round() % 10. != 0.);
    let number = format!(
        "{}{}",
        locale.decimal(value, precision),
        text_for(locale, unit)
    );
    let plural = if locale == crate::localization::Locale::Russian {
        "many"
    } else {
        "other"
    };
    format_for(locale, &format!("{stem}.{plural}"), &[("number", &number)])
}

pub(in crate::ui) fn primary_icon(icon: IconName) -> guise::Icon {
    guise::Icon::new(icon)
        .pixel_size(px(16.))
        .color(Hsla::from(rgb(tokens::CANVAS)))
}

pub(in crate::ui) fn secondary_icon(
    button: guise::ActionIcon,
    material: Material,
) -> guise::ActionIcon {
    // Editorial secondary action: the icon sits on the page, the wash appears
    // only under the pointer.
    button.surface_style(material.icon_surface(Tone::Quiet))
}

pub(super) fn radio_action(
    id: &'static str,
    label: &'static str,
    order: isize,
    compact: bool,
    material: Material,
    provider: Option<ProviderId>,
) -> Stateful<Div> {
    let control = button(id, label, order)
        .h(px(size::MD))
        .flex_none()
        .justify_center()
        .gap(px(space::SM))
        .when(compact, |control| control.w(px(size::MD)))
        .when(!compact, |control| control.px(px(space::MD)))
        .text_size(px(text::BODY))
        .font_weight(FontWeight::MEDIUM)
        .tooltip(guise::tooltip(label))
        .child(guise::Icon::new(IconName::Radio).pixel_size(px(16.)))
        .when(!compact, |control| {
            control
                .child(label)
                .children(provider.map(|source| provider_mark(source, 14.)))
        });
    ControlVariant::SecondaryButton.paint(control, material, ControlState::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::Locale;

    #[test]
    fn large_visible_counts_use_locale_with_existing_full_count_labels() {
        assert_eq!(
            editorial_count_for(Locale::Russian, 1_234_567, "count.monthly-listener"),
            "1,2 млн слушателей за месяц"
        );
        assert_eq!(
            editorial_count_for(Locale::English, 1_234_567, "count.play"),
            "1.2M plays"
        );
        assert_eq!(
            editorial_count_for(Locale::English, 999_980, "count.play"),
            "1M plays"
        );
        assert_eq!(
            editorial_count_for(Locale::English, 42, "count.follower"),
            "42 followers"
        );
    }
}
