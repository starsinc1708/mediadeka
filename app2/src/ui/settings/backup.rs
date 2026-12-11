use std::{fs, future::Future, path::Path, path::PathBuf, sync::Arc};

#[cfg(all(windows, feature = "capture"))]
use std::cell::RefCell;

use gpui::{
    App, Context, Div, PathPromptOptions, RenderOnce, SharedString, Task, WeakEntity, Window, div,
    prelude::*, px, rgb,
};
#[cfg(all(windows, feature = "capture"))]
use gpui::{Bounds, Pixels, canvas};
use guise::{Button, Chip, Size, Variant, theme};
#[cfg(all(windows, feature = "capture"))]
use serde_json::{Value, json};

#[cfg(all(windows, feature = "capture"))]
use crate::ui::MainView;
use crate::{
    localization::active,
    runtime,
    storage::{
        BACKUP_FORMAT, BackupPreview, BackupSectionPreview, BackupWarning, ImportPolicy, Store,
    },
    ui::{
        components::{glass_control::Material, heading},
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{ERROR, radius, space, text},
        music::status,
        theme::SETTINGS_ERROR_BACKGROUND,
    },
};

const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const EXPORT_ORDER: isize = 1_151;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
enum Progress {
    #[default]
    Idle,
    Exporting,
    Reading,
    Importing,
}

impl Progress {
    fn label(self) -> Option<&'static str> {
        match self {
            Self::Idle => None,
            Self::Exporting => Some(crate::tr!("settings.backup.exporting")),
            Self::Reading => Some(crate::tr!("settings.backup.reading")),
            Self::Importing => Some(crate::tr!("settings.backup.importing")),
        }
    }
}

#[derive(Default)]
struct Operation {
    progress: Progress,
    task: Option<Task<()>>,
    error: Option<String>,
    outcome: Option<String>,
    preview: Option<BackupPreview>,
    archive: Option<Arc<Vec<u8>>>,
    replace: bool,
    confirm: bool,
}

impl Operation {
    fn busy(&self) -> bool {
        self.task.is_some()
    }

    fn finish(&mut self) {
        self.task = None;
        self.progress = Progress::Idle;
    }

    fn reset(&mut self) {
        self.error = None;
        self.outcome = None;
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let directory = std::env::home_dir().unwrap_or_default();
        let name = format!("{BACKUP_FORMAT}.mediadeka-backup");
        let prompt = cx.prompt_for_new_path(&directory, Some(&name));
        self.reset();
        self.progress = Progress::Exporting;
        self.task = Some(cx.spawn(async move |operation, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(path))) => save(&path).await,
                Ok(Ok(None)) => Ok(None),
                _ => Err(crate::tr!("settings.backup.dialog-failed").to_owned()),
            };
            let _ = operation.update(cx, |operation, cx| {
                operation.finish();
                match result {
                    Ok(outcome) => operation.outcome = outcome,
                    Err(error) => operation.error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::tr!("settings.backup.choose-prompt").into()),
        });
        self.load(
            async move {
                match prompt.await {
                    Ok(Ok(Some(mut paths))) if !paths.is_empty() => Ok(Some(paths.swap_remove(0))),
                    Ok(Ok(_)) => Ok(None),
                    _ => Err(crate::tr!("settings.backup.dialog-failed").to_owned()),
                }
            },
            cx,
        );
    }

    fn load(
        &mut self,
        source: impl Future<Output = Result<Option<PathBuf>, String>> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.reset();
        self.confirm = false;
        self.progress = Progress::Reading;
        self.task = Some(cx.spawn(async move |operation, cx| {
            let result = match source.await {
                Ok(Some(path)) => read(path).await,
                Ok(None) => Ok(None),
                Err(error) => Err(error),
            };
            let _ = operation.update(cx, |operation, cx| {
                operation.finish();
                match result {
                    Ok(Some((archive, preview))) => {
                        operation.select_archive(archive, preview);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        operation.archive = None;
                        operation.preview = None;
                        operation.error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select_archive(&mut self, archive: Arc<Vec<u8>>, preview: BackupPreview) {
        self.replace = false;
        self.confirm = false;
        self.archive = Some(archive);
        self.preview = Some(preview);
    }

    fn set_replace(&mut self, replace: bool, cx: &mut Context<Self>) {
        if self.busy() || self.replace == replace {
            return;
        }
        self.replace = replace;
        self.confirm = false;
        let Some(archive) = self.archive.clone() else {
            cx.notify();
            return;
        };
        self.reset();
        self.progress = Progress::Reading;
        self.task = Some(cx.spawn(async move |operation, cx| {
            let result = preview(archive, replace).await;
            let _ = operation.update(cx, |operation, cx| {
                operation.finish();
                match result {
                    Ok(preview) => operation.preview = Some(preview),
                    Err(error) => {
                        operation.preview = None;
                        operation.error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.preview.is_none() {
            return;
        }
        let Some(bytes) = self.archive.clone() else {
            return;
        };
        if self.replace && !self.confirm {
            self.confirm = true;
            cx.notify();
            return;
        }
        let replace = self.replace;
        self.reset();
        self.confirm = false;
        self.progress = Progress::Importing;
        self.task = Some(cx.spawn(async move |operation, cx| {
            let result = runtime::database()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    store
                        .import_profile_backup(&bytes, policy(replace))
                        .map_err(|error| error.to_string())
                })
                .await;
            let _ = operation.update(cx, |operation, cx| {
                operation.finish();
                match result {
                    Ok(report) => {
                        operation.archive = None;
                        operation.preview = None;
                        operation.outcome = Some(crate::trf!(
                            "settings.backup.imported",
                            inserted = inserted(&report)
                        ));
                    }
                    Err(error) => operation.error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

#[derive(IntoElement)]
pub(super) struct Section {
    pub(super) interactive: bool,
    pub(super) glass: Material,
}

impl RenderOnce for Section {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let operation =
            window.use_keyed_state("settings-backup-operation", cx, |_, _| Operation::default());
        let handle = operation.downgrade();
        #[cfg(all(windows, feature = "capture"))]
        CAPTURE.with(|slot| *slot.borrow_mut() = Some(handle.clone()));
        let state = operation.read(cx);
        let busy = state.busy();
        let interactive = self.interactive && !busy;
        let progress = state.progress.label();
        let error = state.error.clone();
        let outcome = state.outcome.clone();
        let preview = state.preview.clone();
        let palette = theme(cx);
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::SM))
            .child(
                action(
                    self.glass,
                    "settings-backup-export",
                    crate::tr!("settings.backup.export"),
                    EXPORT_ORDER,
                )
                .disabled(!interactive)
                .on_click({
                    let handle = handle.clone();
                    move |_, _, cx| {
                        let _ = handle.update(cx, Operation::export);
                    }
                }),
            )
            .child(
                action(
                    self.glass,
                    "settings-backup-choose",
                    crate::tr!("settings.backup.choose"),
                    EXPORT_ORDER + 1,
                )
                .disabled(!interactive)
                .on_click({
                    let handle = handle.clone();
                    move |_, _, cx| {
                        let _ = handle.update(cx, Operation::choose);
                    }
                }),
            )
            .when_some(progress, |row, label| {
                row.child(status("settings-backup-progress", label))
            });
        if preview.is_some() {
            actions = actions.child(
                action(
                    self.glass,
                    "settings-backup-forget",
                    crate::tr!("settings.backup.forget"),
                    EXPORT_ORDER + 2,
                )
                .disabled(!interactive)
                .on_click({
                    let handle = handle.clone();
                    move |_, _, cx| {
                        let _ = handle.update(cx, |operation, cx| {
                            operation.archive = None;
                            operation.preview = None;
                            operation.confirm = false;
                            cx.notify();
                        });
                    }
                }),
            );
        }
        div()
            .id("settings-backup-section")
            .accessibility_id("settings-backup-section")
            .relative()
            .flex()
            .flex_col()
            .gap(px(space::SM))
            .when(cfg!(all(windows, feature = "capture")), |body| {
                body.child(capture_bounds())
            })
            .child(
                div()
                    .text_size(px(text::METADATA))
                    .text_color(palette.dimmed())
                    .child(crate::tr!("settings.backup.description")),
            )
            .child(actions)
            .when_some(outcome, |body, text| {
                body.child(status("settings-backup-outcome", text))
            })
            .when_some(error, |body, text| {
                body.child(
                    div()
                        .id("settings-backup-error")
                        .accessibility_id("settings-backup-error")
                        .role(gpui::Role::Alert)
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(px(radius::CONTROL))
                        .bg(rgb(SETTINGS_ERROR_BACKGROUND))
                        .border_1()
                        .text_color(rgb(ERROR))
                        .text_size(px(text::METADATA))
                        .child(text),
                )
            })
            .children(preview.map(|preview| self.report(&preview, state, handle, cx)))
    }
}

impl Section {
    fn report(
        &self,
        preview: &BackupPreview,
        operation: &Operation,
        handle: WeakEntity<Operation>,
        cx: &App,
    ) -> Div {
        let replace = operation.replace;
        let confirm = operation.confirm;
        let has_archive = operation.archive.is_some();
        let interactive = self.interactive && !operation.busy();
        let palette = theme(cx);
        let version = preview.app_version.clone();
        let schema = active().integer(preview.schema_version as u64);
        let mut body = div()
            .border_t_1()
            .border_color(palette.border())
            .pt(px(space::SM))
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::SM))
                    .items_center()
                    .text_size(px(text::METADATA))
                    .child(heading(crate::tr!("settings.backup.report"), 15.))
                    .child(crate::trf!("settings.backup.version", version, schema)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(preview.sections.iter().map(section_row)),
            );
        if !preview.warnings.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(preview.warnings.iter().map(warning_row)),
            );
        }
        let merge = self.policy_chip(
            "settings-backup-merge",
            crate::tr!("settings.backup.merge"),
            !replace,
            interactive,
            handle.clone(),
            false,
        );
        let replace_chip = self.policy_chip(
            "settings-backup-replace",
            crate::tr!("settings.backup.replace"),
            replace,
            interactive,
            handle.clone(),
            true,
        );
        body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::SM))
                .child(
                    div()
                        .text_size(px(text::METADATA))
                        .child(crate::tr!("settings.backup.policy")),
                )
                .child(merge)
                .when(
                    !preview
                        .warnings
                        .iter()
                        .any(|warning| matches!(warning, BackupWarning::OmittedSections { .. })),
                    |row| row.child(replace_chip),
                )
                .child(
                    div()
                        .text_size(px(text::CAPTION))
                        .text_color(palette.dimmed())
                        .child(if replace {
                            crate::tr!("settings.backup.replace-hint")
                        } else {
                            crate::tr!("settings.backup.merge-hint")
                        }),
                ),
        )
        .when(confirm, |block| {
            block
                .child(
                    div()
                        .text_size(px(text::METADATA))
                        .text_color(rgb(ERROR))
                        .child(crate::tr!("settings.backup.confirm-replace")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::SM))
                        .child(
                            action(
                                self.glass,
                                "settings-backup-cancel",
                                crate::tr!("settings.backup.cancel"),
                                EXPORT_ORDER + 3,
                            )
                            .on_click({
                                let handle = handle.clone();
                                move |_, _, cx| {
                                    let _ = handle.update(cx, |operation, cx| {
                                        operation.confirm = false;
                                        cx.notify();
                                    });
                                }
                            }),
                        )
                        .child(
                            action(
                                self.glass,
                                "settings-backup-confirm",
                                crate::tr!("settings.backup.replace-action"),
                                EXPORT_ORDER + 4,
                            )
                            .on_click({
                                let handle = handle.clone();
                                move |_, _, cx| {
                                    let _ = handle.update(cx, Operation::import);
                                }
                            }),
                        ),
                )
        })
        .when(!confirm, |block| {
            block.child(
                action(
                    self.glass,
                    "settings-backup-import",
                    if replace {
                        crate::tr!("settings.backup.import-replace")
                    } else {
                        crate::tr!("settings.backup.import")
                    },
                    EXPORT_ORDER + 3,
                )
                .disabled(!interactive || !has_archive)
                .on_click(move |_, _, cx| {
                    let _ = handle.update(cx, Operation::import);
                }),
            )
        })
    }

    fn policy_chip(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        interactive: bool,
        handle: WeakEntity<Operation>,
        replace: bool,
    ) -> Chip {
        Chip::new(id, label)
            .checked(checked)
            .size(Size::Xs)
            .tab_order(EXPORT_ORDER + 5)
            .when(interactive, |chip| {
                chip.on_change(move |_, _, cx| {
                    let _ = handle.update(cx, |operation, cx| operation.set_replace(replace, cx));
                })
            })
    }
}

#[cfg(all(windows, feature = "capture"))]
thread_local! {
    static CAPTURE: RefCell<Option<WeakEntity<Operation>>> = const { RefCell::new(None) };
    static PANEL: RefCell<Option<Bounds<Pixels>>> = const { RefCell::new(None) };
}

fn capture_bounds() -> impl IntoElement {
    #[cfg(all(windows, feature = "capture"))]
    {
        canvas(
            |bounds, _, _| PANEL.with(|slot| *slot.borrow_mut() = Some(bounds)),
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }
    #[cfg(not(all(windows, feature = "capture")))]
    {
        div()
    }
}

#[cfg(all(windows, feature = "capture"))]
impl MainView {
    pub fn export_backup_for_capture(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        Self::backup_operation_for_capture(cx, |operation, cx| {
            if operation.busy() {
                return;
            }
            operation.reset();
            operation.progress = Progress::Exporting;
            operation.task = Some(cx.spawn(async move |operation, cx| {
                let result = save(&path).await;
                let _ = operation.update(cx, |operation, cx| {
                    operation.finish();
                    match result {
                        Ok(outcome) => operation.outcome = outcome,
                        Err(error) => operation.error = Some(error),
                    }
                    cx.notify();
                });
            }));
            cx.notify();
        });
    }

    pub fn open_backup_for_capture(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        Self::backup_operation_for_capture(cx, |operation, cx| {
            operation.load(async move { Ok(Some(path)) }, cx);
        });
    }

    pub fn set_backup_replace_for_capture(&mut self, replace: bool, cx: &mut Context<Self>) {
        Self::backup_operation_for_capture(cx, |operation, cx| {
            operation.set_replace(replace, cx);
        });
    }

    pub fn import_backup_for_capture(&mut self, cx: &mut Context<Self>) {
        Self::backup_operation_for_capture(cx, |operation, cx| operation.import(cx));
    }

    pub fn cancel_backup_for_capture(&mut self, cx: &mut Context<Self>) {
        Self::backup_operation_for_capture(cx, |operation, _| {
            operation.confirm = false;
        });
    }

    pub fn backup_state_for_capture(&self, cx: &App) -> Value {
        let operation = CAPTURE
            .with(|slot| slot.borrow().clone())
            .and_then(|handle| handle.upgrade())
            .map(|operation| operation.read(cx).state());
        json!({
            "operation": operation,
            "panel": PANEL.with(|slot| slot.borrow().map(|bounds| json!({
                "left": f32::from(bounds.origin.x),
                "top": f32::from(bounds.origin.y),
                "width": f32::from(bounds.size.width),
                "height": f32::from(bounds.size.height),
            }))),
        })
    }

    fn backup_operation_for_capture(
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Operation, &mut Context<Operation>),
    ) {
        let Some(operation) = CAPTURE.with(|slot| slot.borrow().clone()) else {
            return;
        };
        if let Some(operation) = operation.upgrade() {
            operation.update(cx, run);
            cx.notify();
        }
    }
}

#[cfg(all(windows, feature = "capture"))]
impl Operation {
    fn state(&self) -> Value {
        json!({
            "busy": self.busy(),
            "progress": self.progress.label(),
            "error": self.error.clone(),
            "outcome": self.outcome.clone(),
            "replace": self.replace,
            "confirm": self.confirm,
            "archive": self.archive.is_some(),
            "preview": self.preview.as_ref().map(|preview| json!({
                "format_version": preview.format_version,
                "schema_version": preview.schema_version,
                "app_version": preview.app_version,
                "incoming": preview.incoming(),
                "duplicates": preview.duplicates(),
                "conflicts": preview.conflicts(),
                "skipped": preview.skipped(),
                "sections": preview.sections.iter().map(|section| json!({
                    "name": section.name,
                    "incoming": section.incoming,
                    "duplicates": section.duplicates,
                    "conflicts": section.conflicts,
                    "skipped": section.skipped,
                })).collect::<Vec<_>>(),
                "warnings": &preview.warnings,
            })),
        })
    }
}

fn action(glass: Material, id: &'static str, label: &'static str, order: isize) -> Button {
    ControlVariant::SecondaryButton
        .text_button(Button::new(id, label).variant(Variant::Default), glass)
        .tab_order(order)
}

async fn save(path: &Path) -> Result<Option<String>, String> {
    let path = path.to_owned();
    let name = file_name(&path);
    runtime::database()
        .spawn(move || {
            let store = Store::open_default().map_err(|error| error.to_string())?;
            store
                .save_profile_backup(&path)
                .map_err(|error| error.to_string())
        })
        .await
        .map(|_| Some(crate::trf!("settings.backup.exported", name)))
}

async fn read(path: PathBuf) -> Result<Option<(Arc<Vec<u8>>, BackupPreview)>, String> {
    let (bytes, preview) = runtime::database()
        .spawn(move || -> Result<(Vec<u8>, BackupPreview), String> {
            let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
            if metadata.len() > MAX_ARCHIVE_BYTES {
                return Err(crate::tr!("backup.too-large").to_owned());
            }
            let bytes = fs::read(&path).map_err(|error| error.to_string())?;
            let store = Store::open_default().map_err(|error| error.to_string())?;
            let preview = store
                .preview_profile_backup(&bytes)
                .map_err(|error| error.to_string())?;
            Ok((bytes, preview))
        })
        .await?;
    Ok(Some((Arc::new(bytes), preview)))
}

async fn preview(bytes: Arc<Vec<u8>>, replace: bool) -> Result<BackupPreview, String> {
    runtime::database()
        .spawn(move || {
            let store = Store::open_default().map_err(|error| error.to_string())?;
            store
                .preview_profile_backup_with(&bytes, policy(replace))
                .map_err(|error| error.to_string())
        })
        .await
}

fn policy(replace: bool) -> ImportPolicy {
    if replace {
        ImportPolicy::Replace
    } else {
        ImportPolicy::Merge
    }
}

fn inserted(report: &crate::storage::ImportReport) -> String {
    let total: u64 = report.sections.iter().map(|section| section.inserted).sum();
    active().integer(total)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned()
}

fn section_row(section: &BackupSectionPreview) -> Div {
    div()
        .flex()
        .flex_wrap()
        .justify_between()
        .gap(px(space::SM))
        .text_size(px(text::METADATA))
        .child(div().child(section_label(section.name)))
        .child(crate::trf!(
            "settings.backup.counts",
            incoming = active().integer(section.incoming),
            duplicates = active().integer(section.duplicates),
            conflicts = active().integer(section.conflicts),
            skipped = active().integer(section.skipped)
        ))
}

fn warning_row(warning: &BackupWarning) -> Div {
    div()
        .text_size(px(text::METADATA))
        .text_color(rgb(ERROR))
        .child(warning_label(warning))
}

fn warning_label(warning: &BackupWarning) -> String {
    match warning {
        BackupWarning::SchemaBehind { backup, current } => {
            crate::trf!("settings.backup.warning-schema", backup, current)
        }
        BackupWarning::MissingLocalFiles(count) => {
            crate::trf!("settings.backup.warning-missing-files", count)
        }
        BackupWarning::UnverifiedLocalPaths(count) => {
            crate::trf!("settings.backup.warning-unverified-paths", count)
        }
        BackupWarning::ConnectedAccountsAffected(count) => {
            crate::trf!("settings.backup.warning-accounts", count)
        }
        BackupWarning::OmittedSections { sections } => crate::trf!(
            "settings.backup.warning-omitted",
            sections = sections
                .iter()
                .map(|name| section_label(name).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn section_label(name: &str) -> SharedString {
    match name {
        "settings" => crate::tr!("settings.backup.section.settings"),
        "playlists" => crate::tr!("settings.backup.section.playlists"),
        "likes" => crate::tr!("settings.backup.section.likes"),
        "pins" => crate::tr!("settings.backup.section.pins"),
        "listening-history" => crate::tr!("settings.backup.section.listening-history"),
        "video-history" => crate::tr!("settings.backup.section.video-history"),
        "smart-playlists" => crate::tr!("settings.backup.section.smart-playlists"),
        "space" => crate::tr!("settings.backup.section.space"),
        "recommendations" => crate::tr!("settings.backup.section.recommendations"),
        other => return other.to_owned().into(),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_new_complete_copy_does_not_reuse_replace_or_its_confirmation() {
        let mut operation = Operation {
            replace: true,
            confirm: true,
            ..Default::default()
        };
        let preview = BackupPreview {
            format_version: 2,
            schema_version: 1,
            created_at_ms: 0,
            app_version: "test".into(),
            sections: Vec::new(),
            warnings: Vec::new(),
        };
        operation.select_archive(Arc::new(vec![1]), preview);
        assert!(operation.preview.is_some());
        assert!(!operation.replace);
        assert!(!operation.confirm);
    }

    #[test]
    fn section_names_translate_and_fall_through() {
        assert_eq!(
            section_label("playlists"),
            crate::tr!("settings.backup.section.playlists")
        );
        assert_eq!(section_label("unknown-section"), "unknown-section");
    }

    #[test]
    fn warning_labels_keep_their_numbers() {
        let label = warning_label(&BackupWarning::MissingLocalFiles(3));
        assert!(label.contains('3'), "{label}");
        let label = warning_label(&BackupWarning::ConnectedAccountsAffected(7));
        assert!(label.contains('7'), "{label}");
    }
}
