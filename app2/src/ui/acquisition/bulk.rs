use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Div, Task, Window, prelude::*};
use guise::{Chip, Size};

use crate::{
    acquisition::{self, OfflineCollectionPlan, preferences::QualityPreference},
    playlist::PlaylistTrack,
    runtime,
    ui::{MainView, settings::offline_storage::bytes},
};

use super::{
    presentation::{self, Tone},
    profile,
    view::action,
};

#[derive(Default)]
pub(super) struct BulkUi {
    generation: u64,
    request: Option<(String, Arc<[PlaylistTrack]>)>,
    plan: Option<Arc<OfflineCollectionPlan>>,
    preference: QualityPreference,
    task: Option<Task<()>>,
    stop: Option<Arc<AtomicBool>>,
    confirming: bool,
    consent: bool,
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

impl MainView {
    pub(in crate::ui) fn open_bulk_acquisition(
        &mut self,
        title: String,
        tracks: Vec<PlaylistTrack>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if tracks.is_empty() || tracks.len() > 256 {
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
        self.plan_bulk_acquisition(preference, cx);
    }

    fn plan_bulk_acquisition(&mut self, preference: QualityPreference, cx: &mut Context<Self>) {
        let bulk = &mut self.acquisition.bulk;
        let Some((_, tracks)) = bulk.request.as_ref() else {
            return;
        };
        if bulk.confirming {
            return;
        }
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
        bulk.consent = false;
        bulk.result = None;
        bulk.needs_attention = false;
        bulk.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || {
                    acquisition::plan_collection_offline(&profile()?, &tracks, preference, &stop)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let bulk = &mut view.acquisition.bulk;
                if bulk.generation == generation {
                    bulk.task = None;
                    bulk.stop = None;
                    match result {
                        Ok(plan) => bulk.plan = Some(Arc::new(plan)),
                        Err(_) => {
                            bulk.result =
                                Some((crate::tr!("acq.bulk-plan-failed").into(), Tone::Error))
                        }
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn confirm_bulk_acquisition(&mut self, cx: &mut Context<Self>) {
        let bulk = &mut self.acquisition.bulk;
        if !bulk.consent || bulk.task.is_some() {
            return;
        }
        let Some(plan) = bulk.plan.take().filter(|plan| plan.ready != 0) else {
            return;
        };
        let local = plan.local;
        let unavailable = plan.unavailable;
        let generation = bulk.generation;
        bulk.consent = false;
        bulk.confirming = true;
        bulk.task = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(move || acquisition::confirm_collection_offline(&profile()?, &plan, true))
                .await;
            let _ = view.update(cx, |view, cx| {
                let bulk = &mut view.acquisition.bulk;
                if bulk.generation == generation {
                    bulk.confirming = false;
                    bulk.task = None;
                    bulk.result = Some(match result {
                        Ok(report) => {
                            bulk.needs_attention = report.needs_attention;
                            let mut summary =
                                vec![crate::trf!("acq.bulk-result", queued = report.queued.len())];
                            if report.existing > 0 {
                                summary.push(crate::trf!(
                                    "acq.bulk-existing",
                                    count = report.existing
                                ));
                            }
                            if local > 0 {
                                summary.push(crate::trf!("acq.bulk-local", count = local));
                            }
                            if unavailable > 0 {
                                summary
                                    .push(crate::trf!("acq.bulk-unavailable", count = unavailable));
                            }
                            if report.skipped > 0 {
                                summary
                                    .push(crate::trf!("acq.bulk-skipped", count = report.skipped));
                            }
                            (summary.join(" · "), Tone::Neutral)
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

    pub(super) fn acquisition_bulk(&self, editable: bool, cx: &Context<Self>) -> Option<Div> {
        let bulk = &self.acquisition.bulk;
        let (title, tracks) = bulk.request.as_ref()?;
        let controls = self.glass_controls(cx);
        let policy_rows = [
            (
                QualityPreference::Maximum,
                crate::tr!("acq.quality-choice-maximum"),
            ),
            (
                QualityPreference::Lossless,
                crate::tr!("acq.quality-choice-lossless"),
            ),
            (
                QualityPreference::SpaceSaver,
                crate::tr!("acq.quality-choice-space"),
            ),
        ];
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
                .child(
                    presentation::actions().children(policy_rows.into_iter().enumerate().map(
                        |(index, (preference, label))| {
                            Chip::new(format!("acq-bulk-quality-{index}"), label)
                                .size(Size::Sm)
                                .tab_order(910 + index as isize)
                                .checked(bulk.preference == preference)
                                .when(editable && !bulk.confirming, |chip| {
                                    chip.on_change(cx.listener(move |view, _, _, cx| {
                                        view.plan_bulk_acquisition(preference, cx);
                                    }))
                                })
                        },
                    )),
                )
                .when(bulk.task.is_some(), |panel| {
                    panel.child(presentation::note(
                        if bulk.confirming {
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
                    let can_confirm = editable && plan.ready != 0 && bulk.task.is_none();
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
                        .when(bulk.preference == QualityPreference::Ask, |panel| {
                            panel.child(presentation::note(crate::tr!("acq.bulk-pick-quality"), cx))
                        })
                        .when(plan.ready != 0, |panel| {
                            panel
                                .child(presentation::note(crate::tr!("acq.music-consent-note"), cx))
                                .child(
                                    Chip::new("acq-bulk-consent", crate::tr!("acq.music-consent"))
                                        .size(Size::Sm)
                                        .tab_order(913)
                                        .checked(bulk.consent)
                                        .when(can_confirm, |chip| {
                                            chip.on_change(cx.listener(|view, _, _, cx| {
                                                let bulk = &mut view.acquisition.bulk;
                                                bulk.consent = !bulk.consent;
                                                cx.notify();
                                            }))
                                        }),
                                )
                                .child(
                                    action(
                                        controls,
                                        "acq-bulk-confirm".into(),
                                        crate::tr!("acq.bulk-download"),
                                        914,
                                        can_confirm && bulk.consent,
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| view.confirm_bulk_acquisition(cx),
                                    )),
                                )
                        })
                }),
        )
    }
}
