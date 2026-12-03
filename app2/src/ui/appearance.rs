//! The appearance active in this process.

use std::{cell::OnceCell, collections::VecDeque, mem::discriminant};

use gpui::{App, Context, Global, Task};

use crate::{
    appearance::{Appearance, GlassPalette, LyricsFont, LyricsTypography, TrackColumn},
    storage::{LocalChange, Store},
    visual::VisualSettings,
};

#[derive(Default)]
pub(super) struct Writes {
    pending: VecDeque<LocalChange>,
    writer: Option<Task<()>>,
    pub(super) changed_density: bool,
    pub(super) changed_columns: bool,
    pub(super) lyrics_error: Option<String>,
}

impl Writes {
    pub(super) fn is_saving(&self) -> bool {
        self.writer.is_some()
    }
}

impl super::MainView {
    pub(in crate::ui) fn toggle_track_column(
        &mut self,
        column: TrackColumn,
        cx: &mut Context<Self>,
    ) {
        let visibility = self.track_column_visibility.toggle(column);
        self.track_column_visibility = visibility;
        self.persist_appearance(LocalChange::TrackColumns(visibility.hidden_columns()), cx);
        cx.notify();
    }

    pub(in crate::ui) fn persist_appearance(
        &mut self,
        change: LocalChange,
        cx: &mut Context<Self>,
    ) {
        let writes = &mut self.appearance_writes;
        if matches!(change, LocalChange::LyricsTypography(_)) {
            writes.lyrics_error = None;
        } else {
            self.appearance_error = None;
        }
        writes.changed_density |= matches!(change, LocalChange::TrackDensity(_));
        writes.changed_columns |= matches!(change, LocalChange::TrackColumns(_));
        writes
            .pending
            .retain(|pending| discriminant(pending) != discriminant(&change));
        writes.pending.push_back(change);
        if writes.writer.is_some() {
            return;
        }
        writes.writer = Some(cx.spawn(async move |view, cx| {
            while let Ok(Some(change)) =
                view.update(cx, |view, _| view.appearance_writes.pending.pop_front())
            {
                let lyrics = matches!(change, LocalChange::LyricsTypography(_));
                let result = crate::runtime::database()
                    .spawn(move || Store::open_default()?.write_local_change(change))
                    .await;
                if let Err(error) = result {
                    let _ = view.update(cx, |view, cx| {
                        let error = if lyrics {
                            let error = format!("Не удалось сохранить настройки текста: {error}");
                            view.appearance_writes.lyrics_error = Some(error.clone());
                            error
                        } else {
                            let error = format!("Не удалось сохранить оформление: {error}");
                            view.appearance_error = Some(error.clone());
                            error
                        };
                        eprintln!("{error}");
                        view.player
                            .update(cx, |player, cx| player.show_notice(error, cx));
                        cx.notify();
                    });
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.appearance_writes.writer = None;
                view.finish_shutdown(cx);
            });
        }));
    }
}

#[derive(Clone, Copy)]
struct ActiveAppearance(Appearance);

impl Global for ActiveAppearance {}

struct LyricsFontFamilies {
    default: Option<&'static str>,
    system_sans: Option<&'static str>,
    serif: Option<&'static str>,
}

#[derive(Default)]
struct AvailableLyricsFonts(OnceCell<LyricsFontFamilies>);

impl Global for AvailableLyricsFonts {}

impl LyricsFontFamilies {
    fn detect(cx: &App) -> Self {
        let names = cx.text_system().all_font_names();
        let (sans, serif): (&[_], &[_]) = if cfg!(target_os = "windows") {
            (&["Segoe UI", "Arial"], &["Georgia", "Times New Roman"])
        } else if cfg!(target_os = "macos") {
            (
                &["Helvetica Neue", "Arial"],
                &["Georgia", "Times New Roman"],
            )
        } else {
            (
                &["Noto Sans", "DejaVu Sans", "Liberation Sans"],
                &["Noto Serif", "DejaVu Serif", "Liberation Serif"],
            )
        };
        let installed = |choices: &[&'static str]| {
            choices.iter().copied().find(|candidate| {
                names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(candidate))
            })
        };
        Self {
            default: installed(&[super::theme::FONT_FAMILY]),
            system_sans: installed(sans),
            serif: installed(serif),
        }
    }

    fn family(&self, font: LyricsFont) -> Option<&'static str> {
        match font {
            LyricsFont::Default => self.default,
            LyricsFont::SystemSans => self.system_sans,
            LyricsFont::Serif => self.serif,
        }
    }
}

pub(in crate::ui) fn install(cx: &mut App, appearance: Appearance) {
    if cx.try_global::<AvailableLyricsFonts>().is_none() {
        cx.set_global(AvailableLyricsFonts::default());
    }
    cx.set_global(ActiveAppearance(appearance));
}

pub(in crate::ui) fn appearance(cx: &App) -> Appearance {
    cx.try_global::<ActiveAppearance>()
        .map_or_else(Appearance::default, |active| active.0)
}

pub(in crate::ui) fn palette(cx: &App) -> GlassPalette {
    appearance(cx).palette
}

pub(in crate::ui) fn visual(cx: &App) -> VisualSettings {
    appearance(cx).visual
}

pub(in crate::ui) fn lyrics_typography(cx: &App) -> LyricsTypography {
    appearance(cx).lyrics
}

pub(in crate::ui) fn lyrics_font_family(cx: &App, font: LyricsFont) -> Option<&'static str> {
    cx.try_global::<AvailableLyricsFonts>()?
        .0
        .get_or_init(|| LyricsFontFamilies::detect(cx))
        .family(font)
}

pub(in crate::ui) fn lyrics_font(cx: &App) -> Option<&'static str> {
    let font = lyrics_typography(cx).font;
    if font == LyricsFont::Default {
        None
    } else {
        lyrics_font_family(cx, font)
    }
}

pub(in crate::ui) fn set_lyrics_typography(cx: &mut App, typography: LyricsTypography) {
    let mut appearance = appearance(cx);
    appearance.lyrics = typography;
    cx.set_global(ActiveAppearance(appearance));
}

pub(in crate::ui) fn set_palette(cx: &mut App, palette: GlassPalette) {
    let mut appearance = appearance(cx);
    appearance.palette = palette;
    cx.set_global(ActiveAppearance(appearance));
}

pub(in crate::ui) fn set_visual(cx: &mut App, visual: VisualSettings) {
    let mut appearance = appearance(cx);
    appearance.visual = visual;
    cx.set_global(ActiveAppearance(appearance));
}
