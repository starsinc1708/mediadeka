use std::{collections::BTreeSet, sync::Arc};

use gpui::Context;

use crate::{
    acquisition::{self, Preview, TorrentSearchHit},
    runtime,
    ui::MainView,
};

use super::{PAGE, Tone, profile};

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
        let epoch = pane.search_epoch;
        pane.clear_preview();
        pane.notice = None;
        pane.pending_hit = true;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let candidate = hit.clone();
            let result = runtime::disk()
                .spawn(move || acquisition::preview_search_hit(&profile()?, &candidate))
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                if pane.search_epoch == epoch {
                    pane.pending_hit = false;
                    match result {
                        Ok(preview) => {
                            if let Some((source, file_indices)) = selected_files(&preview, &hit) {
                                pane.reset_selection(source);
                                pane.preview_pin = Some(hit.catalog_pin.clone());
                                pane.preview = Some(Arc::new(preview));
                                pane.selected = file_indices;
                                pane.selected_hit = Some(hit);
                                pane.selection_jump = true;
                            } else {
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
