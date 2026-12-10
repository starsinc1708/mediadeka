use gpui::{Context, Div, div, prelude::*};
use guise::{Button, Chip, Size, Variant};

use super::{
    PAGE,
    presentation::{self, Tone},
};
use crate::{
    acquisition::{Action, JobState, Preview, QualityView},
    ui::{MainView, components::glass_control::Material, design_system::controls::ControlVariant},
};

fn action(glass: Material, id: String, label: &'static str, order: isize, active: bool) -> Button {
    ControlVariant::SecondaryButton.text_button(
        Button::new(id, label)
            .variant(Variant::Default)
            .size(Size::Xs)
            .tab_order(order)
            .disabled(!active),
        glass,
    )
}

fn state(state: JobState) -> &'static str {
    match state {
        JobState::Queued => crate::tr!("acq.queued"),
        JobState::Downloading => crate::tr!("acq.downloading"),
        JobState::Paused => crate::tr!("acq.paused"),
        JobState::Verifying => crate::tr!("acq.verifying"),
        JobState::Published => crate::tr!("acq.importing"),
        JobState::Imported => crate::tr!("acq.imported"),
        JobState::Failed => crate::tr!("acq.failed"),
        JobState::Cancelled => crate::tr!("acq.cancelled"),
    }
}

fn version(label: Option<&str>) -> &'static str {
    match label {
        Some("explicit") => "Explicit",
        Some("clean") => "Clean",
        _ => crate::tr!("acq.unknown"),
    }
}

fn quality_line(audio: &QualityView) -> String {
    let locale = crate::localization::active();
    let mut fields = vec![
        audio.codec.to_ascii_uppercase(),
        crate::trf!(
            "acq.hertz",
            value = locale.integer(u64::from(audio.sample_rate_hz))
        ),
    ];
    if let Some(depth) = audio.bit_depth {
        fields.push(crate::trf!("acq.bits", value = depth));
    }
    if let Some(bitrate) = audio.bitrate_bps {
        fields.push(crate::trf!(
            "units.kilobits-per-second",
            value = locale.integer((u64::from(bitrate) + 500) / 1000)
        ));
    }
    fields.push(crate::ui::components::music::time_label(
        audio.duration_ms as f64 / 1000.,
    ));
    fields.push(version(audio.version.as_deref()).into());
    fields.join(" · ")
}

impl MainView {
    pub(in crate::ui) fn acquisition_section(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let editable = interactive && pane.task.is_none();
        presentation::stack()
            .child(presentation::intro(
                crate::tr!("acq.title"),
                crate::tr!("acq.description"),
                cx,
            ))
            .child(
                presentation::actions()
                    .child(
                        action(
                            glass,
                            "acq-open".into(),
                            crate::tr!("acq.choose"),
                            710,
                            editable,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.choose_acquisition(cx))),
                    )
                    .child(
                        action(
                            glass,
                            "acq-refresh".into(),
                            crate::tr!("settings.storage.refresh"),
                            711,
                            editable,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.refresh_acquisition(cx))),
                    ),
            )
            .when_some(pane.preview.as_deref(), |section, preview| {
                section.child(self.acquisition_selection(preview, editable, cx))
            })
            .when(!pane.loaded || pane.jobs.is_empty(), |section| {
                section.child(presentation::note(
                    if !pane.loaded {
                        crate::tr!("settings.storage.pending")
                    } else {
                        crate::tr!("acq.empty")
                    },
                    cx,
                ))
            })
            .children(
                pane.jobs
                    .iter()
                    .skip(pane.job_page * PAGE)
                    .take(PAGE)
                    .enumerate()
                    .map(|(row, job)| {
                        let id = job.id;
                        let mut actions = presentation::actions();
                        let base = 760 + row as isize * 4;
                        for (active, command, suffix, label) in [
                            (
                                matches!(
                                    job.state,
                                    JobState::Queued | JobState::Downloading | JobState::Verifying
                                ),
                                Some(Action::Pause),
                                "pause",
                                crate::tr!("acq.pause"),
                            ),
                            (
                                matches!(job.state, JobState::Paused | JobState::Failed),
                                Some(Action::Resume),
                                "resume",
                                crate::tr!("acq.resume"),
                            ),
                            (
                                matches!(
                                    job.state,
                                    JobState::Paused
                                        | JobState::Queued
                                        | JobState::Downloading
                                        | JobState::Verifying
                                        | JobState::Failed
                                ),
                                Some(Action::Cancel),
                                "cancel",
                                crate::tr!("acq.cancel"),
                            ),
                            (
                                matches!(job.state, JobState::Imported),
                                None,
                                "play",
                                crate::tr!("acq.play"),
                            ),
                        ] {
                            if active {
                                actions = actions.child(
                                    action(
                                        glass,
                                        format!("acq-{suffix}-{id}"),
                                        label,
                                        base,
                                        editable,
                                    )
                                    .on_click(cx.listener(
                                        move |view, _, _, cx| {
                                            view.acquisition_command(id, command, cx)
                                        },
                                    )),
                                );
                            }
                        }
                        let locale = crate::localization::active();
                        let detail = crate::trf!(
                            "acq.progress",
                            state = state(job.state),
                            received = locale.integer(job.received),
                            total = locale.integer(job.bytes)
                        );
                        presentation::stack()
                            .child(div().child(job.label.clone()))
                            .child(presentation::note(detail, cx))
                            .when_some(job.quality.as_ref(), |group, audio| {
                                group
                                    .child(presentation::note(quality_line(audio), cx))
                                    .when(audio.suspected_lossy_source, |group| {
                                        group.child(presentation::note(crate::tr!("acq.lossy"), cx))
                                    })
                            })
                            .when_some(job.error.as_ref(), |group, error| {
                                group.child(presentation::state(
                                    format!("acq-error-{id}"),
                                    error.clone(),
                                    Tone::Error,
                                    cx,
                                ))
                            })
                            .child(actions)
                    }),
            )
            .when(pane.jobs.len() > PAGE, |section| {
                section.child(self.acquisition_pager(
                    false,
                    pane.job_page,
                    pane.jobs.len(),
                    editable,
                    cx,
                ))
            })
            .when_some(pane.notice.as_ref(), |section, (message, tone)| {
                section.child(presentation::state(
                    "acq-notice",
                    message.clone(),
                    *tone,
                    cx,
                ))
            })
    }

    fn acquisition_selection(&self, preview: &Preview, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let mut section = presentation::stack()
            .child(presentation::note(
                crate::trf!("acq.digest", hash = &preview.catalog_digest),
                cx,
            ))
            .child(div().min_w_0().child(pane.pin.clone()));
        let mut sources = presentation::actions();
        for (index, source) in preview.sources.iter().enumerate() {
            let chip = Chip::new(format!("acq-source-{index}"), source.label.clone())
                .size(Size::Xs)
                .tab_order(718)
                .checked(index == pane.source);
            sources = sources.child(chip.when(editable, |chip| {
                chip.on_change(cx.listener(move |view, _, _, cx| {
                    view.acquisition.reset_selection(index);
                    cx.notify();
                }))
            }));
        }
        section = section.child(sources);
        let Some(source) = preview.sources.get(pane.source) else {
            return section;
        };
        let selected = &pane.selected;
        let editable = editable && source.allows_participation;
        section
            .child(presentation::note(
                crate::trf!("acq.rights", authority = &source.authority),
                cx,
            ))
            .child(
                presentation::actions()
                    .child(
                        action(
                            glass,
                            "acq-all".into(),
                            crate::tr!("acq.all"),
                            719,
                            editable && !source.files.is_empty(),
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            let pane = &mut view.acquisition;
                            if let Some(source) = pane
                                .preview
                                .as_ref()
                                .and_then(|preview| preview.sources.get(pane.source))
                            {
                                pane.selected =
                                    source.files.iter().map(|file| file.index).collect();
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        action(
                            glass,
                            "acq-clear".into(),
                            crate::tr!("acq.clear"),
                            720,
                            editable && !selected.is_empty(),
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.acquisition.selected.clear();
                            cx.notify();
                        })),
                    ),
            )
            .children(
                source
                    .files
                    .iter()
                    .skip(pane.file_page * PAGE)
                    .take(PAGE)
                    .enumerate()
                    .map(|(row, file)| {
                        let index = file.index;
                        let label = crate::trf!(
                            "acq.file",
                            name = format!("{} · {}", file.name, version(file.version.as_deref())),
                            bytes = crate::localization::active().integer(file.bytes)
                        );
                        Chip::new(format!("acq-file-{index}"), label)
                            .checked(selected.contains(&index))
                            .size(Size::Sm)
                            .tab_order(721 + row as isize)
                            .when(editable, |chip| {
                                chip.on_change(cx.listener(move |view, _, _, cx| {
                                    let selected = &mut view.acquisition.selected;
                                    if !selected.remove(&index) {
                                        selected.insert(index);
                                    }
                                    cx.notify();
                                }))
                            })
                    }),
            )
            .when(source.files.len() > PAGE, |section| {
                section.child(self.acquisition_pager(
                    true,
                    pane.file_page,
                    source.files.len(),
                    editable,
                    cx,
                ))
            })
            .child(presentation::note(crate::tr!("acq.consent-note"), cx))
            .child(
                presentation::actions()
                    .child(
                        Chip::new("acq-consent", crate::tr!("acq.consent"))
                            .size(Size::Sm)
                            .checked(pane.consent)
                            .tab_order(733)
                            .when(editable, |chip| {
                                chip.on_change(cx.listener(|view, _, _, cx| {
                                    view.acquisition.consent = !view.acquisition.consent;
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(
                        action(
                            glass,
                            "acq-accept".into(),
                            crate::tr!("acq.start"),
                            734,
                            editable && pane.consent && !selected.is_empty(),
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.accept_acquisition(cx))),
                    ),
            )
    }

    fn acquisition_pager(
        &self,
        files: bool,
        page: usize,
        total: usize,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let glass = self.glass_controls(cx);
        let pages = total.div_ceil(PAGE);
        let mut row = presentation::actions().child(presentation::note(
            crate::trf!("acq.pages", page = page + 1, total = pages),
            cx,
        ));
        for (next, label, active) in [
            (false, crate::tr!("acq.prev"), page > 0),
            (true, crate::tr!("acq.next"), page + 1 < pages),
        ] {
            row = row.child(
                action(
                    glass,
                    format!("acq-page-{files}-{next}"),
                    label,
                    if files { 731 } else { 795 },
                    editable && active,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    let target = if files {
                        &mut view.acquisition.file_page
                    } else {
                        &mut view.acquisition.job_page
                    };
                    *target = if next {
                        (page + 1).min(pages - 1)
                    } else {
                        page.saturating_sub(1)
                    };
                    cx.notify();
                })),
            );
        }
        row
    }
}
