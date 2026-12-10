#[path = "acquisition/catalogs.rs"]
mod catalogs;
#[path = "acquisition/view.rs"]
mod view;

use std::{collections::BTreeSet, path::PathBuf, sync::Arc, time::Duration};

use gpui::{AppContext as _, Context, Entity, FocusHandle, Task, Window};
use guise::{Size, TextInput};

use crate::{
    acquisition::{
        self, Action, JobState, JobView, Preview, SavedCatalog, quality::selection::VersionPolicy,
    },
    music::ObjectKind,
    runtime,
    storage::Store,
    ui::MainView,
};

use super::presentation::{self, Tone};

const PAGE: usize = 8;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::ui) struct OriginalRequest {
    kind: ObjectKind,
    title: String,
}

impl OriginalRequest {
    pub(in crate::ui) fn new(kind: ObjectKind, title: &str) -> Option<Self> {
        let title = title.trim();
        (matches!(kind, ObjectKind::Track | ObjectKind::Album) && !title.is_empty()).then(|| Self {
            kind,
            title: title.chars().take(240).collect(),
        })
    }

    pub(in crate::ui) fn label(&self) -> &'static str {
        match self.kind {
            ObjectKind::Album => crate::tr!("acq.find-album"),
            _ => crate::tr!("acq.find-track"),
        }
    }

    fn caption(&self) -> String {
        match self.kind {
            ObjectKind::Album => crate::trf!("acq.context-album", title = &self.title),
            _ => crate::trf!("acq.context-track", title = &self.title),
        }
    }
}

fn approved_pin(preview_digest: &str, saved_pin: Option<&str>, typed_pin: &str) -> Option<String> {
    let candidate = saved_pin.unwrap_or(typed_pin).trim();
    (candidate.len() == 64
        && candidate.bytes().all(|digit| digit.is_ascii_hexdigit())
        && candidate.eq_ignore_ascii_case(preview_digest))
    .then(|| candidate.to_ascii_lowercase())
}

pub(in crate::ui) struct AcquisitionUi {
    pin: Entity<TextInput>,
    locator: Entity<TextInput>,
    focus: FocusHandle,
    request: Option<OriginalRequest>,
    jump: bool,
    catalogs: Vec<SavedCatalog>,
    catalogs_loaded: bool,
    catalog_page: usize,
    revoke_pending: Option<String>,
    preview_pin: Option<String>,
    catalogs_task: Option<Task<()>>,
    preview: Option<Arc<Preview>>,
    source: usize,
    selected: BTreeSet<u32>,
    version_policy: VersionPolicy,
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
        let locator = cx.new(|cx| {
            TextInput::new(cx)
                .id("acq-magnet")
                .label(crate::tr!("acq.magnet"))
                .accessible_name(crate::tr!("acq.magnet"))
                .max_length(8192)
                .size(Size::Sm)
                .tab_order(708)
        });
        Self {
            pin,
            locator,
            focus: cx.focus_handle(),
            request: None,
            jump: false,
            catalogs: Vec::new(),
            catalogs_loaded: false,
            catalog_page: 0,
            revoke_pending: None,
            preview_pin: None,
            catalogs_task: None,
            preview: None,
            source: 0,
            selected: BTreeSet::new(),
            version_policy: VersionPolicy::Any,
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

    fn clear_preview(&mut self) {
        self.preview = None;
        self.preview_pin = None;
        self.reset_selection(0);
    }

    fn reset_selection(&mut self, source: usize) {
        self.source = source;
        self.file_page = 0;
        self.selected.clear();
        self.consent = false;
    }
}

fn may_accept(busy: bool, consent: bool, selection_empty: bool, allows: bool) -> bool {
    !busy && consent && !selection_empty && allows
}

fn profile() -> Result<PathBuf, String> {
    Store::profile_directory().map_err(|error| error.to_string())
}

impl MainView {
    pub(in crate::ui) fn open_original_acquisition(
        &mut self,
        request: OriginalRequest,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_music_page(crate::ui::workspace::Page::Settings, window, cx);
        if self.workspace.on_settings() {
            self.acquisition.request = Some(request);
            self.acquisition.version_policy = VersionPolicy::Any;
            self.acquisition.jump = true;
            cx.notify();
        }
    }

    pub(in crate::ui) fn acquisition_route(&mut self, visible: bool, cx: &mut Context<Self>) {
        if !visible {
            self.acquisition.poll = None;
            self.acquisition.catalogs_task = None;
            self.acquisition.catalogs.clear();
            self.acquisition.catalogs_loaded = false;
            self.acquisition.catalog_page = 0;
            self.acquisition.revoke_pending = None;
            self.acquisition.request = None;
            self.acquisition.version_policy = VersionPolicy::Any;
            self.acquisition.jump = false;
            self.acquisition.clear_preview();
            self.acquisition
                .pin
                .update(cx, |input, cx| input.set_text("", cx));
            self.acquisition
                .locator
                .update(cx, |input, cx| input.set_text("", cx));
            return;
        }
        if !self.acquisition.catalogs_loaded {
            self.refresh_acquisition_catalogs(cx);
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

    fn accept_acquisition(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        let Some(preview) = pane.preview.clone() else {
            return;
        };
        let Some(source) = preview.sources.get(pane.source) else {
            return;
        };
        if !may_accept(
            pane.task.is_some(),
            pane.consent,
            pane.selected.is_empty(),
            source.allows_participation,
        ) {
            return;
        }
        let stored_pin = pane.preview_pin.clone();
        let Some(pin) = approved_pin(
            &preview.catalog_digest,
            stored_pin.as_deref(),
            &pane.pin.read(cx).text(),
        ) else {
            pane.notice = Some((crate::tr!("acq.bad-pin").to_owned(), Tone::Error));
            cx.notify();
            return;
        };
        let id = source.id.clone();
        let indices: Vec<_> = pane.selected.iter().copied().collect();
        pane.notice = None;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    acquisition::accept(&profile()?, &preview, &id, &pin, &indices, true)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                pane.notice = Some(match result {
                    Ok(ids) => {
                        pane.clear_preview();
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
            self.refresh_acquisition_catalogs(cx);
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

#[cfg(test)]
mod tests {
    use super::{ObjectKind, OriginalRequest, approved_pin, may_accept};

    #[test]
    fn acquisition_context_is_display_only_and_never_targets_an_artist_or_playlist() {
        let title = "Live";
        assert!(OriginalRequest::new(ObjectKind::Artist, title).is_none());
        assert!(OriginalRequest::new(ObjectKind::Playlist, title).is_none());
        assert!(OriginalRequest::new(ObjectKind::Track, " ").is_none());

        let track = OriginalRequest::new(ObjectKind::Track, " Live ").unwrap();
        let album = OriginalRequest::new(ObjectKind::Album, title).unwrap();
        assert_eq!(track.title, title);
        assert_eq!(album.title, title);
        assert_ne!(track, album);
    }

    #[test]
    fn a_saved_pin_does_not_replace_catalog_verification_or_separate_consent() {
        let expected = "a".repeat(64);
        let wrong = "b".repeat(64);
        assert_eq!(
            approved_pin(&expected, None, &expected.to_uppercase()),
            Some(expected.clone())
        );
        assert_eq!(
            approved_pin(&expected, Some(&expected), ""),
            Some(expected.clone())
        );
        assert!(approved_pin(&expected, Some(&wrong), &expected).is_none());
        assert!(approved_pin(&expected, None, &wrong).is_none());
        assert!(!may_accept(false, false, false, true));
        assert!(!may_accept(false, true, true, true));
        assert!(!may_accept(false, true, false, false));
        assert!(!may_accept(true, true, false, true));
        assert!(may_accept(false, true, false, true));
    }
}
