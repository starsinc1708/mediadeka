#[path = "acquisition/view.rs"]
mod view;

use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

use gpui::{AppContext as _, Context, Entity, PathPromptOptions, Task};
use guise::{Size, TextInput};

use crate::{
    acquisition::{self, Action, JobState, JobView, Preview},
    runtime,
    storage::Store,
    ui::MainView,
};

use super::presentation::{self, Tone};

const PAGE: usize = 8;

pub(in crate::ui) struct AcquisitionUi {
    pin: Entity<TextInput>,
    preview: Option<Arc<Preview>>,
    source: usize,
    selected: BTreeSet<u32>,
    consent: bool,
    jobs: Vec<JobView>,
    job_page: usize,
    file_page: usize,
    loaded: bool,
    notice: Option<(String, Tone)>,
    task: Option<Task<()>>,
    poll: Option<Task<()>>,
}

impl AcquisitionUi {
    pub(in crate::ui) fn new(cx: &mut Context<MainView>) -> Self {
        let pin = cx.new(|cx| {
            TextInput::new(cx)
                .id("acq-pin")
                .label(crate::tr!("acq.pin"))
                .accessible_name(crate::tr!("acq.pin"))
                .max_length(64)
                .size(Size::Sm)
                .tab_order(717)
        });
        Self {
            pin,
            preview: None,
            source: 0,
            selected: BTreeSet::new(),
            consent: false,
            jobs: Vec::new(),
            job_page: 0,
            file_page: 0,
            loaded: false,
            notice: None,
            task: None,
            poll: None,
        }
    }

    fn reset_selection(&mut self, source: usize) {
        self.source = source;
        self.file_page = 0;
        self.selected.clear();
        self.consent = false;
    }
}

fn profile() -> Result<PathBuf, String> {
    Store::profile_directory().map_err(|error| error.to_string())
}

impl MainView {
    pub(in crate::ui) fn acquisition_route(&mut self, visible: bool, cx: &mut Context<Self>) {
        if !visible {
            self.acquisition.poll = None;
            self.acquisition.preview = None;
            self.acquisition.reset_selection(0);
            self.acquisition
                .pin
                .update(cx, |input, cx| input.set_text("", cx));
            return;
        }
        if self.acquisition.poll.is_some() {
            return;
        }
        self.acquisition.poll = Some(cx.spawn(async move |view, cx| {
            loop {
                let result = runtime::database()
                    .spawn(|| acquisition::snapshot(&profile()?))
                    .await;
                let active = view.update(cx, |view, cx| {
                    let pane = &mut view.acquisition;
                    pane.loaded = true;
                    match result {
                        Ok(jobs) => {
                            pane.job_page = pane.job_page.min(jobs.len().saturating_sub(1) / PAGE);
                            pane.jobs = jobs;
                        }
                        Err(error) => {
                            pane.notice = Some((error, Tone::Error));
                            pane.poll = None;
                            cx.notify();
                            return false;
                        }
                    }
                    let active = pane.jobs.iter().any(|job| {
                        matches!(
                            job.state,
                            JobState::Queued
                                | JobState::Downloading
                                | JobState::Verifying
                                | JobState::Published
                        )
                    });
                    if !active {
                        pane.poll = None;
                    }
                    cx.notify();
                    active
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
    }

    fn choose_acquisition(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.task.is_some() {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::tr!("acq.choose").into()),
        });
        self.acquisition.notice = None;
        self.acquisition.task = Some(cx.spawn(async move |view, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => {
                    let path = paths.into_iter().next().unwrap();
                    runtime::disk()
                        .spawn(move || acquisition::preview(&path))
                        .await
                        .map(Some)
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err(crate::tr!("settings.backup.dialog-failed").to_owned()),
            };
            let _ = view.update(cx, |view, cx| {
                let visible = view.music_page() == crate::ui::workspace::Page::Settings;
                let pane = &mut view.acquisition;
                pane.task = None;
                if visible {
                    match result {
                        Ok(None) => {}
                        Ok(Some(preview)) => {
                            pane.preview = Some(Arc::new(preview));
                            pane.reset_selection(0);
                            pane.pin.update(cx, |input, cx| input.set_text("", cx));
                        }
                        Err(error) => {
                            pane.preview = None;
                            pane.reset_selection(0);
                            pane.notice = Some((error, Tone::Error));
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn accept_acquisition(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        if pane.task.is_some() || !pane.consent || pane.selected.is_empty() {
            return;
        }
        let Some(preview) = pane.preview.clone() else {
            return;
        };
        let Some(source) = preview.sources.get(pane.source) else {
            return;
        };
        if !source.allows_participation {
            return;
        }
        let pin = pane.pin.read(cx).text();
        if pin.len() != 64
            || !pin.bytes().all(|b| b.is_ascii_hexdigit())
            || !pin.eq_ignore_ascii_case(&preview.catalog_digest)
        {
            pane.notice = Some((crate::tr!("acq.bad-pin").to_owned(), Tone::Error));
            cx.notify();
            return;
        }
        let id = source.id.clone();
        let indices: Vec<_> = pane.selected.iter().copied().collect();
        pane.notice = None;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    acquisition::accept(
                        &profile()?,
                        &preview,
                        &id,
                        &pin.to_ascii_lowercase(),
                        &indices,
                        true,
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                pane.notice = Some(match result {
                    Ok(ids) => {
                        pane.reset_selection(0);
                        pane.preview = None;
                        pane.pin.update(cx, |input, cx| input.set_text("", cx));
                        (crate::trf!("acq.accepted", count = ids.len()), Tone::Good)
                    }
                    Err(error) => (error, Tone::Error),
                });
                view.refresh_acquisition(cx);
            });
        }));
        cx.notify();
    }

    fn refresh_acquisition(&mut self, cx: &mut Context<Self>) {
        if self.music_page() == crate::ui::workspace::Page::Settings {
            self.acquisition.poll = None;
            self.acquisition_route(true, cx);
        }
        cx.notify();
    }

    fn acquisition_command(&mut self, id: i64, action: Option<Action>, cx: &mut Context<Self>) {
        if self.acquisition.task.is_some() {
            return;
        }
        self.acquisition.notice = None;
        self.acquisition.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let dir = profile()?;
                    match action {
                        Some(action) => acquisition::command(&dir, id, action).map(|()| None),
                        None => acquisition::playable(&dir, id).map(Some),
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.acquisition.task = None;
                match result {
                    Ok(Some(entry)) => {
                        view.ensure_playlist_favorites(&entry.playlist, cx);
                        view.player.update(cx, |bar, cx| {
                            bar.command(cx, |playback| playback.play(vec![entry], 0));
                        });
                    }
                    Ok(None) => {}
                    Err(error) => view.acquisition.notice = Some((error, Tone::Error)),
                }
                view.refresh_acquisition(cx);
            });
        }));
        cx.notify();
    }
}
