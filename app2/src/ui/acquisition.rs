#[path = "acquisition/authoring.rs"]
mod authoring;
#[path = "acquisition/bulk.rs"]
mod bulk;
#[path = "acquisition/catalogs.rs"]
mod catalogs;
#[path = "acquisition/discovery.rs"]
mod discovery;
#[path = "acquisition/network.rs"]
mod network;
#[path = "acquisition/preferences.rs"]
mod preferences;
#[path = "acquisition/queue_snapshot.rs"]
mod queue_snapshot;
#[path = "acquisition/search.rs"]
mod search;
#[path = "acquisition/storage_quota.rs"]
mod storage_quota;
#[path = "acquisition/view.rs"]
mod view;

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{AppContext as _, Context, Entity, FocusHandle, Task, Window};
use guise::{Size, TextInput};

use crate::{
    acquisition::{
        self, Action, Preview, SavedCatalog, TorrentSearchHit, TorrentSearchQuery,
        quality::selection::VersionPolicy,
    },
    music::ObjectKind,
    playback::QueueEntry,
    playlist::{PlaylistKey, PlaylistTrack},
    runtime,
    storage::Store,
    ui::MainView,
};

use super::presentation::{self, Tone};

const PAGE: usize = 8;
const SEARCH_FIELD_LIMIT: usize = 512;

fn search_field(value: &str) -> Option<String> {
    let value = value
        .trim()
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>();
    let value = value.trim();
    let boundary = value.floor_char_boundary(SEARCH_FIELD_LIMIT.min(value.len()));
    let value = value[..boundary].trim_end();
    (!value.is_empty()).then(|| value.to_owned())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::ui) struct OriginalRequest {
    kind: ObjectKind,
    exact_metadata: bool,
    title: String,
    artist: Option<String>,
    release: Option<String>,
    edition: Option<String>,
    year: Option<u16>,
}

impl OriginalRequest {
    pub(in crate::ui) fn new(kind: ObjectKind, title: &str) -> Option<Self> {
        if !matches!(
            kind,
            ObjectKind::Track | ObjectKind::Album | ObjectKind::Artist
        ) {
            return None;
        }
        let label = search_field(title)?;
        Some(Self {
            kind,
            exact_metadata: label == title.trim(),
            title: label,
            artist: None,
            release: None,
            edition: None,
            year: None,
        })
    }

    pub(in crate::ui) fn with_metadata(
        mut self,
        artist: Option<&str>,
        release: Option<&str>,
        edition: Option<&str>,
        year: Option<u32>,
    ) -> Self {
        if self.kind == ObjectKind::Artist {
            return self;
        }
        self.artist = artist.and_then(search_field);
        self.release = release.and_then(search_field);
        self.edition = edition.and_then(search_field);
        self.year = year
            .filter(|year| *year != 0)
            .and_then(|year| year.try_into().ok());
        self.exact_metadata &= [
            (artist, self.artist.as_deref()),
            (release, self.release.as_deref()),
            (edition, self.edition.as_deref()),
        ]
        .into_iter()
        .all(|(original, field)| original.map(str::trim).filter(|s| !s.is_empty()) == field)
            && year.filter(|year| *year != 0) == self.year.map(u32::from);
        self
    }

    pub(in crate::ui) fn from_track(track: &PlaylistTrack) -> Option<Self> {
        Self::new(ObjectKind::Track, &track.title).map(|request| {
            request.with_metadata(Some(&track.artist), track.album.as_deref(), None, None)
        })
    }

    pub(in crate::ui) fn is_artist(&self) -> bool {
        self.kind == ObjectKind::Artist
    }

    pub(in crate::ui) fn title(&self) -> &str {
        &self.title
    }

    pub(in crate::ui) fn query(&self) -> TorrentSearchQuery {
        let album = if self.kind == ObjectKind::Album {
            Some(self.title.clone())
        } else {
            self.release.clone()
        };
        TorrentSearchQuery {
            artist: if self.kind == ObjectKind::Artist {
                Some(self.title.clone())
            } else {
                self.artist.clone()
            },
            album,
            track: (self.kind == ObjectKind::Track).then(|| self.title.clone()),
            edition: self.edition.clone(),
            year: self.year,
        }
    }

    pub(in crate::ui) fn label(&self) -> &'static str {
        match self.kind {
            ObjectKind::Artist => crate::tr!("acq.find-artist"),
            ObjectKind::Album => crate::tr!("acq.find-album"),
            _ => crate::tr!("acq.find-track"),
        }
    }

    fn caption(&self) -> String {
        match self.kind {
            ObjectKind::Artist => crate::trf!("acq.context-artist", title = &self.title),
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
    authoring: authoring::AuthoringUi,
    bulk: bulk::BulkUi,
    quality_preference: preferences::QualityPreferenceUi,
    storage_quota: storage_quota::StorageQuotaUi,
    pin: Entity<TextInput>,
    locator: Entity<TextInput>,
    network: network::NetworkUi,
    discovery: discovery::DiscoveryUi,
    focus: FocusHandle,
    request: Option<OriginalRequest>,
    manual_sources: bool,
    technical_details: bool,
    search: Option<search::SearchState>,
    search_memo: Option<search::SearchMemo>,
    search_page: usize,
    search_task: Option<Task<()>>,
    search_epoch: u64,
    selected_hit: Option<Arc<TorrentSearchHit>>,
    pending_hit: bool,
    picker_summary: Option<search::PickerSummary>,
    selection_jump: bool,
    jump: bool,
    queue_jump: bool,
    queue_focus: FocusHandle,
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
    queue: queue_snapshot::QueueSnapshot,
    job_page: usize,
    file_page: usize,
    notice: Option<(String, Tone)>,
    task: Option<Task<()>>,
    poll: Option<Task<()>>,
    open_play_token: u64,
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
            authoring: authoring::AuthoringUi::new(cx),
            bulk: bulk::BulkUi::default(),
            quality_preference: preferences::QualityPreferenceUi::default(),
            storage_quota: storage_quota::StorageQuotaUi::default(),
            pin,
            locator,
            network: network::NetworkUi::new(cx),
            discovery: discovery::DiscoveryUi::default(),
            focus: cx.focus_handle(),
            request: None,
            manual_sources: false,
            technical_details: false,
            search: None,
            search_memo: None,
            search_page: 0,
            search_task: None,
            search_epoch: 0,
            selected_hit: None,
            pending_hit: false,
            picker_summary: None,
            selection_jump: false,
            jump: false,
            queue_jump: false,
            queue_focus: cx.focus_handle(),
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
            queue: queue_snapshot::QueueSnapshot::default(),
            job_page: 0,
            file_page: 0,
            notice: None,
            task: None,
            poll: None,
            open_play_token: 0,
        }
    }

    fn clear_preview(&mut self) {
        self.selection_jump = false;
        self.preview = None;
        self.preview_pin = None;
        self.reset_selection(0);
    }

    fn selection_scope(&self) -> SelectionScope {
        if self.selected_hit.is_some() {
            SelectionScope::for_request(self.request.as_ref())
        } else {
            SelectionScope::ReleaseFiles
        }
    }

    fn reset_selection(&mut self, source: usize) {
        self.selected_hit = None;
        self.picker_summary = None;
        self.source = source;
        self.file_page = 0;
        self.selected.clear();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionScope {
    SingleTrack,
    ReleaseFiles,
}

impl SelectionScope {
    fn for_request(request: Option<&OriginalRequest>) -> Self {
        if request.is_some_and(|request| request.kind == ObjectKind::Track) {
            Self::SingleTrack
        } else {
            Self::ReleaseFiles
        }
    }

    fn default_selection(self, offered: BTreeSet<u32>) -> BTreeSet<u32> {
        if self == Self::SingleTrack && offered.len() != 1 {
            BTreeSet::new()
        } else {
            offered
        }
    }

    fn accepts(self, count: usize) -> bool {
        count > 0 && (self == Self::ReleaseFiles || count == 1)
    }

    fn toggle(self, selected: &mut BTreeSet<u32>, index: u32) {
        if !selected.remove(&index) {
            if self == Self::SingleTrack {
                selected.clear();
            }
            selected.insert(index);
        }
    }
}

fn may_accept(busy: bool, selection_empty: bool, allows: bool) -> bool {
    !busy && !selection_empty && allows
}

fn profile() -> Result<PathBuf, String> {
    Store::profile_directory().map_err(|error| error.to_string())
}

fn normalized_public_text(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn local_playback_matches(
    kind: ObjectKind,
    title: &str,
    artist: Option<&str>,
    album: Option<&str>,
) -> Result<Vec<(i64, crate::playlist::PlaylistTrack)>, String> {
    let store = crate::storage::Store::open_default().map_err(|error| error.to_string())?;
    let tracks = store
        .local_library_tracks()
        .map_err(|error| error.to_string())?;
    let title = normalized_public_text(title);
    let artist = artist
        .map(normalized_public_text)
        .filter(|value| !value.is_empty());
    let album = album
        .map(normalized_public_text)
        .filter(|value| !value.is_empty());
    let artist_want = if kind == ObjectKind::Artist {
        Some(title.clone())
    } else {
        artist
    };
    let album_want = album.as_deref().unwrap_or(title.as_str());
    let mut exact = Vec::new();
    let mut loose = Vec::new();
    for (id, track) in tracks {
        let track_title = normalized_public_text(&track.title);
        let track_album = track
            .album
            .as_deref()
            .map(normalized_public_text)
            .unwrap_or_default();
        let track_artist = normalized_public_text(&track.artist);
        let track_artists: Vec<String> = track
            .artists
            .iter()
            .map(|value| normalized_public_text(value))
            .collect();
        let artist_matches = |want: &str| {
            track_artist.contains(want)
                || want.contains(&track_artist)
                || track_artists
                    .iter()
                    .any(|name| name.contains(want) || want.contains(name))
        };
        let artist_ok = artist_want
            .as_deref()
            .map_or(true, |want| artist_matches(want));
        let (matched, loose_match) = match kind {
            ObjectKind::Track => (track_title == title && artist_ok, track_title == title),
            ObjectKind::Album => (
                (track_album.as_str() == album_want || track_title == title) && artist_ok,
                track_album.as_str() == album_want || track_title == title,
            ),
            ObjectKind::Artist => (
                artist_ok,
                track_artist.contains(&title)
                    || track_artists.iter().any(|name| name.contains(&title)),
            ),
            _ => (false, false),
        };
        if matched {
            exact.push((id, track));
        } else if loose_match {
            loose.push((id, track));
        }
    }
    Ok(if exact.is_empty() { loose } else { exact })
}

impl MainView {
    pub(in crate::ui) fn original_quality_preference(
        &self,
    ) -> crate::acquisition::preferences::QualityPreference {
        self.acquisition.quality_preference.quality()
    }

    pub(in crate::ui) fn set_acquisition_details(&mut self, visible: bool) {
        self.acquisition.technical_details = visible;
    }

    pub(in crate::ui) fn show_downloads(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.open_settings_section(super::Section::Downloads, window, cx);
        if self.workspace.on_settings() && !self.is_settings_login() {
            if self.panel_replaces_page(window) {
                self.leave_panel_page(cx);
            }
            self.acquisition.jump = false;
            self.acquisition.selection_jump = false;
            self.acquisition.queue_jump = true;
            cx.notify();
        }
    }

    pub(in crate::ui) fn open_download_notice(&self) -> Option<&str> {
        self.acquisition
            .notice
            .as_ref()
            .map(|(message, _)| message.as_str())
    }

    pub(in crate::ui) fn open_original_acquisition(
        &mut self,
        request: OriginalRequest,
        _window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.acquisition.open_play_token = self.acquisition.open_play_token.wrapping_add(1);
        let token = self.acquisition.open_play_token;
        self.acquisition.notice = Some((
            crate::tr!("acq.public-search-started").to_owned(),
            Tone::Neutral,
        ));
        cx.notify();
        let query = request.query();
        let fallback = request.title().to_owned();
        let target_name = fallback.clone();
        let kind = request.kind;
        let title = request.title.clone();
        let artist = request.artist.clone();
        let album = match kind {
            ObjectKind::Album => Some(request.title.clone()),
            ObjectKind::Track => request.release.clone(),
            _ => request.release.clone(),
        };
        cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || acquisition::queue_open_download(&query))
                .await;
            let download = match result {
                Ok(download) => {
                    let name = if download.name.is_empty() {
                        fallback.clone()
                    } else {
                        download.name.clone()
                    };
                    let message = crate::trf!("acq.public-download-queued", name = name);
                    let _ = view.update(cx, |view, cx| {
                        if view.acquisition.open_play_token != token {
                            return;
                        }
                        view.acquisition.notice = Some((message.clone(), Tone::Neutral));
                        view.player
                            .update(cx, |bar, cx| bar.show_notice(message.into(), cx));
                        cx.notify();
                    });
                    download
                }
                Err(error) => {
                    let message = format!(
                        "{} {}",
                        crate::tr!("acq.public-download-failed"),
                        error.message()
                    );
                    let _ = view.update(cx, |view, cx| {
                        if view.acquisition.open_play_token != token {
                            return;
                        }
                        view.acquisition.notice = Some((message.clone(), Tone::Error));
                        view.player
                            .update(cx, |bar, cx| bar.show_notice(message.into(), cx));
                        cx.notify();
                    });
                    return;
                }
            };
            let id = download.id.clone();
            let mut imported = false;
            for _ in 0..900 {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let lookup_id = id.clone();
                let listed = runtime::network()
                    .spawn(move || {
                        let items = acquisition::list_open_downloads()?;
                        Ok::<_, String>(items.into_iter().find(|item| item.id == lookup_id))
                    })
                    .await;
                let state = view.update(cx, |view, _cx| {
                    if view.acquisition.open_play_token != token {
                        return 0u8;
                    }
                    match listed {
                        Ok(Some(item)) if item.imported => 2,
                        Ok(Some(_)) => 1,
                        Ok(None) => 3,
                        Err(_) => 1,
                    }
                });
                match state {
                    Ok(2) => {
                        imported = true;
                        break;
                    }
                    Ok(1) => continue,
                    _ => break,
                }
            }
            if !imported {
                let _ = view.update(cx, |view, cx| {
                    if view.acquisition.open_play_token != token {
                        return;
                    }
                    view.acquisition.notice = Some((
                        crate::tr!("acq.public-playback-failed").to_owned(),
                        Tone::Error,
                    ));
                    view.player.update(cx, |bar, cx| {
                        bar.show_notice(crate::tr!("acq.public-playback-failed").into(), cx)
                    });
                    cx.notify();
                });
                return;
            }
            let _ = view.update(cx, |view, cx| {
                if view.acquisition.open_play_token == token {
                    view.refresh_local_folder_library(cx);
                }
            });
            let matched = runtime::disk()
                .spawn(move || {
                    local_playback_matches(kind, &title, artist.as_deref(), album.as_deref())
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.acquisition.open_play_token != token {
                    return;
                }
                match matched {
                    Ok(tracks) if !tracks.is_empty() => {
                        let entries: Vec<QueueEntry> = tracks
                            .into_iter()
                            .enumerate()
                            .map(|(index, (id, track))| QueueEntry {
                                playlist: PlaylistKey::Local(id),
                                playlist_revision: None,
                                recommendations: Vec::new(),
                                index,
                                track,
                            })
                            .collect();
                        let first = entries[0].playlist.clone();
                        view.ensure_playlist_favorites(&first, cx);
                        let message =
                            crate::trf!("acq.public-playback-started", name = target_name);
                        view.acquisition.notice = Some((message.clone(), Tone::Neutral));
                        view.player.update(cx, |bar, cx| {
                            bar.command(cx, |playback| playback.play(entries, 0));
                            bar.show_notice(message.into(), cx);
                        });
                        cx.notify();
                    }
                    _ => {
                        view.acquisition.notice = Some((
                            crate::tr!("acq.public-playback-failed").to_owned(),
                            Tone::Error,
                        ));
                        view.player.update(cx, |bar, cx| {
                            bar.show_notice(crate::tr!("acq.public-playback-failed").into(), cx)
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn acquisition_route(&mut self, visible: bool, cx: &mut Context<Self>) {
        if !visible {
            self.acquisition.authoring.clear(cx);
            self.acquisition.poll = None;
            self.acquisition.queue = queue_snapshot::QueueSnapshot::default();
            self.acquisition.job_page = 0;
            self.acquisition.catalogs_task = None;
            self.acquisition.catalogs.clear();
            self.acquisition.catalogs_loaded = false;
            self.acquisition.catalog_page = 0;
            self.acquisition.revoke_pending = None;
            self.acquisition.request = None;
            self.acquisition.manual_sources = false;
            self.acquisition.technical_details = false;
            self.acquisition.bulk.clear();
            self.acquisition.discovery.reset();
            self.acquisition.network.cancel();
            self.acquisition
                .network
                .peer
                .update(cx, |input, cx| input.set_text("", cx));
            self.acquisition
                .network
                .input
                .update(cx, |input, cx| input.set_text("", cx));
            self.acquisition.network.claim = None;
            self.acquisition.network.state = None;
            self.acquisition.search = None;
            self.acquisition.pending_hit = false;
            self.acquisition.selection_jump = false;
            self.acquisition.search_page = 0;
            self.acquisition.search_task = None;
            self.acquisition.search_epoch = self.acquisition.search_epoch.wrapping_add(1);
            self.acquisition.version_policy = VersionPolicy::Any;
            self.acquisition.jump = false;
            self.acquisition.queue_jump = false;
            self.acquisition.clear_preview();
            self.acquisition
                .pin
                .update(cx, |input, cx| input.set_text("", cx));
            self.acquisition
                .locator
                .update(cx, |input, cx| input.set_text("", cx));
            return;
        }
        self.ensure_acquisition_quality_preference(cx);
        self.ensure_acquisition_storage_quota(cx);
        self.ensure_network_catalog_endpoints(cx);
        if !self.acquisition.catalogs_loaded {
            self.refresh_acquisition_catalogs(cx);
        }
        self.poll_acquisition_queue(cx);
        self.poll_open_downloads(cx);
    }

    fn poll_acquisition_queue(&mut self, cx: &mut Context<Self>) {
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
                    let active = pane.queue.apply(result, Instant::now());
                    pane.job_page = pane
                        .job_page
                        .min(pane.queue.jobs.len().saturating_sub(1) / PAGE);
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
            pane.task.is_some() || pane.network.approving,
            !pane.selection_scope().accepts(pane.selected.len()),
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
            pane.notice = Some((crate::tr!("acq.bad-pin").to_owned(), Tone::ValidationError));
            pane.selection_jump = true;
            cx.notify();
            return;
        };
        let id = source.id.clone();
        let hit = pane.selected_hit.clone();
        let indices: Vec<_> = pane.selected.iter().copied().collect();
        pane.notice = None;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let profile = profile()?;
                    match hit {
                        Some(hit) => acquisition::accept_search_hit(&profile, &hit, &indices, true),
                        None => acquisition::accept(&profile, &preview, &id, &pin, &indices, true),
                    }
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
        if self.acquisition.task.is_some() || !self.acquisition.queue.allows_commands() {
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
    use super::{
        BTreeSet, ObjectKind, OriginalRequest, SelectionScope, approved_pin, may_accept,
        search_field,
    };

    #[test]
    fn artist_header_searches_by_name_without_constraining_releases_or_granting_a_download() {
        let artist = OriginalRequest::new(ObjectKind::Artist, " Овсянкин ")
            .unwrap()
            .with_metadata(Some("Alias"), Some("Single"), Some("Live"), Some(1999));
        let query = artist.query();
        assert_eq!(query.artist.as_deref(), Some("Овсянкин"));
        assert!(query.album.is_none() && query.track.is_none());
        assert!(query.edition.is_none() && query.year.is_none());
        assert!(SelectionScope::for_request(Some(&artist)) == SelectionScope::ReleaseFiles);
        assert!(!may_accept(false, true, false));
    }

    #[test]
    fn acquisition_context_does_not_target_collections_playlists_or_stations() {
        let title = "Live";
        for kind in [
            ObjectKind::Collection,
            ObjectKind::Playlist,
            ObjectKind::Station,
        ] {
            assert!(OriginalRequest::new(kind, title).is_none());
        }
        assert!(OriginalRequest::new(ObjectKind::Track, " ").is_none());

        let track = OriginalRequest::new(ObjectKind::Track, " Live ").unwrap();
        let album = OriginalRequest::new(ObjectKind::Album, title).unwrap();
        assert_eq!(track.title, title);
        assert_eq!(album.title, title);
        assert_ne!(track, album);
    }

    #[test]
    fn track_and_album_queries_only_forward_supported_utf8_fields() {
        let cjk = "夜".repeat(240);
        let emoji = "🎧".repeat(240);
        let request = OriginalRequest::new(ObjectKind::Track, &cjk)
            .unwrap()
            .with_metadata(Some("Artist\nname"), Some(&emoji), Some("Live"), Some(1999));
        assert!(!request.exact_metadata);
        assert_ne!(
            OriginalRequest::new(ObjectKind::Track, &cjk),
            OriginalRequest::new(ObjectKind::Track, &cjk[..510])
        );
        let query = request.query();
        assert_eq!(query.track.unwrap().len(), 510);
        assert_eq!(query.album.unwrap().len(), 512);
        assert_eq!(query.artist.as_deref(), Some("Artist name"));
        assert_eq!(query.edition.as_deref(), Some("Live"));
        assert_eq!(query.year, Some(1999));
        assert!(search_field("\u{0}\t").is_none());

        let album = OriginalRequest::new(ObjectKind::Album, "Known album").unwrap();
        assert_eq!(album.query().album.as_deref(), Some("Known album"));
        assert!(album.query().track.is_none());
    }

    #[test]
    fn single_track_result_requires_an_explicit_choice_among_alternatives() {
        let request = OriginalRequest::new(ObjectKind::Track, "One song").unwrap();
        let scope = SelectionScope::for_request(Some(&request));
        assert!(scope == SelectionScope::SingleTrack);
        assert!(scope.default_selection([3, 5].into()).is_empty());
        assert_eq!(scope.default_selection([5].into()), [5].into());
        assert!(!scope.accepts(0));
        assert!(scope.accepts(1));
        assert!(!scope.accepts(2));
        let mut selected = BTreeSet::new();
        scope.toggle(&mut selected, 3);
        scope.toggle(&mut selected, 5);
        assert_eq!(selected, [5].into());
        scope.toggle(&mut selected, 5);
        assert!(selected.is_empty());
    }

    #[test]
    fn album_result_keeps_granted_selection_and_supports_removing_a_file() {
        let request = OriginalRequest::new(ObjectKind::Album, "An album").unwrap();
        let scope = SelectionScope::for_request(Some(&request));
        assert!(scope == SelectionScope::ReleaseFiles);
        let mut selected = scope.default_selection([2, 4].into());
        assert_eq!(selected, [2, 4].into());
        assert!(scope.accepts(selected.len()));
        scope.toggle(&mut selected, 4);
        assert_eq!(selected, [2].into());
        assert!(scope.accepts(selected.len()));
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
        assert!(!may_accept(false, true, true));
        assert!(!may_accept(false, false, false));
        assert!(!may_accept(true, false, true));
        assert!(may_accept(false, false, true));
    }
}
