//! Editorial styles for small interactive surfaces.

use gpui::{
    AnyElement, App, BoxShadow, Div, Hsla, Stateful, div, prelude::*, px, rgb, transparent_black,
};

use super::materials::{Interaction, Kind, Material, action};
use crate::ui::fluid_glass::tokens::{self, contrast, control as metrics, radius, size, space};

pub(in crate::ui) fn material(cx: &App) -> Material {
    Material::new(Kind::Ghost, super::materials::accent(cx))
        .high_contrast(crate::ui::theme::fluid_high_contrast(cx))
}

pub(in crate::ui) fn switch_color(material: Material) -> guise::ColorValue {
    Material::new(Kind::Emissive, rgb(action::SURFACE).into())
        .high_contrast(material.contrast())
        .style(Interaction::Rest)
        .flat
        .into()
}

pub(in crate::ui) fn control_availability(
    control: Stateful<Div>,
    state: ControlState,
) -> Stateful<Div> {
    control.when(state.disabled || state.loading, |control| {
        control
            .tab_stop(false)
            .cursor_default()
            .aria_description(if state.loading {
                crate::tr!("status.loading")
            } else {
                crate::tr!("status.unavailable")
            })
            .a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
    })
}

fn selection_fill(high_contrast: bool) -> Hsla {
    if high_contrast {
        rgb(contrast::SELECTED).into()
    } else {
        Hsla::from(rgb(action::HOVER)).alpha(metrics::SELECT_WASH)
    }
}

pub(in crate::ui) fn selection_surface<T: Styled>(control: T, high_contrast: bool) -> T {
    let control = control.bg(selection_fill(high_contrast));
    if high_contrast {
        control.border_1().border_color(rgb(contrast::SECONDARY))
    } else {
        control
    }
}

pub(in crate::ui) fn action_cluster(
    id: &'static str,
    material: Material,
    compact: bool,
    actions: Vec<AnyElement>,
) -> Stateful<Div> {
    if actions.len() <= 1 {
        return div()
            .id(id)
            .accessibility_id(id)
            .role(gpui::Role::Group)
            .aria_label(crate::tr!("action.more"))
            .flex()
            .flex_none()
            .items_center()
            .children(actions);
    }
    let hc = material.contrast();
    let fill = if hc {
        Hsla::from(rgb(contrast::SURFACE))
    } else {
        Hsla::from(rgb(tokens::SURFACE)).alpha(0.55)
    };
    div()
        .id(id)
        .accessibility_id(id)
        .role(gpui::Role::Group)
        .aria_label(crate::tr!("action.more"))
        .flex()
        .items_center()
        .flex_none()
        .rounded(px(if compact {
            radius::CONTROL
        } else {
            radius::INPUT
        }))
        .bg(fill)
        .border_1()
        .border_color(if hc {
            rgb(contrast::RULE).into()
        } else {
            transparent_black()
        })
        .p(px(metrics::CLUSTER_INSET))
        .gap(px(metrics::DIVIDER_WIDTH))
        .children(actions)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum ControlVariant {
    PrimaryCircle,
    PrimaryButton,
    SecondaryButton,
    DestructiveButton,
    TransportIcon,
    GhostIcon,
    TextAction,
    SearchInput,
    SelectTrigger,
    MenuItem,
    Tab,
    DialogAction,
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum ControlDensity {
    Compact,
    Standard,
    Comfortable,
}

impl ControlDensity {
    pub(in crate::ui) const fn height(self) -> f32 {
        match self {
            Self::Compact => size::XS,
            Self::Standard => size::SM,
            Self::Comfortable => size::MD,
        }
    }

    const fn horizontal_padding(self) -> f32 {
        match self {
            Self::Compact => space::SM,
            Self::Standard => space::MD,
            Self::Comfortable => space::LG,
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub(in crate::ui) struct ControlState {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub active: bool,
    pub disabled: bool,
    pub loading: bool,
    pub expanded: bool,
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct ControlStyle {
    pub bg: Hsla,
    pub fg: Hsla,
    pub border: Hsla,
    pub radius: f32,
}

impl ControlVariant {
    pub fn with_density(self, control: Stateful<Div>, density: ControlDensity) -> Stateful<Div> {
        let target = density.height();
        let control = control.min_h(px(target));
        if matches!(
            self,
            Self::PrimaryCircle | Self::TransportIcon | Self::GhostIcon
        ) {
            control.min_w(px(target))
        } else {
            control.px(px(density.horizontal_padding()))
        }
    }

    pub fn dialog_button(self, button: guise::Button, material: Material) -> guise::Button {
        self.guise_button(button, material, true)
    }

    pub fn text_button(self, button: guise::Button, material: Material) -> guise::Button {
        self.guise_button(button, material, false)
    }

    fn guise_button(
        self,
        button: guise::Button,
        material: Material,
        filled: bool,
    ) -> guise::Button {
        let rest = self.resolve(material, ControlState::default());
        let hover = self.resolve(
            material,
            ControlState {
                hovered: true,
                ..ControlState::default()
            },
        );
        let press = self.resolve(
            material,
            ControlState {
                pressed: true,
                ..ControlState::default()
            },
        );
        let focus = self.resolve(
            material,
            ControlState {
                focused: true,
                ..ControlState::default()
            },
        );
        button
            .variant(if filled {
                guise::Variant::Filled
            } else {
                guise::Variant::Transparent
            })
            .color(if filled { rest.bg } else { rest.fg })
            .backgrounds(rest.bg.into(), hover.bg.into(), press.bg.into())
            .focus_outline(focus.border)
            .radius(guise::Size::Md)
    }

    pub fn radius(self, global_search: bool) -> f32 {
        match self {
            Self::PrimaryCircle | Self::TransportIcon => radius::PILL,
            Self::SearchInput if global_search => radius::GLOBAL_SEARCH,
            Self::SearchInput => radius::INPUT,
            Self::Tab | Self::DestructiveButton => radius::CONTROL,
            Self::MenuItem => radius::MENU_ITEM,
            Self::PrimaryButton
            | Self::SecondaryButton
            | Self::GhostIcon
            | Self::TextAction
            | Self::SelectTrigger
            | Self::DialogAction => radius::CONTROL,
        }
    }

    pub fn resolve(self, material: Material, state: ControlState) -> ControlStyle {
        let hc = material.contrast();
        let interactive = !state.disabled && !state.loading;
        let pressed = interactive && state.pressed;
        let hovered = interactive && state.hovered;
        let focus = rgb(if hc {
            contrast::PRIMARY
        } else {
            metrics::FOCUS
        })
        .into();
        let muted = rgb(if hc { contrast::PRIMARY } else { action::ICON }).into();
        let accent = material.kind(Kind::Emissive).style(Interaction::Rest).flat;
        let neutral = Hsla::from(rgb(action::HOVER));
        let menu_cursor = self == Self::MenuItem && state.active;
        let wash = |alpha| {
            if hc {
                rgb(if self == Self::MenuItem {
                    contrast::SELECTED
                } else {
                    contrast::ELEVATED
                })
                .into()
            } else {
                neutral.alpha(alpha)
            }
        };
        let (bg, fg, edge) = if self.is_primary() {
            let interaction = if pressed {
                Interaction::Pressed
            } else if hovered {
                Interaction::Hover
            } else {
                Interaction::Rest
            };
            let style = material.kind(Kind::Porcelain).style(interaction);
            if interactive {
                (style.flat, style.ink, transparent_black())
            } else {
                (
                    rgb(if hc { contrast::SURFACE } else { tokens::HOVER }).into(),
                    muted,
                    rgb(if hc { contrast::RULE } else { tokens::RULE }).into(),
                )
            }
        } else if self == Self::SearchInput {
            (
                if hc {
                    rgb(contrast::SURFACE).into()
                } else {
                    neutral.alpha(if state.focused { 0.07 } else { 0.045 })
                },
                if state.focused { focus } else { muted },
                if hc {
                    rgb(contrast::RULE).into()
                } else {
                    neutral.alpha(0.065)
                },
            )
        } else if self == Self::DestructiveButton && interactive && !hc {
            let ink = Hsla::from(rgb(tokens::ERROR));
            let alpha = if pressed {
                0.18
            } else if hovered {
                0.14
            } else {
                0.08
            };
            (ink.alpha(alpha), ink, transparent_black())
        } else if matches!(self, Self::SecondaryButton | Self::DestructiveButton) {
            let bg = if hc {
                rgb(if state.active || pressed {
                    contrast::SELECTED
                } else if hovered {
                    contrast::ELEVATED
                } else {
                    contrast::SURFACE
                })
                .into()
            } else {
                let (color, alpha) = if pressed {
                    (tokens::SIDEBAR, 0.90)
                } else if state.active {
                    (tokens::ACTIVE, 0.90)
                } else if hovered {
                    (tokens::HOVER, 0.85)
                } else {
                    (tokens::SURFACE, 0.78)
                };
                Hsla::from(rgb(color)).alpha(alpha)
            };
            let edge = if hc {
                rgb(contrast::RULE).into()
            } else {
                transparent_black()
            };
            (
                bg,
                if state.active {
                    material.active_ink()
                } else {
                    focus
                },
                edge,
            )
        } else if self == Self::Tab && state.active && interactive {
            let fill = if hc {
                selection_fill(true)
            } else if pressed {
                wash(metrics::PRESS_WASH)
            } else if hovered {
                wash(metrics::SELECT_WASH + metrics::HOVER_WASH)
            } else {
                selection_fill(false)
            };
            (
                fill,
                if hc { material.active_ink() } else { focus },
                if hc {
                    rgb(contrast::SECONDARY).into()
                } else {
                    transparent_black()
                },
            )
        } else if self == Self::SelectTrigger {
            let engaged = state.active || state.expanded;
            let (bg, edge) = if hc {
                (
                    rgb(if pressed || engaged {
                        contrast::SELECTED
                    } else if hovered {
                        contrast::ELEVATED
                    } else {
                        contrast::SURFACE
                    })
                    .into(),
                    rgb(contrast::RULE).into(),
                )
            } else {
                (
                    wash(if pressed {
                        0.15
                    } else if hovered || engaged {
                        0.10
                    } else {
                        0.055
                    }),
                    neutral.alpha(if hovered || engaged { 0.15 } else { 0.10 }),
                )
            };
            (bg, focus, edge)
        } else {
            let bg = if pressed {
                wash(metrics::PRESS_WASH)
            } else if state.active && self == Self::MenuItem {
                wash(metrics::SELECT_WASH)
            } else if hovered || state.expanded {
                wash(metrics::HOVER_WASH)
            } else if state.active && self == Self::GhostIcon {
                if hc {
                    rgb(contrast::SELECTED).into()
                } else {
                    accent.alpha(0.10)
                }
            } else {
                transparent_black()
            };
            let fg = if state.active && self != Self::MenuItem {
                material.active_ink()
            } else if state.disabled && !hc {
                rgb(tokens::MUTED).into()
            } else if self == Self::MenuItem || hovered || state.focused {
                focus
            } else {
                muted
            };
            let edge = transparent_black();
            (bg, fg, edge)
        };
        ControlStyle {
            bg,
            fg,
            border: if state.focused || hc && menu_cursor {
                focus.alpha(if hc { 1. } else { metrics::FOCUS_BORDER_ALPHA })
            } else {
                edge
            },
            radius: self.radius(false),
        }
    }

    fn is_primary(self) -> bool {
        matches!(
            self,
            Self::PrimaryCircle | Self::PrimaryButton | Self::DialogAction
        )
    }

    pub fn paint(
        self,
        control: Stateful<Div>,
        material: Material,
        state: ControlState,
    ) -> Stateful<Div> {
        let rest = self.resolve(material, state);
        let hover = self.resolve(
            material,
            ControlState {
                hovered: true,
                ..state
            },
        );
        let press = self.resolve(
            material,
            ControlState {
                pressed: true,
                ..state
            },
        );
        let focus = self.resolve(
            material,
            ControlState {
                focused: true,
                ..state
            },
        );
        let clear_focus = self.is_primary() && !state.disabled && !state.loading;
        control
            .border_1()
            .rounded(px(rest.radius))
            .bg(rest.bg)
            .text_color(rest.fg)
            .border_color(rest.border)
            .hover(move |style| style.bg(hover.bg).text_color(hover.fg))
            .active(move |style| style.bg(press.bg).text_color(press.fg))
            .focus_visible(move |style| {
                let style = style.text_color(focus.fg);
                if clear_focus {
                    style.border_color(rgb(tokens::CANVAS)).shadow(vec![
                        BoxShadow::new(px(0.), px(0.), focus.border)
                            .spread_radius(px(metrics::FOCUS_SPREAD)),
                    ])
                } else {
                    style.border_color(focus.border)
                }
            })
    }

    pub fn surface(self, material: Material, state: ControlState) -> guise::Surface {
        let rest = self.resolve(material, state);
        let hover = self.resolve(
            material,
            ControlState {
                hovered: true,
                ..state
            },
        );
        guise::Surface {
            bg: rest.bg,
            bg_hover: hover.bg,
            fg: rest.fg,
            border: (rest.border.a > 0.).then_some(rest.border),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCENTS: [u32; 4] = [0xffb578, 0xa0e7e7, 0xe3e4ea, 0xc77a93];
    const SHELL_SURFACES: [u32; 4] = [
        tokens::CANVAS,
        tokens::SIDEBAR,
        tokens::SURFACE,
        tokens::ELEVATED,
    ];
    const VARIANTS: [ControlVariant; 12] = [
        ControlVariant::PrimaryCircle,
        ControlVariant::PrimaryButton,
        ControlVariant::DestructiveButton,
        ControlVariant::SecondaryButton,
        ControlVariant::TransportIcon,
        ControlVariant::GhostIcon,
        ControlVariant::TextAction,
        ControlVariant::SearchInput,
        ControlVariant::SelectTrigger,
        ControlVariant::MenuItem,
        ControlVariant::Tab,
        ControlVariant::DialogAction,
    ];

    fn luminance(color: Hsla) -> f32 {
        let channel = |value: f32| {
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        let color = gpui::Rgba::from(color);
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
    }

    fn over(foreground: Hsla, backdrop: Hsla) -> Hsla {
        let foreground = gpui::Rgba::from(foreground);
        let backdrop = gpui::Rgba::from(backdrop);
        let alpha = foreground.a;
        gpui::Rgba {
            r: foreground.r * alpha + backdrop.r * (1. - alpha),
            g: foreground.g * alpha + backdrop.g * (1. - alpha),
            b: foreground.b * alpha + backdrop.b * (1. - alpha),
            a: 1.,
        }
        .into()
    }

    fn contrast(ink: Hsla, face: Hsla) -> f32 {
        let (ink, face) = (luminance(ink), luminance(face));
        (ink.max(face) + 0.05) / (ink.min(face) + 0.05)
    }

    #[test]
    fn selected_tab_has_a_visible_outline_in_high_contrast() {
        let material = Material::new(Kind::Ghost, rgb(ACCENTS[0]).into()).high_contrast(true);
        let style = ControlVariant::Tab.resolve(
            material,
            ControlState {
                active: true,
                ..ControlState::default()
            },
        );
        assert_eq!(style.border.a, 1.);
        assert!(contrast(style.border, style.bg) >= 3.);
    }

    #[test]
    fn control_labels_keep_contrast_on_shell_surfaces() {
        for accent in ACCENTS.map(|color| Hsla::from(rgb(color))) {
            for high_contrast in [false, true] {
                let material = Material::new(Kind::Ghost, accent).high_contrast(high_contrast);
                for variant in VARIANTS {
                    for (state, minimum) in [
                        (ControlState::default(), 4.5),
                        (
                            ControlState {
                                hovered: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                pressed: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                focused: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                active: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                hovered: true,
                                pressed: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                active: true,
                                hovered: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                active: true,
                                pressed: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                loading: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                expanded: true,
                                ..ControlState::default()
                            },
                            4.5,
                        ),
                        (
                            ControlState {
                                disabled: true,
                                ..ControlState::default()
                            },
                            3.,
                        ),
                    ] {
                        let style = variant.resolve(material, state);
                        if high_contrast
                            && state.active
                            && matches!(
                                variant,
                                ControlVariant::SecondaryButton
                                    | ControlVariant::TransportIcon
                                    | ControlVariant::GhostIcon
                                    | ControlVariant::TextAction
                                    | ControlVariant::Tab
                            )
                        {
                            assert_eq!(
                                style.fg,
                                Hsla::from(rgb(contrast::ACCENT)),
                                "{variant:?} {state:?} must use the high-contrast active ink"
                            );
                        }
                        for surface in SHELL_SURFACES {
                            let face = over(style.bg, rgb(surface).into());
                            let ratio = contrast(style.fg, face);
                            assert!(
                                ratio >= minimum,
                                "{variant:?} {state:?} high_contrast={high_contrast} surface={surface:06x} contrast {ratio:.2} below {minimum:.1}"
                            );
                        }
                    }
                }
            }
        }
    }
}
