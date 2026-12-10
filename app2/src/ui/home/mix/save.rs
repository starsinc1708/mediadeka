use std::{path::PathBuf, sync::atomic::AtomicBool};

use gpui::{Context, Div, Role, Stateful, Task, div, prelude::*, px};
use guise::{Button, Size};

use crate::{
    music::recommendations::Mode,
    playback::QueueEntry,
    storage::{Store, StoreError},
    ui::{
        MainView,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
        theme::secondary,
        workspace::Target,
    },
};

use super::super::HomeSpace;

#[derive(Default)]
pub(super) struct SaveUi {
    candidate: Option<Candidate>,
    pending: Option<Task<()>>,
    result: Option<(u64, Result<Receipt, String>)>,
}

struct Candidate {
    revision: u64,
    space: HomeSpace,
    name: String,
    files: Vec<PathBuf>,
}

struct Receipt {
    id: i64,
    name: String,
    actual: Option<usize>,
    expected: usize,
}

impl SaveUi {
    pub(super) fn saving(&self) -> bool {
        self.pending.is_some()
    }

    fn candidate_in(&self, revision: u64, space: &HomeSpace) -> Option<&Candidate> {
        self.candidate
            .as_ref()
            .filter(|item| item.revision == revision && &item.space == space)
    }

    pub(super) fn name_candidate(&mut self, revision: u64, name: &str) {
        if let Some(item) = self
            .candidate
            .as_mut()
            .filter(|item| item.revision == revision)
        {
            item.name = name.to_owned();
        }
    }

    pub(super) fn set_candidate(
        &mut self,
        revision: u64,
        space: HomeSpace,
        mode: Option<Mode>,
        entries: &[QueueEntry],
    ) {
        self.candidate = mode
            .filter(|_| space.is_local() || space.is_all())
            .and_then(|mode| {
                let files: Vec<_> = entries
                    .iter()
                    .map(|entry| entry.library_file().map(PathBuf::from))
                    .collect::<Option<_>>()?;
                if files.is_empty() {
                    return None;
                }
                let name = match mode {
                    Mode::Familiar => crate::tr!("home.mix-saved-name-familiar"),
                    Mode::Discoveries => crate::tr!("home.mix-saved-name-discoveries"),
                }
                .to_owned();
                Some(Candidate {
                    revision,
                    space,
                    name,
                    files,
                })
            });
    }
}

impl MainView {
    pub(in crate::ui::home) fn home_save_mix(&self, cx: &Context<Self>) -> Option<Div> {
        let save = &self.home.mix.save;
        let revision = self.player.read(cx).queue_replacement_revision();
        let candidate = save.candidate_in(revision, &self.home.space)?;
        let result = save
            .result
            .as_ref()
            .filter(|(revision, _)| *revision == candidate.revision)
            .map(|(_, result)| result);
        let glass = self.glass_controls(cx);
        let pending = save.saving();
        let body = div().flex().flex_wrap().items_center().gap(px(space::SM));
        if let Some(Ok(receipt)) = result {
            let target = Target::local(receipt.id, receipt.name.clone());
            let message = match receipt.actual {
                Some(actual) if actual < receipt.expected => crate::trf!(
                    "home.mix-saved-partial",
                    count = actual,
                    total = receipt.expected
                ),
                _ => crate::tr!("home.mix-saved").to_owned(),
            };
            return Some(
                body.child(status(message)).child(
                    ControlVariant::TextAction
                        .text_button(
                            Button::new("home-open-saved-mix", crate::tr!("home.mix-open-saved"))
                                .size(Size::Xs)
                                .tab_order(42),
                            glass,
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.show_playlist(target.clone(), window, cx);
                        })),
                ),
            );
        }
        let label = if pending {
            crate::tr!("home.mix-saving")
        } else {
            crate::tr!("home.mix-save-local")
        };
        Some(
            body.child(
                ControlVariant::SecondaryButton
                    .text_button(
                        Button::new("home-save-mix", label)
                            .size(Size::Xs)
                            .tab_order(42)
                            .disabled(pending),
                        glass,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.save_home_mix(cx))),
            )
            .children(
                result
                    .and_then(|result| result.as_ref().err())
                    .cloned()
                    .map(status),
            ),
        )
    }

    fn save_home_mix(&mut self, cx: &mut Context<Self>) {
        let revision = self.player.read(cx).queue_replacement_revision();
        let save = &mut self.home.mix.save;
        if save.saving()
            || save
                .result
                .as_ref()
                .is_some_and(|(key, result)| *key == revision && result.is_ok())
        {
            return;
        }
        let Some(candidate) = save.candidate_in(revision, &self.home.space) else {
            return;
        };
        let files = candidate.files.clone();
        let name = candidate.name.clone();
        save.result = None;
        save.pending = Some(cx.spawn(async move |view, cx| {
            let result = crate::runtime::disk()
                .spawn(move || {
                    if !files.iter().all(|file| file.is_file()) {
                        return Err(StoreError::InvalidData);
                    }
                    let store = Store::open_default()?;
                    let id = store.import_local_playlist(
                        &name,
                        &files,
                        &AtomicBool::new(false),
                        |_| {},
                    )?;
                    let actual = store
                        .local_playlist(id)
                        .ok()
                        .flatten()
                        .map(|list| list.tracks.len());
                    Ok::<_, StoreError>(Receipt {
                        id,
                        name,
                        actual,
                        expected: files.len(),
                    })
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let save = &mut view.home.mix.save;
                save.pending = None;
                let saved = result.is_ok();
                save.result = Some((
                    revision,
                    result.map_err(|_| crate::tr!("home.mix-save-failed").into()),
                ));
                if saved {
                    view.refresh_local_playlists(cx);
                }
                view.finish_shutdown(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn status(message: String) -> Stateful<Div> {
    div()
        .id("home-mix-save-status")
        .accessibility_id("home-mix-save-status")
        .role(Role::Status)
        .aria_label(message.clone())
        .text_size(px(text::CAPTION))
        .text_color(secondary())
        .child(message)
}
