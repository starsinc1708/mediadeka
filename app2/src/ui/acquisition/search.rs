use std::{collections::BTreeSet, sync::Arc};

use gpui::Context;

use crate::{
    acquisition::{self, Preview, ReleaseAvailability, ReleasePicker, TorrentSearchHit},
    runtime,
    ui::MainView,
};

use super::{PAGE, SelectionScope, Tone, profile};

pub(super) struct PickerSummary {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) album: Option<String>,
    pub(super) edition: Option<String>,
    pub(super) year: Option<u16>,
    pub(super) availability: ReleaseAvailability,
}

pub(super) enum SearchState {
    Pending,
    Results(Vec<Arc<TorrentSearchHit>>),
    Failed(String),
}

fn selected_files(preview: &Preview, hit: &TorrentSearchHit) -> Option<(usize, BTreeSet<u32>)> {
    if preview.catalog_digest != hit.catalog_pin || hit.file_indices.is_empty() {
        return None;
    }
    let (source, entry) = preview
        .sources
        .iter()
        .enumerate()
        .find(|(_, source)| source.id == hit.source_id && source.allows_participation)?;
    let selection: BTreeSet<_> = hit.file_indices.iter().copied().collect();
    (selection.len() == hit.file_indices.len()
        && selection.len() == entry.files.len()
        && entry
            .files
            .iter()
            .all(|file| selection.contains(&file.index)))
    .then_some((source, selection))
}

impl super::AcquisitionUi {
    pub(super) fn show_search_picker(
        &mut self,
        picker: ReleasePicker,
        hit: Arc<TorrentSearchHit>,
    ) -> bool {
        let Some((source, file_indices)) = selected_files(&picker.preview, &hit) else {
            return false;
        };
        let ReleasePicker {
            preview,
            title,
            artist,
            album,
            edition,
            year,
            availability,
        } = picker;
        self.reset_selection(source);
        self.preview_pin = Some(hit.catalog_pin.clone());
        self.preview = Some(Arc::new(preview));
        self.selected =
            SelectionScope::for_request(self.request.as_ref()).default_selection(file_indices);
        self.selected_hit = Some(hit);
        self.picker_summary = Some(PickerSummary {
            title,
            artist,
            album,
            edition,
            year,
            availability,
        });
        self.selection_jump = true;
        true
    }
}

impl MainView {
    pub(super) fn start_original_search(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        let Some(request) = pane.request.as_ref() else {
            return;
        };
        let query = request.query();
        let epoch = pane.search_epoch.wrapping_add(1);
        pane.search_epoch = epoch;
        pane.search_page = 0;
        pane.search = Some(SearchState::Pending);
        pane.clear_preview();
        pane.notice = None;
        pane.pending_hit = false;
        pane.selection_jump = false;
        pane.search_task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || acquisition::search_authorized_torrents(&profile()?, &query))
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                if pane.search_epoch == epoch {
                    pane.search_task = None;
                    pane.search = Some(match result {
                        Ok(hits) => SearchState::Results(hits.into_iter().map(Arc::new).collect()),
                        Err(error) => SearchState::Failed(error),
                    });
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn choose_search_result(
        &mut self,
        hit: Arc<TorrentSearchHit>,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() {
            return;
        }
        let Some(SearchState::Results(hits)) = pane.search.as_ref() else {
            return;
        };
        if !hits.iter().any(|current| Arc::ptr_eq(current, &hit)) {
            return;
        }
        self.open_authorized_search_hit(hit, cx);
    }

    pub(super) fn open_authorized_search_hit(
        &mut self,
        hit: Arc<TorrentSearchHit>,
        cx: &mut Context<Self>,
    ) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() {
            return;
        }
        let epoch = pane.search_epoch;
        pane.clear_preview();
        pane.notice = None;
        pane.pending_hit = true;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let candidate = hit.clone();
            let result = runtime::disk()
                .spawn(move || acquisition::release_picker(&profile()?, &candidate))
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                if pane.search_epoch == epoch {
                    pane.pending_hit = false;
                    match result {
                        Ok(picker) => {
                            if !pane.show_search_picker(picker, hit) {
                                pane.notice = Some((
                                    crate::tr!("acq.search-expired-result").into(),
                                    Tone::Error,
                                ));
                            }
                        }
                        Err(error) => pane.notice = Some((error, Tone::Error)),
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn original_search_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        if let Some(SearchState::Results(hits)) = &pane.search {
            let last = hits.len().saturating_sub(1) / PAGE;
            pane.search_page = if next {
                (pane.search_page + 1).min(last)
            } else {
                pane.search_page.saturating_sub(1)
            };
            cx.notify();
        }
    }
}
