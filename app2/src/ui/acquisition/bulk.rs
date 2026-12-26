use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{Context, Div, Task, Window, prelude::*};

use crate::{
    acquisition::{self, OfflineCollectionPlan, OfflineCollectionReport},
    playlist::PlaylistTrack,
    runtime,
    ui::{MainView, settings::offline_storage::bytes},
};

use super::{
    OriginalRequest, PAGE,
    presentation::{self, Tone},
    profile,
    view::action,
};

#[derive(Default)]
pub(super) struct BulkUi {
    generation: u64,
    request: Option<(String, Arc<[PlaylistTrack]>)>,
    plan: Option<Arc<OfflineCollectionPlan>>,
    targets: Option<AlbumTargets>,
    page: usize,
    task: Option<Task<()>>,
    stop: Option<Arc<AtomicBool>>,
    result: Option<(String, Tone)>,
    needs_attention: bool,
}

impl BulkUi {
    pub(super) fn clear(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::Release);
        }
        let generation = self.generation.wrapping_add(1);
        *self = Self {
            generation,
            ..Self::default()
        };
    }
}

type AlbumTargets = BTreeMap<String, OriginalRequest>;

fn album_target(targets: &AlbumTargets, url: &str, artist: &str) -> Option<OriginalRequest> {
    let mut request = targets.get(url)?.clone();
    if request.artist.is_none() {
        request.artist = super::search_field(artist);
    }
    Some(request)
}

fn bulk_target(track: &PlaylistTrack, albums: Option<&AlbumTargets>) -> Option<OriginalRequest> {
    match albums {
        Some(targets) => album_target(targets, &track.id, &track.artist),
        None => OriginalRequest::from_track(track),
    }
}

fn report_message(report: &OfflineCollectionReport) -> String {
    let mut summary = vec![crate::trf!("acq.bulk-result", queued = report.queued.len())];
    if report.existing > 0 {
        summary.push(crate::trf!("acq.bulk-existing", count = report.existing));
    }
    if report.skipped > 0 {
        summary.push(crate::trf!("acq.bulk-skipped", count = report.skipped));
    }
    summary.join(" · ")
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
        if !self.workspace.on_settings() || self.is_settings_login() || self.soloist.is_open() {
            return;
        }
        let pane = &mut self.acquisition;
        pane.bulk.clear();
        pane.notice_epoch = pane.notice_epoch.wrapping_add(1);
        pane.notice = None;
        pane.network.cancel();
        pane.network.state = None;
        pane.request = None;
        pane.search = None;
        pane.search_task = None;
        pane.search_epoch = pane.search_epoch.wrapping_add(1);
        pane.clear_preview();
        pane.jump = true;
        pane.queue_jump = false;
        let tracks: Arc<[PlaylistTrack]> = tracks.into();
        let bulk = &mut pane.bulk;
        bulk.request = Some((title, tracks.clone()));
        bulk.targets = targets;
        if let Some(albums) = &bulk.targets {
            if let Some(request) = tracks
                .iter()
                .find_map(|track| bulk_target(track, Some(albums)))
            {
                self.show_registered_originals(request, cx);
            } else {
                bulk.result = Some((crate::tr!("acq.music-options-empty").into(), Tone::Neutral));
                cx.notify();
            }
            return;
        }
        let preference = pane.quality_preference.quality();
        let generation = bulk.generation;
        let stop = Arc::new(AtomicBool::new(false));
        bulk.stop = Some(stop.clone());
        bulk.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    acquisition::plan_collection_offline(&profile()?, &tracks, preference, &stop)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let bulk = &mut view.acquisition.bulk;
                if bulk.generation != generation {
                    return;
                }
                bulk.task = None;
                bulk.stop = None;
                match result {
                    Ok(plan) => bulk.plan = Some(Arc::new(plan)),
                    Err(_) => {
                        bulk.result = Some((crate::tr!("acq.bulk-plan-failed").into(), Tone::Error))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn confirm_bulk_acquisition(&mut self, generation: u64, cx: &mut Context<Self>) {
        let bulk = &mut self.acquisition.bulk;
        if bulk.generation != generation || bulk.task.is_some() {
            return;
        }
        let Some(plan) = bulk.plan.clone().filter(|plan| plan.ready > 0) else {
            return;
        };
        bulk.result = None;
        bulk.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || acquisition::confirm_collection_offline(&profile()?, &plan, true))
                .await;
            let _ = view.update(cx, |view, cx| {
                let bulk = &mut view.acquisition.bulk;
                if bulk.generation != generation {
                    return;
                }
                bulk.task = None;
                bulk.result = Some(match result {
                    Ok(report) => {
                        bulk.plan = None;
                        bulk.needs_attention = report.needs_attention;
                        (report_message(&report), Tone::Neutral)
                    }
                    Err(_) => (crate::tr!("acq.bulk-queue-failed").into(), Tone::Error),
                });
                view.refresh_acquisition(cx);
            });
        }));
        cx.notify();
    }

    pub(super) fn acquisition_bulk(&self, editable: bool, cx: &Context<Self>) -> Option<Div> {
        let bulk = &self.acquisition.bulk;
        let (title, tracks) = bulk.request.as_ref()?;
        let generation = bulk.generation;
        let glass = self.glass_controls(cx);
        let page = bulk.page;
        let pages = tracks.len().div_ceil(PAGE);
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
                    panel.child(presentation::note(
                        if bulk.plan.is_some() {
                            crate::tr!("acq.bulk-queuing")
                        } else {
                            crate::tr!("acq.bulk-checking")
                        },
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
                .when(bulk.needs_attention, |panel| {
                    panel.child(presentation::state(
                        "acq-bulk-attention",
                        crate::tr!("acq.bulk-attention"),
                        Tone::Caution,
                        cx,
                    ))
                })
                .when_some(bulk.plan.as_ref(), |panel, plan| {
                    panel
                        .child(presentation::note(
                            crate::trf!("acq.bulk-local", count = plan.local),
                            cx,
                        ))
                        .child(presentation::note(
                            crate::trf!(
                                "acq.bulk-ready",
                                count = plan.ready,
                                size = bytes(plan.estimated_bytes)
                            ),
                            cx,
                        ))
                        .child(presentation::note(
                            crate::trf!("acq.bulk-unavailable", count = plan.unavailable),
                            cx,
                        ))
                        .when(plan.ready > 0, |panel| {
                            panel.child(
                                action(
                                    glass,
                                    "acq-bulk-download".into(),
                                    crate::tr!("acq.bulk-download"),
                                    710,
                                    editable && bulk.task.is_none(),
                                )
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.confirm_bulk_acquisition(generation, cx)
                                    },
                                )),
                            )
                        })
                })
                .children(tracks.iter().enumerate().skip(page * PAGE).take(PAGE).map(
                    |(index, track)| {
                        let request = bulk_target(track, bulk.targets.as_ref());
                        let label = if track.artist.is_empty() {
                            track.title.clone()
                        } else {
                            crate::trf!(
                                "acq.search-result",
                                title = &track.title,
                                artist = &track.artist
                            )
                        };
                        presentation::actions()
                            .child(presentation::note(label, cx))
                            .child(
                                action(
                                    glass,
                                    format!("acq-bulk-find-{index}"),
                                    crate::tr!("acq.find-magnet"),
                                    711 + (index % PAGE) as isize,
                                    editable && request.is_some(),
                                )
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        if view.acquisition.bulk.generation == generation
                                            && let Some(request) = request.clone()
                                        {
                                            view.show_registered_originals(request, cx);
                                        }
                                    },
                                )),
                            )
                    },
                ))
                .when(pages > 1, |panel| {
                    panel.child(presentation::actions().children([false, true].map(|next| {
                        let enabled = if next { page + 1 < pages } else { page > 0 };
                        action(
                            glass,
                            format!("acq-bulk-page-{next}"),
                            if next {
                                crate::tr!("acq.next")
                            } else {
                                crate::tr!("acq.prev")
                            },
                            720,
                            editable && enabled,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if enabled && view.acquisition.bulk.generation == generation {
                                view.acquisition.bulk.page = if next { page + 1 } else { page - 1 };
                                cx.notify();
                            }
                        }))
                    })))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bulk_album_target_does_not_require_a_track_named_after_the_album() {
        use super::super::{ObjectKind, OriginalRequest};
        let album = OriginalRequest::new(ObjectKind::Album, "Orbit").unwrap();
        assert_eq!(album.query().track, None);
        for title in ["Orbit", "Amber"] {
            let track = OriginalRequest::new(ObjectKind::Track, title).unwrap();
            assert_eq!(track.query().track.as_deref(), Some(title));
        }
        assert!(OriginalRequest::new(ObjectKind::Track, "  ").is_none());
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
        let one = album_target(&albums, "first", "Quartz").unwrap();
        let two = album_target(&albums, "second", "Quartz").unwrap();
        assert_eq!(one.query(), two.query());
        assert!(one.query().track.is_none());
        assert_eq!(one.query().artist.as_deref(), Some("Quartz"));
        assert_ne!(one.ids, two.ids);
        assert!(album_target(&albums, "missing", "Quartz").is_none());
    }
}
