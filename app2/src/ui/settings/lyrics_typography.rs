use gpui::{Context, Div, FontWeight, Role, Stateful, Toggled, div, prelude::*, px, rgb};
use guise::theme;

use crate::{
    appearance::{LyricsFont, LyricsTextSize, LyricsTypography},
    storage::LocalChange,
    ui::{
        MainView, appearance,
        components::{Activate, button, glass_control::Tone},
        fluid_glass::tokens::{contrast, radius, size, space, text},
    },
};

impl MainView {
    #[cfg(feature = "capture")]
    pub fn reveal_lyrics_typography_for_capture(
        &self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bounds) = window.rendered_span(0x4c59524943535459) else {
            return false;
        };
        let target = if window.viewport_size().height < px(500.) {
            84.
        } else {
            140.
        };
        let scroll = bounds.top() - px(target) - self.scroll.offset().y;
        self.set_home_scroll_offset_for_capture(f32::from(scroll), cx);
        true
    }

    pub(super) fn lyrics_typography_settings(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let current = self.appearance.lyrics;
        let current_font = if appearance::lyrics_font(cx).is_some() {
            current.font
        } else {
            LyricsFont::Default
        };
        let glass = self.glass_controls(cx);
        let choice = |id: String, label: &'static str, order, selected| {
            let control = button(id, label, order)
                .role(Role::RadioButton)
                .aria_selected(selected)
                .aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .tab_stop(interactive)
                .h(px(size::SM))
                .px(px(space::SM))
                .rounded(px(radius::CONTROL))
                .text_size(px(text::BODY))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .child(label);
            let tone = if selected {
                Tone::Selected
            } else {
                Tone::Quiet
            };
            glass.paint_enabled(control, tone, interactive)
        };
        let font_choices = LyricsFont::ALL
            .into_iter()
            .enumerate()
            .filter_map(|(index, font)| {
                let family = appearance::lyrics_font_family(cx, font);
                let label = if font == LyricsFont::Default {
                    family.unwrap_or(crate::tr!("settings.lyrics.default-font"))
                } else {
                    family?
                };
                Some(
                    choice(
                        format!("settings-lyrics-font-{}", font.as_str()),
                        label,
                        index as isize,
                        current_font == font,
                    )
                    .when(interactive, |control| {
                        control.on_activate(cx.listener(move |view, _, _, cx| {
                            view.update_lyrics_typography(
                                LyricsTypography {
                                    font,
                                    ..view.appearance.lyrics
                                },
                                cx,
                            );
                        }))
                    }),
                )
            });
        let size_choices = LyricsTextSize::ALL
            .into_iter()
            .enumerate()
            .map(|(index, size)| {
                choice(
                    format!("settings-lyrics-size-{}", size.as_str()),
                    size.label(),
                    LyricsFont::ALL.len() as isize + index as isize,
                    current.size == size,
                )
                .when(interactive, |control| {
                    control.on_activate(cx.listener(move |view, _, _, cx| {
                        view.update_lyrics_typography(
                            LyricsTypography {
                                size,
                                ..view.appearance.lyrics
                            },
                            cx,
                        );
                    }))
                })
            });

        let section = div()
            .id("settings-lyrics-controls")
            .tab_index(1_090)
            .tab_group()
            .tab_stop(false)
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .child(
                div()
                    .id("settings-lyrics-typography")
                    .accessibility_id("settings-lyrics-typography")
                    .role(Role::Heading)
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("settings.lyrics.title")),
            );
        #[cfg(feature = "capture")]
        let section = section.relative().child(
            gpui::canvas(
                |_, _, _| (),
                |bounds, (), window, _| window.with_paint_span(0x4c59524943535459, bounds, |_| {}),
            )
            .absolute()
            .size_full(),
        );
        section
            .child(
                choice_group(
                    "settings-lyrics-font",
                    crate::tr!("settings.lyrics.font"),
                    cx,
                )
                .children(font_choices),
            )
            .child(
                choice_group(
                    "settings-lyrics-size",
                    crate::tr!("settings.lyrics.size"),
                    cx,
                )
                .children(size_choices),
            )
            .when_some(
                self.appearance_writes.save_error(true).map(str::to_owned),
                |section, error| {
                    section.child(
                        div()
                            .id("settings-lyrics-error")
                            .accessibility_id("settings-lyrics-error")
                            .role(Role::Alert)
                            .text_size(px(text::BODY))
                            .text_color(rgb(contrast::ACCENT))
                            .child(error),
                    )
                },
            )
    }

    pub(in crate::ui) fn update_lyrics_typography(
        &mut self,
        typography: LyricsTypography,
        cx: &mut Context<Self>,
    ) {
        if self.appearance.lyrics == typography {
            return;
        }
        self.appearance.lyrics = typography;
        appearance::set_lyrics_typography(cx, typography);
        self.lyrics
            .update(cx, |lyrics, cx| lyrics.typography_changed(cx));
        self.persist_appearance(LocalChange::LyricsTypography(typography), cx);
        cx.notify();
    }
}

fn choice_group(id: &'static str, label: &'static str, cx: &Context<MainView>) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::RadioGroup)
        .aria_label(label)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::SM))
        .child(
            div()
                .w(px(56.))
                .flex_none()
                .text_size(px(text::CAPTION))
                .text_color(theme(cx).dimmed())
                .child(label),
        )
}
