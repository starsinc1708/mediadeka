#[path = "acquisition.rs"]
mod acquisition;
mod antislop;
mod appearance;
mod artwork_cache;
mod backup;
mod catalog_cache;
mod connections;
mod genius;
mod integrations;
mod language;
mod lidarr;
mod lyrics_typography;
mod network_diagnostics;
mod offline_storage;
pub(super) mod presentation;
mod profile_preferences;
mod public_catalog;
#[cfg(feature = "capture")]
mod shader_debug;
mod sound;
mod sound_downloads;
mod suppression;
mod transfer;
mod updates;
mod visual;

use gpui::{
    Context, Div, FontWeight, IntoElement, Role, Stateful, Window, div, point, prelude::*, px,
};
use guise::{Icon, IconName, Size, theme};

use crate::state::{HomeView, Intent, Screen};

use super::{
    MainView,
    components::{Activate, button, focus_reveal::RevealFocusedItem, glass_control::Tone},
    fluid_glass::tokens::{radius, size, space, text},
};
pub(super) use acquisition::{AcquisitionUi, OriginalRequest};
pub(super) use antislop::AntislopSettings;
#[cfg(feature = "capture")]
pub(super) use appearance::menus::Samples as EditorialMenuSamples;
pub(super) use genius::GeniusSettings;
pub(super) use integrations::IntegrationControls;
pub(super) use language::{LanguageSettings, install_language};
pub(super) use lidarr::LidarrSettings;
pub(super) use offline_storage::refresh as refresh_offline_storage;
pub(super) use profile_preferences::ProfileControls;
pub(super) use public_catalog::PublicCatalogSettings;
#[cfg(feature = "capture")]
pub(super) use shader_debug::ShaderDebug;
pub(super) use sound::SoundSettings;
pub(super) use sound_downloads::SoundDownloadSettings;
pub(super) use suppression::SuppressionSettings;
pub(super) use transfer::TransferUi;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Library,
    Downloads,
    Playback,
    Connections,
    Appearance,
    Profile,
    About,
}

impl Section {
    pub(super) const ALL: [Self; 7] = [
        Self::Library,
        Self::Downloads,
        Self::Playback,
        Self::Connections,
        Self::Appearance,
        Self::Profile,
        Self::About,
    ];

    fn definition(self) -> (&'static str, &'static str, &'static str, IconName) {
        match self {
            Self::Profile => (
                "settings-backup",
                "settings.profile",
                "settings.profile.summary",
                IconName::UserRound,
            ),
            Self::Appearance => (
                "settings-appearance",
                "settings.appearance",
                "settings.appearance.summary",
                IconName::Palette,
            ),
            Self::Playback => (
                "settings-sound",
                "settings.playback",
                "settings.playback.summary",
                IconName::Headphones,
            ),
            Self::Library => (
                "settings-library",
                "settings.media-library",
                "settings.media-library.summary",
                IconName::Library,
            ),
            Self::Downloads => (
                "settings-downloads",
                "settings.downloads.section",
                "settings.downloads.summary",
                IconName::Download,
            ),
            Self::Connections => (
                "settings-connections",
                "settings.services",
                "settings.services.summary",
                IconName::Plug,
            ),
            Self::About => (
                "settings-updates-heading",
                "settings.about",
                "settings.about.summary",
                IconName::Info,
            ),
        }
    }

    fn heading_order(self) -> isize {
        match self {
            Self::Profile => 24,
            Self::Appearance => 750,
            Self::Playback => 1_089,
            Self::Library => 698,
            Self::Downloads => 695,
            Self::Connections => 30,
            Self::About => 1_199,
        }
    }

    fn advanced(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Appearance
            | Self::Playback
            | Self::Library
            | Self::Downloads
            | Self::Connections => Some(("settings-show-advanced", "settings.advanced")),
            Self::About => Some(("settings-show-diagnostics", "settings.diagnostics")),
            Self::Profile => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SaveStatus {
    Idle,
    Saving,
    Deferred,
    Failed,
    Saved,
}

impl SaveStatus {
    fn resolve(saving: bool, failed: bool, deferred: bool, saved: bool) -> Self {
        if saving {
            Self::Saving
        } else if failed {
            Self::Failed
        } else if deferred {
            Self::Deferred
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

    pub(super) fn open_settings_section(
        &mut self,
        section: Section,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let direct = !self.workspace.on_settings();
        self.show_music_page(super::workspace::Page::Settings, window, cx);
        if self.workspace.on_settings() && !self.is_settings_login() && !self.soloist.is_open() {
            self.settings_direct_entry |= direct;
            if section == Section::Playback {
                self.ensure_sound_settings(cx);
            }
            if self.settings_section != Some(section) || self.settings_advanced {
                self.settings_section = Some(section);
                self.settings_advanced = false;
                self.set_acquisition_details(false);
                self.reset_settings_scroll();
            }
            if self.panel_replaces_page(window) {
                self.leave_panel_page(cx);
            }
            self.request_workspace_focus(self.settings_heading_focus.clone());
            cx.notify();
        }
    }

    pub(super) fn return_to_settings(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.workspace.on_settings() {
            return false;
        }
        let Some(section) = self.settings_section else {
            return false;
        };
        if self.settings_advanced {
            self.settings_advanced = false;
            self.set_acquisition_details(false);
            self.request_workspace_focus(self.settings_advanced_focus.clone());
        } else {
            self.settings_section = None;
            self.settings_direct_entry = false;
            self.request_workspace_focus(self.settings_sections[section as usize].clone());
        }
        self.reset_settings_scroll();
        cx.notify();
        true
    }

    fn reset_settings_scroll(&mut self) {
        self.stop_workspace_scrolling();
        self.cancel_workspace_scroll_restore();
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(super) fn render_settings(
        &self,
        home: &HomeView,
        busy: bool,
        compact: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let interactive = !busy && !self.is_settings_login() && !self.soloist.is_open();
        let gap = px(if compact { space::LG } else { space::SECTION });
        let (id, name) = match self.settings_section {
            Some(section) if self.settings_advanced => {
                let (_, key) = section
                    .advanced()
                    .unwrap_or(("settings-show-advanced", "settings.advanced"));
                ("settings-advanced-heading", crate::localization::text(key))
            }
            Some(section) => {
                let (id, key, _, _) = section.definition();
                (id, crate::localization::text(key))
            }
            None => ("settings-title", crate::tr!("settings.title")),
        };
        let title_size = if compact {
            text::PAGE_TITLE_COMPACT
        } else {
            text::PAGE_TITLE
        };
        let ink = theme(cx).primary();
        let heading = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Heading)
            .aria_label(name)
            .track_focus(
                &self
                    .settings_heading_focus
                    .clone()
                    .tab_index(self.settings_section.map_or(18, Section::heading_order)),
            )
            .focus_visible(move |style| style.text_color(ink))
            .text_size(super::theme::interface_px(title_size, cx))
            .line_height(super::theme::interface_px(title_size * 1.12, cx))
            .font_weight(FontWeight::SEMIBOLD)
            .child(name);
        let back = self.settings_section.map(|section| {
            let label = if self.settings_advanced {
                crate::localization::text(section.definition().1)
            } else {
                crate::tr!("settings.title")
            };
            let back = self
                .settings_link("settings-back", label, IconName::ArrowLeft, 17, cx)
                .on_activate(cx.listener(|view, _, _, cx| {
                    view.return_to_settings(cx);
                }));
            self.reveal_settings_control("settings-back", back)
        });
        div()
            .id("settings-page")
            .accessibility_id("settings-page")
            .role(Role::Group)
            .aria_label(crate::tr!("settings.title"))
            .w_full()
            .min_w_0()
            .max_w(px(840.))
            .pr(px(space::MD))
            .flex()
            .flex_col()
            .gap(gap)
            .children(back)
            .child(heading)
            .children(
                self.settings_save_status(cx)
                    .map(|status| self.reveal_settings_control("settings-save-status", status)),
            )
            .child(match self.settings_section {
                Some(section) if self.settings_advanced => self
                    .settings_advanced_content(section, home, interactive, compact, window, cx)
                    .into_any_element(),
                Some(section) => self
                    .settings_content(section, home, interactive, compact, window, cx)
                    .into_any_element(),
                None => self
                    .settings_index(!self.is_settings_login() && !self.soloist.is_open(), cx)
                    .into_any_element(),
            })
    }

    fn settings_index(&self, interactive: bool, cx: &Context<Self>) -> Stateful<Div> {
        let palette = theme(cx);
        let glass = self.glass_controls(cx);
        glass.group(
            div()
                .id("settings-shortcuts")
                .accessibility_id("settings-shortcuts")
                .role(Role::Navigation)
                .aria_label(crate::tr!("settings.sections"))
                .tab_group()
                .tab_index(20)
                .tab_stop(false)
                .w_full()
                .max_w(px(684.))
                .border_1()
                .min_w_0()
                .flex()
                .flex_col()
                .p(px(space::XS))
                .rounded(px(radius::INPUT))
                .children(
                    Section::ALL
                        .into_iter()
                        .enumerate()
                        .map(|(index, section)| {
                            let (id, key, summary, glyph) = section.definition();
                            let title = crate::localization::text(key);
                            let summary = crate::localization::text(summary);
                            let icon = div()
                                .bg(palette.body().hsla())
                                .flex()
                                .flex_none()
                                .size(px(size::SM))
                                .rounded(px(radius::CONTROL))
                                .items_center()
                                .justify_center()
                                .child(Icon::new(glyph).size(Size::Sm));
                            let row = button(format!("{id}-shortcut"), title, 20 + index as isize)
                                .aria_description(summary)
                                .track_focus(
                                    &self.settings_sections[index]
                                        .clone()
                                        .tab_index(20 + index as isize)
                                        .tab_stop(interactive),
                                )
                                .tab_stop(interactive)
                                .w_full()
                                .min_w_0()
                                .min_h(super::theme::interface_px(size::LG, cx))
                                .rounded(px(radius::CONTROL))
                                .px(px(space::SM))
                                .py(px(space::XS))
                                .gap(px(space::SM))
                                .child(icon)
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_size(super::theme::interface_px(
                                                    text::BODY,
                                                    cx,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .when(interactive, |title| {
                                                    title.text_color(palette.text())
                                                })
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_size(super::theme::interface_px(
                                                    text::CAPTION,
                                                    cx,
                                                ))
                                                .text_color(palette.dimmed())
                                                .child(summary),
                                        ),
                                )
                                .child(
                                    Icon::new(IconName::ChevronRight)
                                        .size(Size::Xs)
                                        .color(palette.dimmed().hsla()),
                                );
                            let row = glass.paint_enabled(row, Tone::Quiet, interactive).when(
                                interactive,
                                |row| {
                                    row.on_activate(cx.listener(move |view, _, window, cx| {
                                        view.open_settings_section(section, window, cx);
                                    }))
                                },
                            );
                            self.reveal_settings_control(id, row)
                        }),
                ),
        )
    }

    fn reveal_settings_control(
        &self,
        id: &'static str,
        control: impl IntoElement,
    ) -> RevealFocusedItem {
        RevealFocusedItem {
            id: (gpui::ElementId::from("settings-reveal"), id).into(),
            item: control.into_any_element(),
            scroll: self.scroll.clone(),
            top_clearance: px(0.),
            #[cfg(all(test, windows, feature = "capture"))]
            capture: None,
        }
    }

    fn settings_link(
        &self,
        id: &'static str,
        label: &'static str,
        icon: IconName,
        order: isize,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.glass_controls(cx).paint(
            button(id, label, order)
                .self_start()
                .min_h(px(size::SM))
                .gap(px(space::SM))
                .px(px(space::SM))
                .rounded(px(radius::CONTROL))
                .text_size(px(text::BODY))
                .child(Icon::new(icon).size(Size::Xs))
                .child(label),
            Tone::Quiet,
        )
    }

    fn settings_content(
        &self,
        section: Section,
        home: &HomeView,
        interactive: bool,
        compact: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let glass = self.glass_controls(cx);
        let content = match section {
            Section::Profile => presentation::stack()
                .child(self.profile_name_settings(interactive, cx))
                .child(self.language_settings(interactive, cx))
                .child(backup::Section { interactive, glass }),
            Section::Appearance => presentation::stack()
                .child(self.appearance_settings(compact, window, cx))
                .child(self.interface_size_settings(interactive, cx))
                .child(self.lyrics_typography_settings(interactive, cx)),
            Section::Playback => {
                presentation::stack().child(self.sound_settings(interactive, false, window, cx))
            }
            Section::Library => presentation::stack()
                .child(self.local_folder_settings(interactive, cx))
                .child(self.library_refresh_settings(interactive, cx))
                .child(presentation::intro(
                    crate::tr!("settings.library.offline-storage"),
                    crate::tr!("settings.library.offline-storage-description"),
                    cx,
                ))
                .child(offline_storage::section(interactive, false, glass, cx)),
            Section::Downloads => presentation::stack()
                .child(download_controls(700).child(self.acquisition_section(interactive, cx)))
                .child(
                    download_controls(710).child(self.download_location_settings(interactive, cx)),
                ),
            Section::Connections => presentation::stack()
                .child(presentation::intro(
                    crate::tr!("settings.public-catalog.title"),
                    crate::tr!("settings.public-catalog.description"),
                    cx,
                ))
                .child(self.connection_services(home, interactive, compact, cx))
                .child(self.lidarr_settings(interactive, cx))
                .child(self.genius_settings(interactive, cx))
                .child(self.listening_integration_settings(interactive, cx)),
            Section::About => presentation::stack()
                .child(
                    div()
                        .id("settings-updates")
                        .child(updates::Section { interactive, glass }),
                )
                .child(
                    self.settings_link(
                        "settings-help",
                        crate::tr!("settings.about.help"),
                        IconName::CircleHelp,
                        1_201,
                        cx,
                    )
                    .on_activate(|_, _, cx| {
                        cx.open_url("https://github.com/starsinc1708/mediadeka/issues")
                    }),
                ),
        };
        content
            .gap(px(space::LG))
            .children(section.advanced().map(|(id, key)| {
                let link = self
                    .settings_link(
                        id,
                        crate::localization::text(key),
                        IconName::ChevronRight,
                        1_300,
                        cx,
                    )
                    .track_focus(&self.settings_advanced_focus)
                    .on_activate(cx.listener(move |view, _, _, cx| {
                        view.open_advanced_settings(section, cx);
                    }));
                self.reveal_settings_control(id, link)
            }))
    }

    pub(super) fn open_advanced_settings(&mut self, section: Section, cx: &mut Context<Self>) {
        self.settings_advanced = true;
        self.set_acquisition_details(section == Section::Downloads);
        self.reset_settings_scroll();
        self.request_workspace_focus(self.settings_heading_focus.clone());
        cx.notify();
    }

    fn settings_advanced_content(
        &self,
        section: Section,
        home: &HomeView,
        interactive: bool,
        compact: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let glass = self.glass_controls(cx);
        let content = presentation::stack().gap(px(space::LG));
        match section {
            Section::Playback => content.child(self.sound_settings(interactive, true, window, cx)),
            Section::Library => content
                .child(self.transfer_settings(interactive, cx))
                .child(self.antislop_settings(interactive, cx))
                .child(self.suppression_settings(interactive, cx))
                .child(self.like_settings(home, interactive, cx))
                .child(offline_storage::section(interactive, true, glass, cx))
                .child(artwork_cache::section(interactive, glass, cx))
                .child(catalog_cache::section(interactive, glass, cx)),
            Section::Downloads => content
                .child(download_controls(700).child(self.sound_download_settings(interactive, cx)))
                .child(self.acquisition_advanced_settings(interactive, cx)),
            Section::Connections => content.child(self.public_catalog_settings(interactive, cx)),
            Section::About => content
                .child(
                    self.settings_link(
                        "settings-open-diagnostics",
                        crate::tr!("settings.diagnostics.open"),
                        IconName::Activity,
                        1_201,
                        cx,
                    )
                    .on_activate(
                        cx.listener(|view, _, window, cx| view.show_diagnostics(window, cx)),
                    ),
                )
                .child(network_diagnostics::section(interactive, glass, cx)),
            Section::Appearance => content.child(self.visual_settings(compact, cx)),
            Section::Profile => content,
        }
    }

    fn settings_save_status(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let integrations = self.integrations.read(cx);
        let saving = self.profile_controls.is_saving()
            || self.appearance_writes.is_saving()
            || self.panel.is_saving()
            || self.pins.is_writing()
            || self.mini_player.is_saving()
            || self.language_settings.is_saving()
            || integrations.preferences_saving();
        let failed = !saving
            && (self.profile_controls.has_failed()
                || self.appearance_writes.has_failed()
                || self.panel.has_failed()
                || self.pins.has_failed()
                || self.mini_player.has_failed()
                || self.language_settings.has_failed()
                || integrations.save_failed());
        let saved = self.settings_saved || integrations.saved();
        let state =
            SaveStatus::resolve(saving, failed, self.appearance_writes.has_deferred(), saved);
        let (id, label, tone) = match state {
            SaveStatus::Saving => (
                "settings-save-saving",
                crate::tr!("settings.save.saving"),
                presentation::Tone::Caution,
            ),
            SaveStatus::Deferred => (
                "settings-save-deferred",
                crate::tr!("settings.save.deferred"),
                presentation::Tone::Caution,
            ),
            SaveStatus::Failed => (
                "settings-save-failed",
                crate::tr!("settings.save.failed"),
                presentation::Tone::Error,
            ),
            SaveStatus::Saved => (
                "settings-save-saved",
                crate::tr!("settings.save.saved"),
                presentation::Tone::Good,
            ),
            SaveStatus::Idle => return None,
        };
        let mut row = div()
            .id("settings-save-status")
            .accessibility_id("settings-save-status")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::XS))
            .child(presentation::state(id, label, tone, cx));
        if matches!(state, SaveStatus::Failed | SaveStatus::Deferred) {
            let glass = self.glass_controls(cx);
            let retry_enabled = !self.profile_controls.retry_blocked();
            let label = crate::tr!("action.retry-save");
            let retry = glass
                .paint_enabled(
                    button("settings-save-retry", label, 29)
                        .h(px(size::XS))
                        .px(px(space::SM))
                        .rounded(px(radius::CONTROL))
                        .text_size(px(text::METADATA))
                        .child(label),
                    Tone::Quiet,
                    retry_enabled,
                )
                .when(retry_enabled, |control| {
                    control.on_activate(
                        cx.listener(|view, _, window, cx| view.retry_settings_save(window, cx)),
                    )
                });
            #[cfg(feature = "capture")]
            let retry = self.settings_retry_bounds.capture(retry);
            row = row.child(retry);
        }
        Some(row)
    }

    #[cfg(feature = "capture")]
    pub fn settings_retry_bounds_for_capture(&self) -> gpui::Bounds<gpui::Pixels> {
        self.settings_retry_bounds.get()
    }

    fn retry_settings_save(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.profile_controls.retry_blocked() {
            return;
        }
        self.request_workspace_focus(self.settings_heading_focus.clone());
        if self.profile_controls.has_failed() {
            self.retry_profile_settings(cx);
        }
        if self.appearance_writes.has_failed() || self.appearance_writes.has_deferred() {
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

fn download_controls(order: isize) -> Div {
    div().tab_group().tab_index(order).tab_stop(false)
}

#[cfg(test)]
mod tests {
    use super::SaveStatus;

    #[test]
    fn save_status_prefers_active_writes_and_failures() {
        assert_eq!(
            SaveStatus::resolve(false, false, false, false),
            SaveStatus::Idle
        );
        assert_eq!(
            SaveStatus::resolve(false, false, false, true),
            SaveStatus::Saved
        );
        assert_eq!(
            SaveStatus::resolve(false, true, false, true),
            SaveStatus::Failed
        );
        assert_eq!(
            SaveStatus::resolve(true, true, false, true),
            SaveStatus::Saving
        );
    }
}
