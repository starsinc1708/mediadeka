#[path = "catalog_view.rs"]
mod catalog_view;
#[path = "network_view.rs"]
mod network_view;
#[path = "quality_view.rs"]
mod quality_view;
#[path = "search_view.rs"]
mod search_view;

use gpui::{Context, Div, div, prelude::*};
use guise::{Button, Chip, Size, Variant};

use super::{
    PAGE, SelectionScope, may_accept,
    presentation::{self, Tone},
};
use crate::{
    acquisition::{Action, JobState, Preview},
    ui::{MainView, components::glass_control::Material, design_system::controls::ControlVariant},
};

pub(super) fn action(
    glass: Material,
    id: String,
    label: &'static str,
    order: isize,
    active: bool,
) -> Button {
    ControlVariant::SecondaryButton.text_button(
        Button::new(id, label)
            .variant(Variant::Default)
            .size(Size::Xs)
            .tab_order(order)
            .disabled(!active),
        glass,
    )
}

fn shows_transfer_progress(state: JobState) -> bool {
    state == JobState::Downloading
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

impl MainView {
    pub(in crate::ui) fn acquisition_section(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let editable = interactive && pane.task.is_none() && !pane.network.approving;
        presentation::stack()
            .child(self.acquisition_heading(cx))
            .child(presentation::note(crate::tr!("acq.description"), cx))
            .when_some(pane.request.as_ref(), |section, request| {
                section
                    .child(presentation::state(
                        "acq-request-context",
                        request.caption(),
                        Tone::Neutral,
                        cx,
                    ))
                    .child(self.acquisition_search_results(editable, cx))
                    .child(self.acquisition_discovery(interactive, cx))
            })
            .child(self.acquisition_network_catalogs(interactive, cx))
            .when_some(pane.notice.as_ref(), |section, (message, tone)| {
                section.child(presentation::state(
                    "acq-notice",
                    message.clone(),
                    *tone,
                    cx,
                ))
            })
            .when(pane.selected_hit.is_some(), |section| {
                section.when_some(pane.preview.as_deref(), |section, preview| {
                    section
                        .child(self.acquisition_selection_anchor(cx))
                        .child(self.acquisition_selection(preview, editable, cx))
                })
            })
            .child(self.acquisition_catalogs(editable, cx))
            .child(
                presentation::stack()
                    .child(presentation::note(crate::tr!("acq.locator-hint"), cx))
                    .child(div().min_w_0().child(pane.locator.clone()))
                    .child(
                        presentation::actions()
                            .child(
                                action(
                                    glass,
                                    "acq-find-magnet".into(),
                                    crate::tr!("acq.find-magnet"),
                                    709,
                                    editable,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.intake_registered_source(false, cx);
                                    },
                                )),
                            )
                            .child(
                                action(
                                    glass,
                                    "acq-choose-torrent".into(),
                                    crate::tr!("acq.choose-torrent"),
                                    710,
                                    editable,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.intake_registered_source(true, cx);
                                    },
                                )),
                            ),
                    ),
            )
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
            .when(pane.selected_hit.is_none(), |section| {
                section.when_some(pane.preview.as_deref(), |section, preview| {
                    section.child(self.acquisition_selection(preview, editable, cx))
                })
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
                                if job.state == JobState::Failed {
                                    crate::tr!("acq.retry")
                                } else {
                                    crate::tr!("acq.resume")
                                },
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
                        let label = state(job.state);
                        let detail = if shows_transfer_progress(job.state) {
                            crate::trf!(
                                "acq.progress",
                                state = label,
                                received = locale.integer(job.received),
                                total = locale.integer(job.bytes)
                            )
                        } else {
                            label.to_owned()
                        };
                        presentation::stack()
                            .child(div().child(job.label.clone()))
                            .child(presentation::note(detail, cx))
                            .when_some(job.quality.as_ref(), |group, audio| {
                                group
                                    .child(presentation::note(
                                        quality_view::quality_line(audio),
                                        cx,
                                    ))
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
    }

    fn acquisition_selection(&self, preview: &Preview, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let mut section = presentation::stack()
            .child(presentation::note(
                crate::trf!("acq.digest", hash = &preview.catalog_digest),
                cx,
            ))
            .when(pane.preview_pin.is_none(), |section| {
                section
                    .child(div().min_w_0().child(pane.pin.clone()))
                    .child(
                        action(
                            glass,
                            "acq-save-catalog".into(),
                            crate::tr!("acq.catalog-save"),
                            716,
                            editable,
                        )
                        .on_click(cx.listener(|view, _, _, cx| view.store_acquisition_catalog(cx))),
                    )
            });
        if pane.selected_hit.is_none() {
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
        }
        let Some(source) = preview.sources.get(pane.source) else {
            return section;
        };
        let selected = &pane.selected;
        let editable = editable && source.allows_participation;
        let scope = pane.selection_scope();
        let options = quality_view::catalog_options(source, pane.version_policy);
        let visible: Vec<_> = options
            .iter()
            .filter_map(|choice| {
                source
                    .files
                    .iter()
                    .find(|file| file.index == choice.0)
                    .map(|file| (file, choice.1))
            })
            .collect();
        let whole_release = (scope == SelectionScope::ReleaseFiles)
            .then(|| quality_view::whole_release(source, pane.version_policy))
            .flatten();
        let release_matches = whole_release.is_some();
        let selected_fallback = options
            .iter()
            .any(|(index, fallback)| *fallback && selected.contains(index));
        section
            .when_some(pane.picker_summary.as_ref(), |section, summary| {
                let mut detail = vec![summary.title.clone()];
                if !summary.artist.is_empty() {
                    detail.push(summary.artist.clone());
                }
                if let Some(album) = &summary.album
                    && album != &summary.title
                {
                    detail.push(album.clone());
                }
                detail.extend(summary.edition.iter().cloned());
                detail.extend(summary.year.map(|year| year.to_string()));
                let availability = match summary.availability {
                    crate::acquisition::ReleaseAvailability::NotChecked => {
                        crate::tr!("acq.network-availability-unknown")
                    }
                };
                section
                    .child(presentation::note(detail.join(" · "), cx))
                    .child(presentation::note(availability, cx))
            })
            .child(presentation::note(
                crate::trf!("acq.rights", authority = &source.authority),
                cx,
            ))
            .child(self.acquisition_version_policy(editable, cx))
            .child(presentation::note(crate::tr!("acq.format-not-checked"), cx))
            .when(
                scope == SelectionScope::SingleTrack && visible.len() > 1,
                |section| section.child(presentation::note(crate::tr!("acq.track-select-one"), cx)),
            )
            .when(visible.is_empty(), |section| {
                section.child(presentation::note(crate::tr!("acq.no-version-match"), cx))
            })
            .when(selected_fallback, |section| {
                section.child(presentation::note(crate::tr!("acq.version-fallback"), cx))
            })
            .child(
                presentation::actions()
                    .when(scope == SelectionScope::ReleaseFiles, |actions| {
                        actions.child(
                            action(
                                glass,
                                "acq-all".into(),
                                crate::tr!("acq.all"),
                                719,
                                editable && release_matches,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    let pane = &mut view.acquisition;
                                    if let Some(indices) = &whole_release
                                        && pane.selection_scope() == SelectionScope::ReleaseFiles
                                    {
                                        let next = indices.iter().copied().collect();
                                        if pane.selected != next {
                                            pane.selected = next;
                                            pane.consent = false;
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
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
                            view.acquisition.consent = false;
                            cx.notify();
                        })),
                    ),
            )
            .children(
                visible
                    .into_iter()
                    .skip(pane.file_page * PAGE)
                    .take(PAGE)
                    .enumerate()
                    .map(|(row, (file, fallback))| {
                        let index = file.index;
                        let label = crate::trf!(
                            "acq.file",
                            name = format!(
                                "{} · {}",
                                file.name,
                                crate::trf!(
                                    "acq.catalog-version",
                                    version = quality_view::version(file.version.as_deref())
                                )
                            ),
                            bytes = crate::localization::active().integer(file.bytes)
                        );
                        let label = if let Some(format) = file.declared_format {
                            format!(
                                "{label} · {}",
                                crate::trf!("acq.search-format-declared", formats = format.label()),
                            )
                        } else {
                            label
                        };
                        let label = if fallback {
                            crate::trf!("acq.fallback-option", option = label)
                        } else {
                            label
                        };
                        Chip::new(format!("acq-file-{index}"), label)
                            .checked(selected.contains(&index))
                            .size(Size::Sm)
                            .tab_order(721 + row as isize)
                            .when(editable, |chip| {
                                chip.on_change(cx.listener(move |view, _, _, cx| {
                                    let pane = &mut view.acquisition;
                                    pane.selection_scope().toggle(&mut pane.selected, index);
                                    pane.consent = false;
                                    cx.notify();
                                }))
                            })
                    }),
            )
            .when(options.len() > PAGE, |section| {
                section.child(self.acquisition_pager(
                    true,
                    pane.file_page,
                    options.len(),
                    editable,
                    cx,
                ))
            })
            .child(presentation::note(
                if pane.preview_pin.is_some() {
                    crate::tr!("acq.consent-saved")
                } else {
                    crate::tr!("acq.consent-note")
                },
                cx,
            ))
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
                            may_accept(
                                !editable,
                                pane.consent,
                                !scope.accepts(selected.len()),
                                source.allows_participation,
                            ),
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

#[cfg(test)]
mod tests {
    use super::{JobState, shows_transfer_progress};

    #[test]
    fn only_a_running_transfer_displays_received_bytes() {
        for state in [
            JobState::Queued,
            JobState::Paused,
            JobState::Verifying,
            JobState::Published,
            JobState::Imported,
            JobState::Failed,
            JobState::Cancelled,
        ] {
            assert!(!shows_transfer_progress(state), "{state:?}");
        }
        assert!(shows_transfer_progress(JobState::Downloading));
    }
}
