//! The appearance active in this process.

use std::{cell::OnceCell, collections::VecDeque, mem::discriminant};

use gpui::{App, Context, Global, Task};

use crate::{
    appearance::{Appearance, GlassPalette, LyricsFont, LyricsTypography, TrackColumn},
    storage::{LocalChange, LocalChangeReceipt, LocalChangeState, Store, StoreError},
    visual::VisualSettings,
};

#[derive(Default)]
pub(super) struct Writes {
    pending: VecDeque<LocalChange>,
    writer: Option<Task<()>>,
    failed: VecDeque<(LocalChange, String)>,
    deferred: VecDeque<(LocalChange, LocalChangeReceipt)>,
    pub(super) changed_density: bool,
    pub(super) changed_columns: bool,
}

impl Writes {
    pub(super) fn is_saving(&self) -> bool {
        self.writer.is_some()
    }

    pub(super) fn has_failed(&self) -> bool {
        !self.failed.is_empty()
    }

    pub(super) fn has_deferred(&self) -> bool {
        !self.deferred.is_empty()
    }

    fn enqueue(&mut self, change: LocalChange) {
        self.pending
            .retain(|pending| discriminant(pending) != discriminant(&change));
        self.pending.push_back(change);
    }

    pub(super) fn save_error(&self, lyrics: bool) -> Option<&str> {
        self.failed
            .iter()
            .rev()
            .find(|(change, _)| matches!(change, LocalChange::LyricsTypography(_)) == lyrics)
            .map(|(_, error)| error.as_str())
    }

    fn has_newer_write(&self, change: &LocalChange) -> bool {
        self.pending
            .iter()
            .chain(self.deferred.iter().map(|(pending, _)| pending))
            .any(|pending| discriminant(pending) == discriminant(change))
    }

    fn keep_failed(&mut self, change: LocalChange, error: String) -> bool {
        self.clear_failed(&change);
        if self.has_newer_write(&change) {
            return false;
        }
        self.failed.push_back((change, error));
        true
    }

    fn clear_failed(&mut self, change: &LocalChange) {
        self.failed
            .retain(|(failed, _)| discriminant(failed) != discriminant(change));
    }

    fn requeue_failed(&mut self) {
        let failed = std::mem::take(&mut self.failed);
        for (change, _) in failed {
            if !self.has_newer_write(&change) {
                self.pending.push_back(change);
            }
        }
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
        self.settings_saved = false;
        let writes = &mut self.appearance_writes;
        writes.clear_failed(&change);
        writes.changed_density |= matches!(change, LocalChange::TrackDensity(_));
        writes.changed_columns |= matches!(change, LocalChange::TrackColumns(_));
        writes.enqueue(change);
        if writes.writer.is_some() {
            return;
        }
        self.start_appearance_writer(VecDeque::new(), cx);
    }

    fn start_appearance_writer(
        &mut self,
        mut resume: VecDeque<(LocalChange, LocalChangeReceipt)>,
        cx: &mut Context<Self>,
    ) {
        let writes = &mut self.appearance_writes;
        if writes.writer.is_some() || (resume.is_empty() && writes.pending.is_empty()) {
            return;
        }
        writes.writer = Some(cx.spawn(async move |view, cx| {
            loop {
                let (change, receipt) = if let Some((change, receipt)) = resume.pop_front() {
                    (change, Some(receipt))
                } else {
                    let Ok(Some(change)) =
                        view.update(cx, |view, _| view.appearance_writes.pending.pop_front())
                    else {
                        break;
                    };
                    (change, None)
                };
                let lyrics = matches!(change, LocalChange::LyricsTypography(_));
                let retry = change.clone();
                let result = crate::runtime::database()
                    .spawn(move || write_appearance_change(change, receipt))
                    .await;
                match result {
                    Ok(LocalChangeState::Applied) => {
                        let _ = view.update(cx, |view, cx| {
                            view.appearance_writes.clear_failed(&retry);
                            view.settings_saved = true;
                            cx.notify();
                        });
                    }
                    Ok(LocalChangeState::Pending(receipt)) => {
                        let _ = view.update(cx, |view, _| {
                            view.appearance_writes.deferred.push_back((retry, receipt));
                        });
                    }
                    Err(error) => {
                        let _ = view.update(cx, |view, cx| {
                            let error = if lyrics {
                                crate::trf!("settings.lyrics.save-error", error)
                            } else {
                                crate::trf!("settings.palette.save-error", error)
                            };
                            eprintln!("{error}");
                            if view.appearance_writes.keep_failed(retry, error.clone()) {
                                view.player
                                    .update(cx, |player, cx| player.show_notice(error, cx));
                                cx.notify();
                            }
                        });
                    }
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.appearance_writes.writer = None;
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
    }

    pub(in crate::ui) fn retry_appearance_save(&mut self, cx: &mut Context<Self>) {
        let writes = &mut self.appearance_writes;
        if writes.writer.is_some() {
            return;
        }
        writes.requeue_failed();
        let resume = std::mem::take(&mut writes.deferred);
        self.start_appearance_writer(resume, cx);
        cx.notify();
    }
}

fn write_appearance_change(
    change: LocalChange,
    receipt: Option<LocalChangeReceipt>,
) -> Result<LocalChangeState, StoreError> {
    let store = match Store::open_default() {
        Ok(store) => store,
        Err(error) => {
            return match receipt {
                Some(receipt) => Ok(LocalChangeState::Pending(receipt)),
                None => Err(error),
            };
        }
    };
    match receipt {
        Some(receipt) => store.resume_local_change(receipt),
        None => store.write_local_change(change),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::{TrackColumn, TrackColumnVisibility, TrackDensity};

    fn visibility() -> TrackColumnVisibility {
        TrackColumnVisibility::default().toggle(TrackColumn::Album)
    }

    fn database(directory: &std::path::Path) -> rusqlite::Connection {
        rusqlite::Connection::open(directory.join("mediadeka.sqlite3")).unwrap()
    }

    fn apply(store: &Store, writes: &mut Writes) {
        while let Some(change) = writes.pending.pop_front() {
            store.write_local_change(change).unwrap();
        }
    }

    #[test]
    fn rapid_changes_keep_the_last_value_after_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let mut writes = Writes::default();
        writes.enqueue(LocalChange::TrackDensity(TrackDensity::Comfortable));
        writes.enqueue(LocalChange::TrackColumns(visibility().hidden_columns()));
        writes.enqueue(LocalChange::TrackDensity(TrackDensity::Compact));
        apply(&store, &mut writes);
        assert_eq!(
            Store::open(directory.path())
                .unwrap()
                .track_display()
                .unwrap(),
            (TrackDensity::Compact, visibility())
        );
    }

    #[test]
    fn a_failed_change_survives_for_retry() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        database(directory.path())
            .execute_batch(
                "CREATE TRIGGER reject_density BEFORE INSERT ON track_density
                 BEGIN SELECT RAISE(ABORT, 'reject density'); END;",
            )
            .unwrap();
        let mut writes = Writes::default();
        let change = LocalChange::TrackDensity(TrackDensity::Comfortable);
        assert!(store.write_local_change(change.clone()).is_err());
        writes.keep_failed(change, "rejected".into());
        assert!(writes.has_failed());
        database(directory.path())
            .execute_batch("DROP TRIGGER reject_density")
            .unwrap();
        writes.requeue_failed();
        apply(&store, &mut writes);
        assert_eq!(
            Store::open(directory.path())
                .unwrap()
                .track_display()
                .unwrap(),
            (TrackDensity::Comfortable, TrackColumnVisibility::default())
        );
    }

    #[test]
    fn retry_recovers_each_failed_preference_without_replacing_a_newer_edit() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        database(directory.path())
            .execute_batch(
                "CREATE TRIGGER reject_palette BEFORE INSERT ON appearance
                 BEGIN SELECT RAISE(ABORT, 'reject palette'); END;
                 CREATE TRIGGER reject_density BEFORE INSERT ON track_density
                 BEGIN SELECT RAISE(ABORT, 'reject density'); END;",
            )
            .unwrap();
        let mut writes = Writes::default();
        for change in [
            LocalChange::TrackDensity(TrackDensity::Comfortable),
            LocalChange::Palette(GlassPalette::Solar),
        ] {
            assert!(store.write_local_change(change.clone()).is_err());
            assert!(writes.keep_failed(change, "rejected".into()));
        }
        assert_eq!(writes.save_error(false), Some("rejected"));
        writes.enqueue(LocalChange::TrackColumns(visibility().hidden_columns()));
        database(directory.path())
            .execute_batch("DROP TRIGGER reject_palette; DROP TRIGGER reject_density;")
            .unwrap();
        writes.requeue_failed();
        apply(&store, &mut writes);
        let reopened = Store::open(directory.path()).unwrap();
        assert_eq!(
            reopened.appearance().unwrap().unwrap().palette,
            GlassPalette::Solar
        );
        assert_eq!(
            reopened.track_display().unwrap(),
            (TrackDensity::Comfortable, visibility())
        );

        writes.enqueue(LocalChange::TrackDensity(TrackDensity::Compact));
        assert!(!writes.keep_failed(
            LocalChange::TrackDensity(TrackDensity::Comfortable),
            "old failure".into()
        ));
        writes.requeue_failed();
        apply(&reopened, &mut writes);
        let reopened = Store::open(directory.path()).unwrap();
        assert_eq!(
            reopened.track_display().unwrap(),
            (TrackDensity::Compact, visibility())
        );
    }
}
