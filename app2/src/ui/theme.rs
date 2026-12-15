use std::borrow::Cow;

use gpui::{App, Global, Hsla, hsla, rgb};

pub(in crate::ui) const WINDOW: u32 = 0x11100f;
pub(in crate::ui) const SURFACE: u32 = 0x1e1b18;
pub(in crate::ui) const ELEVATED: u32 = 0x2a2520;
pub(in crate::ui) const ACCENT: u32 = 0xe4bb98;
pub(in crate::ui) const ACTIVE: u32 = 0x3b322d;
pub(in crate::ui) const PRIMARY: u32 = 0xf4f0eb;
pub(in crate::ui) const SECONDARY: u32 = 0xc3bab1;
pub(in crate::ui) const DIVIDER: u32 = 0x3a342f;
pub(in crate::ui) const FONT_FAMILY: &str = "Golos Text";

pub(in crate::ui) mod playlist {
    pub const PAPER: u32 = super::WINDOW;
    pub const RULE: u32 = super::DIVIDER;
    pub const HOVER: u32 = super::ELEVATED;
    pub const TRACK_LINE: u32 = 0x64574c;
    pub const PLAYING: u32 = 0x2c251f;
    pub const INK_SECONDARY: u32 = super::SECONDARY;
    pub const SIGNAL: u32 = super::ACCENT;
    pub const SLEEVE: u32 = super::ELEVATED;
    pub const SLEEVE_LABEL: u32 = super::PRIMARY;
    pub const DISPLAY_FACE: &str = super::FONT_FAMILY;
    pub const RADIUS: f32 = 6.;

    pub(in crate::ui) mod metrics {
        const REM: f32 = 14.;
        pub const PAD: f32 = 8.;
        pub const GAP_SMALL: f32 = REM / 4.;
        pub const GAP: f32 = REM / 2.;
        pub const CONTROL: f32 = 32.;
        pub const CONTROL_SMALL: f32 = 26.;
        pub const GLYPH: f32 = 16.;
        pub const THUMB: f32 = 34.;
        pub const LIST_ROW: f32 = 52.;
        #[cfg(feature = "capture")]
        pub const NAV_WIDTH: f32 = 195.;
        #[cfg(feature = "capture")]
        pub const NAV_COMPACT: f32 = LIST_ROW + REM + 1.;
        pub const NAV_INSET: f32 = 12.;
        pub const NAV_LABEL_GAP: f32 = REM * 0.625;
    }
}

pub(in crate::ui) fn primary() -> Hsla {
    rgb(PRIMARY).into()
}

pub(in crate::ui) fn secondary() -> Hsla {
    rgb(SECONDARY).into()
}

pub(in crate::ui) fn focus_ring() -> Hsla {
    rgb(ACCENT).into()
}

pub(in crate::ui) fn surface_border() -> Hsla {
    rgb(DIVIDER).into()
}

pub(in crate::ui) fn navigation_accent() -> Hsla {
    rgb(ACCENT).into()
}

// Artwork
pub(in crate::ui) const ARTWORK_TINT: u32 = 0xa78364;
pub(in crate::ui) const COVER_LARGE_TINT: u32 = 0x4b3a2f;

// Diagnostics
pub(in crate::ui) const DIAGNOSTICS_BACKGROUND: u32 = 0x15131e;
pub(in crate::ui) const DIAGNOSTICS_CARD: u32 = 0x1e1b2a;
pub(in crate::ui) const DIAGNOSTICS_CARD_BORDER: u32 = 0x332c42;
pub(in crate::ui) const DIAGNOSTICS_GRID: u32 = 0x3c344d;
pub(in crate::ui) const DIAGNOSTICS_FRAME: u32 = 0xbb9bff;
pub(in crate::ui) const DIAGNOSTICS_INTERVAL: u32 = 0x6bd0cb;
pub(in crate::ui) const DIAGNOSTICS_API: u32 = 0x6bd0cb;
pub(in crate::ui) const DIAGNOSTICS_ARTWORK: u32 = 0xe9a975;
pub(in crate::ui) const DIAGNOSTICS_TARGET: u32 = 0xb8aacd;

// Home
pub(in crate::ui) const SHELF_TAB_ARTWORK: u32 = 0x4b3a2f;

// Login and settings
pub(in crate::ui) const SETTINGS_ERROR_BACKGROUND: u32 = 0x402638;

pub(in crate::ui) fn notice_surface(warning: bool) -> Hsla {
    if warning {
        hsla(0.075, 0.43, 0.64, 0.13)
    } else {
        rgb(SURFACE).into()
    }
}

pub(in crate::ui) fn transparent() -> Hsla {
    hsla(0., 0., 0., 0.)
}

// Welcome
pub(in crate::ui) const SOUNDCLOUD_TILE: u32 = 0xee611b;

// Workspace
pub(in crate::ui) const NAV_LINK_HOVER: u32 = ELEVATED;
pub(in crate::ui) const SCROLL_MARKER_BACKGROUND: u32 = SURFACE;
pub(in crate::ui) const SCROLL_MARKER_BORDER: u32 = 0x8d7664;
pub(in crate::ui) const SCROLL_MARKER_DOT: u32 = PRIMARY;
pub(in crate::ui) const SCROLL_MARKER_ARROW: u32 = ACCENT;

// Player
pub(in crate::ui) const PLAYER_PANEL_CURRENT: u32 = ACTIVE;
pub(in crate::ui) const PLAYER_PANEL_HOVER: u32 = ELEVATED;

pub(in crate::ui) fn install(cx: &mut App) {
    if let Err(error) = cx
        .text_system()
        .add_fonts(vec![Cow::Borrowed(include_bytes!(
            "../../assets/fonts/GolosText.ttf"
        ))])
    {
        eprintln!("Не удалось зарегистрировать {FONT_FAMILY}: {error}");
    }
    set_fluid_contrast(cx, false);
}

struct FluidContrast(bool);

impl Global for FluidContrast {}

struct InterfaceScale(u8);

impl Global for InterfaceScale {}

pub(super) fn install_startup_size(percentage: Option<u8>, cx: &mut App) {
    if cx.try_global::<InterfaceScale>().is_none() {
        cx.set_global(InterfaceScale(percentage.unwrap_or(100)));
    }
}

fn interface_scale(cx: &App) -> f32 {
    cx.try_global::<InterfaceScale>()
        .map_or(1.0, |scale| f32::from(scale.0) / 100.0)
}

pub(in crate::ui) fn interface_px(value: f32, cx: &App) -> gpui::Pixels {
    gpui::px(value * interface_scale(cx))
}

pub(in crate::ui) fn interface_text_override(cx: &App) -> Option<gpui::Pixels> {
    let scale = interface_scale(cx);
    (scale != 1.0).then(|| gpui::px(16.0 * scale))
}

pub(in crate::ui) fn set_interface_size(percentage: u8, cx: &mut App) {
    if cx
        .try_global::<InterfaceScale>()
        .map_or(100, |scale| scale.0)
        == percentage
    {
        return;
    }
    cx.set_global(InterfaceScale(percentage));
    let scale = interface_scale(cx);
    cx.global_mut::<guise::Theme>().font_size = scaled_fonts(scale);
    cx.refresh_windows();
}

fn scaled_fonts(scale: f32) -> guise::theme::Scale {
    let sizes = guise::theme::Scale::font_size();
    guise::theme::Scale::new(
        sizes.xs * scale,
        sizes.sm * scale,
        sizes.md * scale,
        sizes.lg * scale,
        sizes.xl * scale,
    )
}

pub(in crate::ui) fn fluid_high_contrast(cx: &App) -> bool {
    cx.try_global::<FluidContrast>().is_some_and(|mode| mode.0)
}

pub(super) fn set_fluid_contrast(cx: &mut App, high_contrast: bool) {
    use super::{
        design_system::{
            controls::{ControlState, ControlVariant},
            materials::{Kind, Material},
        },
        fluid_glass::tokens::{self, contrast},
    };
    super::fluid_glass::artwork::configure(cx, high_contrast);
    cx.set_global(FluidContrast(high_contrast));
    let [body, surface, hover, accent, text, dimmed, border] = if high_contrast {
        [
            contrast::CANVAS,
            contrast::SURFACE,
            contrast::ELEVATED,
            contrast::ACCENT,
            contrast::PRIMARY,
            contrast::SECONDARY,
            contrast::RULE,
        ]
    } else {
        [
            tokens::CANVAS,
            tokens::SURFACE,
            tokens::HOVER,
            tokens::ACCENT,
            tokens::PRIMARY,
            tokens::SECONDARY,
            tokens::RULE,
        ]
    };
    let input = ControlVariant::SearchInput;
    let material = Material::new(Kind::Recessed, rgb(accent).into()).high_contrast(high_contrast);
    let (background, tooltip_border, foreground) =
        super::components::overlay::menu_colors(material);
    cx.set_global(guise::overlay::TooltipSurface {
        background: background.alpha(if high_contrast { 1. } else { 0.96 }),
        border: tooltip_border,
        foreground,
    });
    let idle = input.resolve(material, ControlState::default());
    let focused = input.resolve(
        material,
        ControlState {
            focused: true,
            ..Default::default()
        },
    );
    cx.set_global(guise::input::TextInputSurface {
        background: idle.bg,
        focused_background: focused.bg,
        border: idle.border,
        focused_border: focused.border,
        radius: idle.radius,
    });
    let mut theme = guise::Theme::dark()
        .with_body(rgb(body))
        .with_surface(rgb(surface))
        .with_surface_hover(rgb(hover))
        .with_primary(rgb(accent))
        .with_text(rgb(text))
        .with_dimmed(rgb(dimmed))
        .with_border(rgb(border));
    theme.font_family = tokens::FONT.into();
    theme.font_size = scaled_fonts(interface_scale(cx));
    theme.radius.xl = 24.;
    theme.init(cx);
}
