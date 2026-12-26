use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{Context, Div, Task, Window, prelude::*};

use crate::{
    acquisition::{self, OfflineCollectionPlan, preferences::QualityPreference},
    playlist::PlaylistTrack,
    runtime,
    ui::{MainView, settings::offline_storage::bytes},
};

use super::{
    presentation::{self, Tone},
    profile,
};

#[derive(Default)]
pub(super) struct BulkUi {
    generation: u64,
    request: Option<(String, Arc<[PlaylistTrack]>)>,
    plan: Option<Arc<OfflineCollectionPlan>>,
    open_ready: usize,
    progress: Arc<std::sync::atomic::AtomicUsize>,
    missing: Vec<String>,
    preference: QualityPreference,
    task: Option<Task<()>>,
    ticker: Option<Task<()>>,
    stop: Option<Arc<AtomicBool>>,
    result: Option<(String, Tone)>,
    needs_attention: bool,
}

impl BulkUi {
    pub(super) fn clear(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        self.ticker = None;
        let generation = self.generation.wrapping_add(1);
        *self = Self {
            generation,
            ..Self::default()
        };
    }
}

fn bulk_track_title(title: &str, albums_only: bool) -> Option<String> {
    (!albums_only && !title.trim().is_empty()).then(|| title.trim().to_owned())
}

type AlbumTargets = BTreeMap<String, super::OriginalRequest>;

fn album_target(
    targets: &AlbumTargets,
    url: &str,
    artist: &str,
) -> Option<(acquisition::TorrentSearchQuery, Arc<super::TargetIds>)> {
    let request = targets.get(url)?;
    let mut query = request.query();
    if query.artist.is_none() && !artist.is_empty() {
        query.artist = Some(artist.into());
    }
    Some((query, request.ids.clone()))
}

impl MainView {
    pub(in crate::ui) fn open_album_bulk_acquisition(
        &mut self,
        title: String,
        albums: Vec<PlaylistTrack>,
        targets: AlbumTargets,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.open_bulk_request(title, albums, Some(targets), window, cx);
    }

    pub(in crate::ui) fn open_bulk_acquisition(
        &mut self,
        title: String,
        tracks: Vec<PlaylistTrack>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.open_bulk_request(title, tracks, None, window, cx);
    }

    fn open_bulk_request(
        &mut self,
        title: String,
        tracks: Vec<PlaylistTrack>,
        targets: Option<AlbumTargets>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let enqueued = std::time::Instant::now();
        if tracks.len() > 256 {
            self.player.update(cx, |bar, cx| {
                bar.show_notice(crate::tr!("acq.bulk-limit").into(), cx);
            });
            return;
        }
        if tracks.is_empty() {
            return;
        }
        self.open_settings_section(crate::ui::settings::Section::Downloads, window, cx);
        if !self.workspace.on_settings() {
            return;
        }
        let pane = &mut self.acquisition;
        pane.bulk.clear();
        pane.network.cancel();
        pane.discovery.reset();
        pane.request = None;
        pane.search = None;
        pane.search_task = None;
        pane.search_epoch = pane.search_epoch.wrapping_add(1);
        pane.clear_preview();
        pane.jump = true;
        pane.bulk.request = Some((title, tracks.into()));
        let preference = pane.quality_preference.quality();
        self.start_bulk_acquisition(preference, targets, enqueued, cx);
    }

    fn start_bulk_acquisition(
        &mut self,
        preference: QualityPreference,
        targets: Option<AlbumTargets>,
        enqueued: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        let bulk = &mut self.acquisition.bulk;
        let Some((_, tracks)) = bulk.request.as_ref() else {
            return;
        };
        if bulk.task.is_some() {
            return;
        }
        let albums_only = targets.is_some();
        let tracks = tracks.clone();
        if let Some(stop) = bulk.stop.take() {
            stop.store(true, Ordering::Release);
        }
        bulk.generation = bulk.generation.wrapping_add(1);
        let generation = bulk.generation;
        let stop = Arc::new(AtomicBool::new(false));
        bulk.stop = Some(stop.clone());
        bulk.preference = preference;
        bulk.plan = None;
        bulk.open_ready = tracks
            .iter()
            .filter(|track| !track.title.trim().is_empty() || !track.artist.trim().is_empty())
            .count();
        let open_ready = bulk.open_ready;
        bulk.result = None;
        bulk.missing = Vec::new();
        bulk.needs_attention = false;
        let progress = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        bulk.progress = progress.clone();
        bulk.ticker = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let running = view.update(cx, |view, _| view.acquisition.bulk.task.is_some());
                if !matches!(running, Ok(true)) {
                    break;
                }
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        }));
        bulk.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    let profile_dir = profile().ok();
                    let plan = profile_dir
                        .as_ref()
                        .filter(|_| !albums_only)
                        .and_then(|path| {
                            acquisition::plan_collection_offline(path, &tracks, preference, &stop)
                                .ok()
                        });
                    let mut seen = BTreeMap::new();
                    let mut jobs: Vec<(String, crate::acquisition::TorrentSearchQuery)> =
                        Vec::new();
                    for track in tracks.iter() {
                        let artist = track.artist.trim();
                        let album = track.album.as_deref().map(str::trim).unwrap_or("");
                        let title = track.title.trim();
                        let key = if albums_only {
                            track.id.clone()
                        } else {
                            format!(
                                "{}|{}|{}",
                                artist.to_lowercase(),
                                album.to_lowercase(),
                                title.to_lowercase()
                            )
                        };
                        if seen.contains_key(&key) {
                            continue;
                        }
                        let query = crate::acquisition::TorrentSearchQuery {
                            artist: Some(track.artist.clone())
                                .filter(|value| !value.trim().is_empty()),
                            album: track.album.clone().filter(|value| !value.trim().is_empty()),
                            track: bulk_track_title(title, albums_only),
                            edition: None,
                            year: None,
                        };
                        let label = if artist.is_empty() {
                            title.to_owned()
                        } else {
                            format!("{artist} — {title}")
                        };
                        seen.insert(key.clone(), (label, query.clone()));
                        jobs.push((key, query));
                    }
                    let total_jobs = jobs.len();
                    let outcomes = std::sync::Mutex::new(Vec::<(String, String, bool)>::new());
                    let workers = 4usize.min(total_jobs.max(1));
                    let chunks: Vec<Vec<(String, crate::acquisition::TorrentSearchQuery)>> = (0
                        ..workers)
                        .map(|worker| {
                            jobs.iter()
                                .enumerate()
                                .filter(|(index, _)| index % workers == worker)
                                .map(|(_, item)| item.clone())
                                .collect()
                        })
                        .collect();
                    let progress_done = progress.clone();
                    std::thread::scope(|scope| {
                        for chunk in chunks {
                            let outcomes = &outcomes;
                            let progress_done = progress_done.clone();
                            let seen = &seen;
                            let targets = &targets;
                            let stop = &stop;
                            scope.spawn(move || {
                                for (key, query) in chunk {
                                    if stop.load(Ordering::Acquire) {
                                        break;
                                    }
                                    let target = match targets {
                                        Some(albums) => album_target(
                                            albums,
                                            &key,
                                            query.artist.as_deref().unwrap_or_default(),
                                        ),
                                        None => Some((query, Arc::default())),
                                    };
                                    let ok = target.is_some_and(|(query, ids)| {
                                        acquisition::queue_open_download(&query, &ids, enqueued)
                                            .is_ok_and(|job| {
                                                !matches!(
                                                    job.state.as_str(),
                                                    "failed" | "cancelled"
                                                )
                                            })
                                    });
                                    progress_done.fetch_add(1, Ordering::Relaxed);
                                    let label = seen
                                        .get(&key)
                                        .map(|(label, _)| label.clone())
                                        .unwrap_or_default();
                                    if let Ok(mut guard) = outcomes.lock() {
                                        guard.push((key, label, ok));
                                    }
                                }
                            });
                        }
                    });
                    let outcomes = outcomes.into_inner().unwrap_or_default();
                    let mut open = 0usize;
                    let mut missing = Vec::new();
                    for (_, label, ok) in outcomes {
                        if ok {
                            open += 1;
                        } else {
                            missing.push(label);
                        }
                    }
                    missing.sort();
                    let has_closed = !stop.load(Ordering::Acquire)
                        && plan.as_ref().is_some_and(|plan| plan.ready != 0);
                    let closed = match (&plan, &profile_dir) {
                        (Some(plan), Some(path)) if has_closed => {
                            acquisition::confirm_collection_offline(path, plan, true)
                        }
                        _ => Ok(acquisition::OfflineCollectionReport::empty()),
                    };
                    let closed_ok = closed.is_ok();
                    let report =
                        closed.unwrap_or_else(|_| acquisition::OfflineCollectionReport::empty());
                    Ok::<_, String>((
                        plan,
                        report.queued.len(),
                        report.existing,
                        report.skipped,
                        report.needs_attention,
                        closed_ok,
                        open,
                        missing,
                        total_jobs,
                    ))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let bulk = &mut view.acquisition.bulk;
                if bulk.generation == generation {
                    bulk.task = None;
                    bulk.ticker = None;
                    bulk.stop = None;
                    bulk.result = Some(match result {
                        Ok((
                            plan,
                            queued,
                            existing,
                            skipped,
                            attention,
                            closed_ok,
                            open,
                            missing,
                            total_jobs,
                        )) => {
                            let local = plan.as_ref().map_or(0, |plan| plan.local);
                            let unavailable = plan.as_ref().map_or(0, |plan| plan.unavailable);
                            bulk.plan = plan.map(Arc::new);
                            bulk.needs_attention = attention;
                            bulk.missing = missing.clone();
                            if !closed_ok && open == 0 && queued == 0 && open_ready == 0 {
                                (crate::tr!("acq.bulk-queue-failed").into(), Tone::Error)
                            } else {
                                let mut summary = Vec::new();
                                if queued > 0 {
                                    summary.push(crate::trf!("acq.bulk-result", queued));
                                }
                                if existing > 0 {
                                    summary
                                        .push(crate::trf!("acq.bulk-existing", count = existing));
                                }
                                if local > 0 {
                                    summary.push(crate::trf!("acq.bulk-local", count = local));
                                }
                                if unavailable > 0 {
                                    summary.push(crate::trf!(
                                        "acq.bulk-unavailable",
                                        count = unavailable
                                    ));
                                }
                                if skipped > 0 {
                                    summary.push(crate::trf!("acq.bulk-skipped", count = skipped));
                                }
                                if open > 0 {
                                    summary.push(crate::trf!("acq.bulk-open", count = open));
                                }
                                if !missing.is_empty() {
                                    summary.push(crate::trf!(
                                        "acq.bulk-not-found",
                                        count = missing.len()
                                    ));
                                }
                                if summary.is_empty() && total_jobs == 0 {
                                    summary.push(crate::tr!("acq.bulk-plan-failed").to_owned());
                                }
                                (summary.join(" · "), Tone::Neutral)
                            }
                        }
                        Err(_) => (crate::tr!("acq.bulk-queue-failed").into(), Tone::Error),
                    });
                    view.refresh_acquisition(cx);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn acquisition_bulk(&self, _editable: bool, cx: &Context<Self>) -> Option<Div> {
        let bulk = &self.acquisition.bulk;
        let (title, tracks) = bulk.request.as_ref()?;
        Some(
            presentation::subgroup(cx)
                .child(presentation::intro(
                    crate::tr!("acq.bulk-title"),
                    crate::tr!("acq.bulk-checking-title"),
                    cx,
                ))
                .child(presentation::note(
                    crate::trf!("acq.bulk-collection", title = title, count = tracks.len()),
                    cx,
                ))
                .when(bulk.task.is_some(), |panel| {
                    let found = bulk.progress.load(Ordering::Relaxed);
                    panel.child(presentation::note(
                        crate::trf!(
                            "acq.bulk-progress",
                            found = found,
                            total = bulk.open_ready.max(tracks.len())
                        ),
                        cx,
                    ))
                })
                .when_some(bulk.result.as_ref(), |panel, (message, tone)| {
                    panel.child(presentation::state(
                        "acq-bulk-result",
                        message.clone(),
                        *tone,
                        cx,
                    ))
                })
                .when(!bulk.missing.is_empty(), |panel| {
                    panel.child(presentation::note(
                        crate::trf!("acq.bulk-missing", items = bulk.missing.join(", ")),
                        cx,
                    ))
                })
                .when(bulk.needs_attention, |panel| {
                    panel.child(presentation::state(
                        "acq-bulk-attention",
                        crate::tr!("acq.bulk-attention"),
                        Tone::Caution,
                        cx,
                    ))
                })
                .when(bulk.plan.is_some() || bulk.open_ready > 0, |panel| {
                    let plan_ready = bulk.plan.as_ref().map_or(0, |plan| plan.ready);
                    let plan_local = bulk.plan.as_ref().map_or(0, |plan| plan.local);
                    let plan_size = bulk.plan.as_ref().map_or(0, |plan| plan.estimated_bytes);
                    let plan_unavailable = bulk.plan.as_ref().map_or(0, |plan| plan.unavailable);
                    panel
                        .child(presentation::note(
                            crate::trf!("acq.bulk-local", count = plan_local),
                            cx,
                        ))
                        .child(presentation::note(
                            crate::trf!(
                                "acq.bulk-ready",
                                count = plan_ready,
                                size = bytes(plan_size)
                            ),
                            cx,
                        ))
                        .when(bulk.open_ready > 0, |panel| {
                            panel.child(presentation::note(
                                crate::trf!("acq.bulk-open-ready", count = bulk.open_ready),
                                cx,
                            ))
                        })
                        .child(presentation::note(
                            crate::trf!("acq.bulk-unavailable", count = plan_unavailable),
                            cx,
                        ))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::bulk_track_title;

    #[test]
    fn bulk_album_target_does_not_require_a_track_named_after_the_album() {
        assert_eq!(bulk_track_title("Orbit", true), None);
        assert_eq!(bulk_track_title("Orbit", false).as_deref(), Some("Orbit"));
        assert_eq!(bulk_track_title("Amber", false).as_deref(), Some("Amber"));
        assert_eq!(bulk_track_title("  ", false), None);
    }

    #[test]
    fn bulk_album_target_retains_the_selected_pressing() {
        use super::super::{IdentityScheme, ObjectKind, OriginalRequest};
        use super::{AlbumTargets, album_target};
        let mut albums = AlbumTargets::new();
        for (url, mbid) in [
            ("first", "11111111-1111-4111-8111-111111111111"),
            ("second", "22222222-2222-4222-8222-222222222222"),
        ] {
            let mut request = OriginalRequest::new(ObjectKind::Album, "Orbit").unwrap();
            request
                .bind_identity(None, IdentityScheme::ReleaseMbid, mbid)
                .unwrap();
            albums.insert(url.into(), request);
        }
        let (one, a) = album_target(&albums, "first", "Quartz").unwrap();
        let (two, b) = album_target(&albums, "second", "Quartz").unwrap();
        assert_eq!(one, two);
        assert!(one.track.is_none());
        assert_eq!(one.artist.as_deref(), Some("Quartz"));
        assert_ne!(a, b);
        assert!(album_target(&albums, "missing", "Quartz").is_none());
    }
}
