#[path = "catalog_view.rs"]
mod catalog_view;
#[path = "downloads_view.rs"]
mod downloads_view;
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
    acquisition::Preview,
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

impl MainView {
    pub(in crate::ui) fn acquisition_section(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let editable = interactive && pane.task.is_none() && !pane.network.approving;
        presentation::stack()
            .child(self.acquisition_heading(cx))
            .child(presentation::note(crate::tr!("acq.music-intro"), cx))
            .child(self.acquisition_quality_preferences(editable, cx))
            .children(self.acquisition_bulk(editable, cx))
            .when_some(pane.request.as_ref(), |section, request| {
                section
                    .child(presentation::state(
                        "acq-request-context",
                        request.caption(),
                        Tone::Neutral,
                        cx,
                    ))
                    .child(self.acquisition_search_results(editable, cx))
                    .children(self.acquisition_index_options(editable, cx))
                    .children(self.acquisition_connected_catalog_options(editable, cx))
            })
            .child(self.acquisition_sources(editable, false, cx))
            .when(pane.preview.is_some(), |section| {
                section.child(self.acquisition_selection_anchor(cx))
            })
            .when_some(pane.notice.as_ref(), |section, (message, tone)| {
                let message = if matches!(tone, Tone::Error)
                    && !pane.technical_details
                    && !pane.manual_sources
                {
                    crate::tr!("acq.music-action-failed").to_owned()
                } else {
                    message.clone()
                };
                section.child(presentation::state("acq-notice", message, *tone, cx))
            })
            .when_some(pane.preview.as_deref(), |section, preview| {
                section.child(self.acquisition_selection(preview, editable, cx))
            })
            .child(self.acquisition_queue(editable, cx))
    }

    pub(in crate::ui) fn acquisition_advanced_settings(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        let pane = &self.acquisition;
        let editable = interactive && pane.task.is_none() && !pane.network.approving;
        presentation::subgroup(cx)
            .child(presentation::note(crate::tr!("acq.description"), cx))
            .when(pane.request.is_some(), |section| {
                section.child(self.acquisition_discovery(interactive, cx))
            })
            .child(self.acquisition_network_catalogs(interactive, cx))
            .child(self.acquisition_sources(editable, true, cx))
            .when(pane.preview.is_some(), |section| {
                section.child(self.acquisition_selection_anchor(cx))
            })
            .when_some(pane.notice.as_ref(), |section, (message, tone)| {
                section.child(presentation::state(
                    "acq-notice",
                    message.clone(),
                    *tone,
                    cx,
                ))
            })
            .when_some(pane.preview.as_deref(), |section, preview| {
                section.child(self.acquisition_selection(preview, editable, cx))
            })
            .child(self.acquisition_queue(editable, cx))
            .child(
                action(
                    self.glass_controls(cx),
                    "acq-refresh".into(),
                    crate::tr!("settings.storage.refresh"),
                    711,
                    editable,
                )
                .on_click(cx.listener(|view, _, _, cx| view.refresh_acquisition(cx))),
            )
    }

    fn acquisition_sources(&self, editable: bool, advanced: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let expanded = pane.manual_sources;
        let actions = presentation::actions()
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
            .when(!advanced, |row| {
                let label = if expanded {
                    crate::tr!("acq.hide-manual-sources")
                } else {
                    crate::tr!("acq.manual-sources")
                };
                row.child(
                    action(glass, "acq-manual-sources".into(), label, 710, editable).on_click(
                        cx.listener(move |view, _, _, cx| {
                            view.acquisition.manual_sources = !expanded;
                            cx.notify();
                        }),
                    ),
                )
            });
        presentation::stack()
            .child(actions)
            .when(advanced || expanded, |section| {
                section.child(self.acquisition_manual_sources(editable, cx))
            })
            .when(advanced || !pane.catalogs.is_empty(), |section| {
                section.child(self.acquisition_catalogs(editable, advanced, cx))
            })
    }

    fn acquisition_manual_sources(&self, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        presentation::subgroup(cx)
            .child(presentation::note(crate::tr!("acq.locator-hint"), cx))
            .child(div().min_w_0().child(pane.locator.clone()))
            .child(
                presentation::actions()
                    .child(
                        action(
                            glass,
                            "acq-find-magnet".into(),
                            crate::tr!("acq.find-magnet"),
                            711,
                            editable,
                        )
                        .on_click(
                            cx.listener(|view, _, _, cx| view.intake_registered_source(false, cx)),
                        ),
                    )
                    .child(
                        action(
                            glass,
                            "acq-choose-torrent".into(),
                            crate::tr!("acq.choose-torrent"),
                            712,
                            editable,
                        )
                        .on_click(
                            cx.listener(|view, _, _, cx| view.intake_registered_source(true, cx)),
                        ),
                    ),
            )
            .child(self.acquisition_catalog_export(editable, cx))
    }

    fn acquisition_selection(&self, preview: &Preview, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let glass = self.glass_controls(cx);
        let manual = pane.selected_hit.is_none();
        let mut section = presentation::subgroup(cx)
            .child(presentation::note(crate::tr!("acq.music-picker"), cx))
            .when(manual || pane.technical_details, |section| {
                section.child(presentation::note(
                    crate::trf!("acq.digest", hash = &preview.catalog_digest),
                    cx,
                ))
            })
            .when(manual && pane.preview_pin.is_none(), |section| {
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
        if manual {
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
                    .when(pane.technical_details, |section| {
                        section.child(presentation::note(availability, cx))
                    })
            })
            .child(self.acquisition_version_policy(editable, cx))
            .children(self.acquisition_recommendation(source, editable, cx))
            .child(presentation::note(crate::tr!("acq.music-quality-note"), cx))
            .when(
                scope == SelectionScope::SingleTrack && visible.len() > 1,
                |section| section.child(presentation::note(crate::tr!("acq.track-select-one"), cx)),
            )
            .when(
                selected.is_empty()
                    && matches!(
                        pane.version_policy,
                        crate::acquisition::quality::selection::VersionPolicy::Prefer(_)
                    )
                    && !options.is_empty()
                    && options.iter().all(|(_, fallback)| *fallback),
                |section| {
                    section.child(presentation::note(
                        crate::tr!("acq.version-no-preferred"),
                        cx,
                    ))
                },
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
                        let label =
                            quality_view::file_label(file, manual || pane.technical_details);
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
            .when(!selected.is_empty(), |section| {
                let bytes = source
                    .files
                    .iter()
                    .filter(|file| selected.contains(&file.index))
                    .fold(0_u64, |total, file| total.saturating_add(file.bytes));
                section.child(presentation::note(
                    crate::trf!(
                        "acq.music-selection-total",
                        count = selected.len(),
                        size = quality_view::size(bytes)
                    ),
                    cx,
                ))
            })
            .child(presentation::note(
                crate::trf!("acq.rights", authority = &source.authority),
                cx,
            ))
            .when_some(preview.owned_http.as_ref(), |section, origin| {
                section
                    .child(presentation::note(
                        crate::trf!(
                            "acq.http-origin",
                            recording = &origin.recording,
                            edition = source.edition.as_deref().unwrap_or_default(),
                            url = &origin.url
                        ),
                        cx,
                    ))
                    .when(!source.allows_participation, |section| {
                        section.child(presentation::state(
                            "acq-http-unavailable",
                            crate::tr!("acq.http-unavailable"),
                            Tone::Caution,
                            cx,
                        ))
                    })
            })
            .child(presentation::note(
                if preview.owned_http.is_some() {
                    crate::tr!("acq.http-consent-note")
                } else if !manual {
                    crate::tr!("acq.music-consent-note")
                } else if pane.preview_pin.is_some() {
                    crate::tr!("acq.consent-saved")
                } else {
                    crate::tr!("acq.consent-note")
                },
                cx,
            ))
            .child(
                presentation::actions()
                    .child(
                        Chip::new(
                            "acq-consent",
                            if preview.owned_http.is_some() {
                                crate::tr!("acq.http-consent")
                            } else if manual {
                                crate::tr!("acq.consent")
                            } else {
                                crate::tr!("acq.music-consent")
                            },
                        )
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
                        ControlVariant::PrimaryButton
                            .text_button(
                                Button::new("acq-accept", crate::tr!("acq.music-download"))
                                    .variant(Variant::Default)
                                    .size(Size::Sm)
                                    .tab_order(734)
                                    .disabled(!may_accept(
                                        !editable,
                                        pane.consent,
                                        !scope.accepts(selected.len()),
                                        source.allows_participation,
                                    )),
                                glass,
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
