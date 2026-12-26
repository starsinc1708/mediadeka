use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::Context;

use crate::{
    acquisition::{
        self, Preview, ReleaseAvailability, ReleasePicker, ReleaseSelection, TorrentSearchHit,
        preferences::QualityPreference,
        quality::{ContentVersion, selection::VersionPolicy},
    },
    runtime,
    ui::MainView,
};

use super::{OriginalRequest, PAGE, SelectionScope, Tone, profile};

pub(super) struct PickerSummary {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) album: Option<String>,
    pub(super) edition: Option<String>,
    pub(super) year: Option<u16>,
    pub(super) availability: ReleaseAvailability,
    pub(super) complete: bool,
}

#[derive(Clone)]
pub(super) struct SearchMemo {
    profile: PathBuf,
    request: OriginalRequest,
    checked_at: Instant,
    hits: Vec<Arc<TorrentSearchHit>>,
}

const CHECKED_OPTIONS: usize = 8;
const QUERY_TTL: Duration = Duration::from_secs(30);

fn matches_requested_identity(request: &OriginalRequest, recording: Option<&str>) -> bool {
    let ids = &request.ids;
    if ids.mbids.is_empty() && ids.isrcs.is_empty() {
        return true;
    }
    ids.mbids.len() == 1
        && ids.isrcs.is_empty()
        && ids
            .mbids
            .get(&(None, super::IdentityScheme::RecordingMbid))
            .is_some_and(|expected| recording.is_some_and(|id| id.eq_ignore_ascii_case(expected)))
}

fn check_options(profile: PathBuf, request: OriginalRequest) -> Result<SearchMemo, String> {
    let query = request.query();
    let selection = match SelectionScope::for_request(Some(&request)) {
        SelectionScope::SingleTrack => ReleaseSelection::Track,
        SelectionScope::ReleaseFiles => ReleaseSelection::WholeRelease,
    };
    let hits = if selection == ReleaseSelection::Track && request.exact_metadata {
        acquisition::search_authorized_tracks(&profile, &query)
    } else {
        acquisition::search_authorized_torrents(&profile, &query)
    }?;
    let checked = hits
        .into_iter()
        .filter(|hit| matches_requested_identity(&request, hit.direct_recording.as_deref()))
        .enumerate()
        .filter_map(|(index, hit)| {
            (index >= CHECKED_OPTIONS
                || acquisition::preflight_search_hit(
                    &profile,
                    &hit,
                    selection,
                    VersionPolicy::Any,
                    QualityPreference::Ask,
                )
                .is_ok())
            .then(|| Arc::new(hit))
        })
        .collect();
    Ok(SearchMemo {
        profile,
        request,
        checked_at: Instant::now(),
        hits: checked,
    })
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

fn allows_default_version(policy: VersionPolicy, version: ContentVersion) -> bool {
    match policy {
        VersionPolicy::Any => true,
        VersionPolicy::Prefer(wanted) | VersionPolicy::Require(wanted) => version == wanted.into(),
    }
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
            complete,
        } = picker;
        let versions_match = preview.sources[source].files.iter().all(|file| {
            allows_default_version(
                self.version_policy,
                ContentVersion::from_manifest(file.version.as_deref()),
            )
        });
        self.reset_selection(source);
        self.preview_pin = Some(hit.catalog_pin.clone());
        self.preview = Some(Arc::new(preview));
        if versions_match {
            self.selected =
                SelectionScope::for_request(self.request.as_ref()).default_selection(file_indices);
        }
        self.selected_hit = Some(hit);
        self.picker_summary = Some(PickerSummary {
            title,
            artist,
            album,
            edition,
            year,
            availability,
            complete,
        });
        self.selection_jump = true;
        true
    }
}

impl MainView {
    pub(super) fn start_original_search(&mut self, cx: &mut Context<Self>) {
        self.search_music_options(true, cx);
    }

    pub(super) fn search_music_options(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let pane = &mut self.acquisition;
        let Some(request) = pane.request.clone() else {
            return;
        };
        let memo = (!refresh).then(|| pane.search_memo.clone()).flatten();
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
                .spawn(move || {
                    let profile = profile()?;
                    if let Some(memo) = memo
                        && memo.profile == profile
                        && memo.request == request
                        && memo.checked_at.elapsed() < QUERY_TTL
                    {
                        return Ok(memo);
                    }
                    check_options(profile, request)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                if pane.search_epoch == epoch {
                    pane.search_task = None;
                    pane.search = Some(match result {
                        Ok(memo) => {
                            let hits = memo.hits.clone();
                            pane.search_memo = Some(memo);
                            SearchState::Results(hits)
                        }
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
        let version = pane.version_policy;
        let quality = pane.quality_preference.quality();
        let selection = match SelectionScope::for_request(pane.request.as_ref()) {
            SelectionScope::SingleTrack => ReleaseSelection::Track,
            SelectionScope::ReleaseFiles => ReleaseSelection::WholeRelease,
        };
        pane.clear_preview();
        pane.notice = None;
        pane.pending_hit = true;
        pane.task = Some(cx.spawn(async move |view, cx| {
            let candidate = hit.clone();
            let result = runtime::disk()
                .spawn(move || {
                    let profile = profile()?;
                    acquisition::preflight_search_hit(
                        &profile, &candidate, selection, version, quality,
                    )
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let pane = &mut view.acquisition;
                pane.task = None;
                if pane.search_epoch == epoch {
                    pane.pending_hit = false;
                    match result {
                        Ok(preflight) => {
                            if pane.show_search_picker(preflight.picker, hit) {
                                if pane.version_policy == version
                                    && pane.quality_preference.quality() == quality
                                    && let Some(recommendation) = preflight.recommendation
                                    && !recommendation.version_fallback
                                {
                                    pane.selected =
                                        recommendation.file_indices.into_iter().collect();
                                } else {
                                    pane.selected.clear();
                                }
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

#[cfg(test)]
mod tests {
    #[test]
    fn track_options_keep_direct_and_torrent_consent_separate() {
        use super::{OriginalRequest, acquisition, check_options};
        use crate::music::ObjectKind;
        use std::{fs, net::TcpListener};

        let profile = tempfile::tempdir().unwrap();
        let fixture = tempfile::tempdir().unwrap();
        let dir = profile.path();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let (manifest, pin) = acquisition::fixture_catalog(fixture.path(), &listener);
        acquisition::install_catalog(dir, &acquisition::preview(&manifest).unwrap(), &pin).unwrap();
        let mut grant = acquisition::fixture_grant(&listener, 1);
        grant["artist"] = "Mediadeka fixture".into();
        grant["album"] = "Generated tones".into();
        let path = fixture.path().join("direct.json");
        fs::write(&path, serde_json::to_vec(&grant).unwrap()).unwrap();
        let source = acquisition::preview(&path).unwrap();
        acquisition::install_catalog(dir, &source, &source.catalog_digest).unwrap();
        let options = |artist: &str| {
            let request = OriginalRequest::new(ObjectKind::Track, "Fixture two")
                .unwrap()
                .with_metadata(Some(artist), Some("Generated tones"), None, None);
            check_options(dir.to_owned(), request).unwrap().hits
        };
        let manual = OriginalRequest::new(ObjectKind::Track, "Fixture two").unwrap();
        let hits_by_title = check_options(dir.to_owned(), manual.clone()).unwrap().hits;
        assert!(
            hits_by_title
                .iter()
                .any(|hit| hit.catalog_pin == source.catalog_digest)
        );
        let mut identified = manual;
        let id = "11111111-1111-4111-8111-111111111111";
        identified
            .bind_identity(
                None,
                crate::music::identity::IdentityScheme::RecordingMbid,
                id,
            )
            .unwrap();
        assert!(super::matches_requested_identity(&identified, Some(id)));
        assert!(
            check_options(dir.to_owned(), identified)
                .unwrap()
                .hits
                .is_empty()
        );
        let hits = options("Mediadeka fixture");
        assert_eq!(hits.len(), 2);
        for hit in hits {
            let picker = acquisition::release_picker(dir, &hit).unwrap();
            assert_eq!(
                picker.preview.owned_http.is_some(),
                hit.catalog_pin == source.catalog_digest
            );
            assert!(acquisition::accept_search_hit(dir, &hit, &hit.file_indices, false).is_err());
        }
        assert_eq!(options("Mediadeka\nfixture").len(), 1);
        acquisition::revoke_catalog(dir, &source.catalog_digest).unwrap();
        let remaining = options("Mediadeka fixture");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].catalog_pin, pin);
        assert!(acquisition::snapshot(dir).unwrap().is_empty());
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
    }

    #[test]
    fn version_preference_never_preselects_an_unknown_or_conflicting_rating() {
        use super::{ContentVersion, VersionPolicy, allows_default_version};
        use crate::acquisition::quality::selection::KnownVersion;
        for policy in [
            VersionPolicy::Prefer(KnownVersion::Explicit),
            VersionPolicy::Require(KnownVersion::Explicit),
        ] {
            assert!(allows_default_version(policy, ContentVersion::Explicit));
            assert!(!allows_default_version(policy, ContentVersion::Clean));
            assert!(!allows_default_version(policy, ContentVersion::Unknown));
            assert!(!allows_default_version(
                policy,
                ContentVersion::from_manifest(Some("Explicit (Remaster)"))
            ));
        }
        let clean = VersionPolicy::Prefer(KnownVersion::Clean);
        assert!(allows_default_version(clean, ContentVersion::Clean));
        assert!(!allows_default_version(clean, ContentVersion::Explicit));
        assert!(allows_default_version(
            VersionPolicy::Any,
            ContentVersion::Unknown
        ));
    }
}
