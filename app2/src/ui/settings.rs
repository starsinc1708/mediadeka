mod antislop;
mod appearance;
mod artwork_cache;
mod backup;
mod catalog_cache;
mod genius;
mod integrations;
mod language;
mod lyrics_typography;
mod network_diagnostics;
#[cfg(feature = "capture")]
mod shader_debug;
mod sound;
mod sound_downloads;
mod suppression;
mod updates;
mod visual;

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, Pixels, Role, Stateful, Window, canvas, div,
    prelude::*, px, rgb,
};
use guise::{Button, Icon, IconName, Variant, theme};

use crate::{
    providers::{Profile, ProviderId},
    state::{ActiveSession, HomeView, Intent, Screen},
};

use super::{
    MainView,
    assets::{provider_index, provider_mark},
    components::{
        Activate, button, content_state::empty_state, focus_reveal::RevealFocusedItem,
        glass_control::Tone, scrollbar::set_handle_offset,
    },
    design_system::controls::ControlVariant,
    fluid_glass::tokens::{self, radius, size, space, text},
    music::status,
    theme::SETTINGS_ERROR_BACKGROUND,
};
pub(super) use antislop::AntislopSettings;
#[cfg(feature = "capture")]
pub(super) use appearance::menus::Samples as EditorialMenuSamples;
pub(super) use genius::GeniusSettings;
pub(super) use integrations::IntegrationControls;
pub(super) use language::{LanguageSettings, install_language};
#[cfg(feature = "capture")]
pub(super) use shader_debug::ShaderDebug;
pub(super) use sound::SoundSettings;
pub(super) use sound_downloads::SoundDownloadSettings;
pub(super) use suppression::SuppressionSettings;

pub(super) const SETTINGS_SECTIONS: [(&str, &str, isize); 7] = [
    ("settings-connections", "settings.connections", 30),
    ("settings-library", "settings.library", 699),
    ("settings-integrations", "settings.integrations", 729),
    ("settings-appearance", "settings.appearance", 759),
    ("settings-sound", "settings.sound", 1_100),
    ("settings-backup", "settings.backup", 1_150),
    ("settings-updates-heading", "settings.updates.title", 1_199),
];
type SectionOffset = Rc<Cell<Option<Pixels>>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SaveStatus {
    Idle,
    Saving,
    Failed,
    Saved,
}

impl SaveStatus {
    fn resolve(saving: bool, failed: bool, saved: bool) -> Self {
        if saving {
            Self::Saving
        } else if failed {
            Self::Failed
        } else if saved {
            Self::Saved
        } else {
            Self::Idle
        }
    }
}

impl MainView {
    #[cfg(feature = "capture")]
    pub fn enable_settings_diagnostics_for_capture(&mut self, cx: &mut Context<Self>) {
        self.settings_diagnostics = true;
        cx.notify();
    }

    pub(super) fn connections_settings(
        &self,
        home: &HomeView,
        busy: bool,
        compact: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let interactive = !busy && !self.is_settings_login() && !self.soloist.is_open();
        let glass = self.glass_controls(cx);
        let palette = theme(cx);
        let gap = px(if compact { space::LG } else { space::SECTION });
        let anchors: [SectionOffset; SETTINGS_SECTIONS.len()] =
            std::array::from_fn(|_| SectionOffset::default());
        let section_size = if compact { 20. } else { text::SECTION_TITLE };
        let title_size = if compact {
            tokens::text::PAGE_TITLE_COMPACT
        } else {
            tokens::text::PAGE_TITLE
        };
        let title = div()
            .id("settings-title")
            .accessibility_id("settings-title")
            .role(Role::Heading)
            .aria_label(crate::tr!("settings.title"))
            .text_size(px(title_size))
            .line_height(px(title_size * 1.12))
            .font_weight(FontWeight::SEMIBOLD)
            .child(crate::tr!("settings.title"));
        div().w_full().flex().child(
            div()
                .id("settings-page")
                .accessibility_id("settings-page")
                .role(Role::Group)
                .aria_label(crate::tr!("settings.title"))
                .w_full()
                .max_w(px(1180.))
                .flex()
                .flex_col()
                .gap(if compact { gap } else { px(space::BLOCK) })
                .child(
                    div()
                        .flex()
                        .gap(gap)
                        .flex_wrap()
                        .items_end()
                        .justify_between()
                        .pb(px(if compact { 8. } else { 14. }))
                        .border_b_1()
                        .border_color(palette.border())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(title)
                                .children(self.settings_save_status(cx)),
                        )
                        .child(self.settings_shortcuts(&anchors, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::MD))
                        .child(
                            div()
                                .id("settings-general")
                                .accessibility_id("settings-general")
                                .role(Role::Heading)
                                .text_size(px(section_size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(crate::tr!("settings.general")),
                        )
                        .child(self.language_settings(interactive, cx)),
                )
                .child(
                    self.settings_section(0, section_size, compact, &anchors[0], cx)
                        .child(self.connection_services(home, interactive, compact, cx))
                        .child(self.genius_settings(interactive, cx)),
                )
                .child(
                    self.settings_section(1, section_size, compact, &anchors[1], cx)
                        .child(self.local_folder_settings(interactive, cx))
                        .child(self.sound_download_settings(interactive, cx))
                        .child(artwork_cache::section(interactive, glass, cx))
                        .child(catalog_cache::section(interactive, glass, cx))
                        .child(
                            div()
                                .id("settings-library-preferences")
                                .accessibility_id("settings-library-preferences")
                                .role(Role::Group)
                                .aria_label(crate::tr!("settings.library-preferences"))
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(space::MD))
                                .border_t_1()
                                .border_color(palette.border())
                                .pt(px(space::LG))
                                .child(
                                    div()
                                        .id("settings-library-preferences-heading")
                                        .role(Role::Heading)
                                        .text_size(px(text::CARD_TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(crate::tr!("settings.library-preferences")),
                                )
                                .child(self.like_settings(home, interactive, cx))
                                .child(self.antislop_settings(interactive, cx))
                                .child(self.suppression_settings(interactive, cx)),
                        )
                        .child(network_diagnostics::section(interactive, glass, cx)),
                )
                .child(
                    self.settings_section(2, section_size, compact, &anchors[2], cx)
                        .child(self.listening_integration_settings(interactive, cx)),
                )
                .child(
                    self.settings_section(3, section_size, compact, &anchors[3], cx)
                        .child(self.appearance_settings(compact, window, cx))
                        .child(self.lyrics_typography_settings(interactive, cx)),
                )
                .child(
                    self.settings_section(4, section_size, compact, &anchors[4], cx)
                        .child(self.sound_settings(interactive, cx)),
                )
                .child(
                    self.settings_section(5, section_size, compact, &anchors[5], cx)
                        .child(backup::Section { interactive, glass }),
                )
                .child(
                    self.settings_section(6, section_size, compact, &anchors[6], cx)
                        .id("settings-updates")
                        .child(updates::Section { interactive, glass }),
                ),
        )
    }

    fn settings_section(
        &self,
        index: usize,
        heading_size: f32,
        compact: bool,
        anchor: &SectionOffset,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .w_full()
            .min_w_0()
            .border_t_1()
            .border_color(theme(cx).border())
            .pt(px(if compact { space::MD } else { space::LG }))
            .flex()
            .flex_col()
            .gap(px(space::MD))
            .child(self.settings_section_heading(index, heading_size, anchor, cx))
    }

    fn settings_save_status(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let integrations = self.integrations.read(cx);
        let saving = self.appearance_writes.is_saving()
            || self.panel.is_saving()
            || self.pins.is_writing()
            || self.mini_player.is_saving()
            || self.language_settings.is_saving()
            || integrations.preferences_saving();
        let failed = !saving
            && (self.appearance_writes.has_failed()
                || self.panel.has_failed()
                || self.pins.has_failed()
                || self.mini_player.has_failed()
                || self.language_settings.has_failed()
                || integrations.save_failed());
        let saved = self.settings_saved || integrations.saved();
        let (id, label) = match SaveStatus::resolve(saving, failed, saved) {
            SaveStatus::Saving => ("settings-save-saving", crate::tr!("settings.save.saving")),
            SaveStatus::Failed => ("settings-save-failed", crate::tr!("settings.save.failed")),
            SaveStatus::Saved => ("settings-save-saved", crate::tr!("settings.save.saved")),
            SaveStatus::Idle => return None,
        };
        let mut row = div()
            .id("settings-save-status")
            .accessibility_id("settings-save-status")
            .flex()
            .items_center()
            .gap(px(space::XS))
            .child(status(id, label));
        if failed {
            let glass = self.glass_controls(cx);
            row = row.child(
                glass
                    .paint_enabled(
                        button("settings-save-retry", crate::tr!("action.retry-save"), 29)
                            .h(px(size::XS))
                            .px(px(space::SM))
                            .rounded(px(radius::CONTROL))
                            .text_size(px(text::METADATA)),
                        Tone::Quiet,
                        true,
                    )
                    .on_activate(
                        cx.listener(|view, _, window, cx| view.retry_settings_save(window, cx)),
                    ),
            );
        }
        Some(row)
    }

    fn retry_settings_save(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.appearance_writes.has_failed() {
            self.retry_appearance_save(cx);
        }
        if self.panel.has_failed() {
            self.retry_panel_save(cx);
        }
        if self.pins.has_failed() {
            self.retry_pin_save(cx);
        }
        if self.mini_player.has_failed() {
            self.retry_mini_player_save(cx);
        }
        if self.language_settings.has_failed() {
            self.retry_language_save(window, cx);
        }
        if self.integrations.read(cx).save_failed() {
            self.integrations
                .update(cx, |integrations, cx| integrations.retry_preferences(cx));
        }
    }

    fn settings_shortcuts(
        &self,
        anchors: &[SectionOffset; SETTINGS_SECTIONS.len()],
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let glass = self.glass_controls(cx);
        let palette = theme(cx);
        div()
            .id("settings-shortcuts")
            .accessibility_id("settings-shortcuts")
            .role(Role::Navigation)
            .aria_label(crate::tr!("settings.sections"))
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .children(
                SETTINGS_SECTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(index, (id, key, _))| {
                        let title = crate::localization::text(key);
                        let anchor = anchors[index].clone();
                        let focus = self.settings_sections[index].clone();
                        glass
                            .paint(
                                button(
                                    format!("{id}-shortcut"),
                                    crate::trf!("settings.jump-to", title),
                                    20 + index as isize,
                                )
                                .h(px(size::SM))
                                .px(px(space::SM))
                                .gap(px(space::XS))
                                .rounded(px(radius::CONTROL))
                                .text_size(px(text::METADATA)),
                                Tone::Quiet,
                            )
                            .child(title)
                            .child(
                                Icon::new(IconName::ArrowDown)
                                    .pixel_size(px(text::METADATA))
                                    .color(palette.dimmed().hsla()),
                            )
                            .on_activate(cx.listener(move |view, _, window, cx| {
                                let Some(offset) = anchor.get() else {
                                    return;
                                };
                                view.stop_workspace_scrolling();
                                set_handle_offset(&view.scroll, offset);
                                window.focus(&focus, cx);
                                cx.notify();
                            }))
                    }),
            )
    }

    fn settings_section_heading(
        &self,
        index: usize,
        size: f32,
        anchor: &SectionOffset,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (id, key, order) = SETTINGS_SECTIONS[index];
        let title = crate::localization::text(key);
        let anchor = anchor.clone();
        let scroll = self.scroll.clone();
        let focus_ink = theme(cx).primary();
        let focus = self.settings_sections[index].clone().tab_index(order);
        let jump = (index == 0 && self.settings_connections_jump).then(|| cx.weak_entity());
        div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Heading)
            .aria_label(title)
            .track_focus(&focus)
            .relative()
            .focus_visible(move |style| style.text_color(focus_ink))
            .text_size(px(size))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let offset = bounds.top() - scroll.bounds().top() - scroll.offset().y;
                        anchor.set(Some(offset));
                        if let Some(view) = jump {
                            window.defer(cx, move |window, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    if view.workspace.on_settings()
                                        && view.settings_connections_jump
                                    {
                                        view.settings_connections_jump = false;
                                        view.stop_workspace_scrolling();
                                        set_handle_offset(&view.scroll, offset);
                                        window.focus(&view.settings_sections[0], cx);
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0(),
            )
            .child(title)
    }

    fn connection_services(
        &self,
        home: &HomeView,
        interactive: bool,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let glass = self.glass_controls(cx);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(home.accounts.is_empty(), |column| {
                column.child(empty_state(
                    "settings-accounts-empty",
                    crate::tr!("settings.empty-accounts"),
                    None,
                    IconName::Plug,
                    cx,
                ))
            })
            .when_some(home.switch_issue.as_ref(), |body, issue| {
                body.child(
                    div()
                        .id("settings-connection-error")
                        .accessibility_id("settings-connection-error")
                        .role(Role::Alert)
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(px(6.))
                        .bg(rgb(SETTINGS_ERROR_BACKGROUND))
                        .border_1()
                        .text_color(rgb(if glass.contrast() {
                            tokens::contrast::PRIMARY
                        } else {
                            tokens::ERROR
                        }))
                        .text_size(px(text::METADATA))
                        .child(issue.to_string()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(ProviderId::ALL.into_iter().enumerate().flat_map(
                        |(index, provider)| {
                            let order = 31 + 3 * index as isize;
                            let profile = home
                                .accounts
                                .iter()
                                .find(|account| account.provider == provider)
                                .map(|account| &account.profile);
                            let row = self.reveal_connection_focus(
                                provider.as_str(),
                                self.service_row(
                                    provider,
                                    profile,
                                    interactive,
                                    compact,
                                    order,
                                    cx,
                                ),
                            );
                            let soloist = (provider == ProviderId::Spotify).then(|| {
                                self.reveal_connection_focus(
                                    "soloist",
                                    self.soloist_settings(interactive, order + 2, cx),
                                )
                            });
                            [Some(row), soloist].into_iter().flatten()
                        },
                    )),
            )
    }

    fn reveal_connection_focus(&self, id: &'static str, row: impl IntoElement) -> AnyElement {
        RevealFocusedItem {
            id: (gpui::ElementId::from("settings-reveal-focus"), id).into(),
            item: row.into_any_element(),
            scroll: self.scroll.clone(),
            top_clearance: Pixels::ZERO,
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
        .into_any_element()
    }

    fn service_row(
        &self,
        provider: ProviderId,
        profile: Option<&Profile>,
        interactive: bool,
        compact: bool,
        order: isize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let connected = profile.is_some();
        let palette = theme(cx);
        let glass = self.glass_controls(cx);
        let is_primary = matches!(self.state.home_view().map(|(view, _)| &view.session),
            Some(ActiveSession::Account { provider: current, .. }) if *current == provider);
        let operation = if connected { "sign-out" } else { "sign-in" };
        let label = if connected {
            crate::tr!("settings.sign-out")
        } else {
            crate::tr!("settings.sign-in")
        };
        let name = provider.display_name();
        let id = format!("settings-{operation}-{}", provider.as_str());
        let control = ControlVariant::TextAction
            .text_button(
                Button::new(id, label).variant(if connected {
                    Variant::Subtle
                } else {
                    Variant::Default
                }),
                glass,
            )
            .accessible_name(format!("{label} · {name}"))
            .size(guise::Size::Xs)
            .full_width(true);
        div()
            .id(("settings-provider", provider_index(provider)))
            .accessibility_id(format!("settings-provider-{}", provider.as_str()))
            .role(Role::Group)
            .aria_label(name)
            .min_h(px(if compact { 45. } else { 62. }))
            .flex()
            .gap(px(12.))
            .items_center()
            .border_t_1()
            .border_color(palette.border())
            .child(provider_mark(provider, if compact { 20. } else { 24. }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(text::CARD_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text())
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(text::CAPTION))
                            .text_color(if is_primary {
                                palette.primary()
                            } else {
                                palette.dimmed()
                            })
                            .child(match profile {
                                Some(profile) if is_primary => {
                                    crate::trf!("settings.primary-detail", name = profile.name)
                                }
                                Some(profile) => profile.name.clone(),
                                None => crate::tr!("settings.disconnected").to_owned(),
                            }),
                    ),
            )
            .children(profile.filter(|_| !is_primary).map(|profile| {
                let profile_id = profile.id.clone();
                ControlVariant::TextAction
                    .text_button(
                        Button::new(
                            format!("settings-primary-{}", provider.as_str()),
                            crate::tr!("settings.make-primary"),
                        )
                        .variant(Variant::Subtle),
                        glass,
                    )
                    .accessible_name(crate::trf!("settings.make-primary-provider", name))
                    .size(guise::Size::Xs)
                    .tab_order(order)
                    .disabled(!interactive)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.run_account(provider, profile_id.clone(), cx)
                    }))
            }))
            .child(div().w(px(86.)).flex_none().child(if interactive {
                let focus = self.provider_focus[provider_index(provider)]
                    .clone()
                    .tab_index(order + 1);
                control
                    .track_focus(&focus)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if connected {
                            this.run(Intent::Disconnect(provider), cx);
                        } else {
                            this.open_settings_connection(provider, window, cx);
                        }
                    }))
            } else {
                control.disabled(true)
            }))
    }

    pub(super) fn disconnecting(&self) -> bool {
        matches!(self.state.screen(), Screen::Pending(Intent::Disconnect(_)))
    }

    pub(super) fn tab_focus(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.listening.mode().is_some() {
            if reverse {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return;
        }
        let modal = self
            .soloist
            .modal_focus()
            .or_else(|| self.is_settings_login().then_some(&self.connection_focus))
            .or_else(|| self.like_menu_focus())
            .cloned();
        if modal.is_none()
            && (self.cycle_playlist_menu(reverse, window, cx)
                || self.tab_history(reverse, window, cx))
        {
            return;
        }
        let mut first_outside = None;
        loop {
            if reverse {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            let Some(modal) = &modal else {
                return;
            };
            if modal.contains_focused(window, cx) {
                return;
            }
            let focused = window.focused(cx);
            if focused.is_none() || focused == first_outside {
                window.focus(modal, cx);
                return;
            }
            if first_outside.is_none() {
                first_outside = focused;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SaveStatus;

    #[test]
    fn save_status_prefers_active_writes_and_failures() {
        assert_eq!(SaveStatus::resolve(false, false, false), SaveStatus::Idle);
        assert_eq!(SaveStatus::resolve(false, false, true), SaveStatus::Saved);
        assert_eq!(SaveStatus::resolve(false, true, true), SaveStatus::Failed);
        assert_eq!(SaveStatus::resolve(true, true, true), SaveStatus::Saving);
    }
}
