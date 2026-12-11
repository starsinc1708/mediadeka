use gpui::{Context, Div, FontWeight, Role, accesskit::Live, div, prelude::*, px};
use guise::theme;

use crate::{
    integrations::Service,
    ui::{
        MainView,
        design_system::controls::ControlVariant,
        fluid_glass::tokens::{space, text},
    },
};

use super::{StateTone, action, presentation};

impl MainView {
    pub(super) fn listenbrainz_history_controls(
        &self,
        interactive: bool,
        cx: &Context<Self>,
    ) -> Div {
        let integrations = self.integrations.read(cx);
        let consent = integrations.preferences().consent(Service::ListenBrainz);
        let read_permitted = integrations.history_read_permitted();
        let busy = integrations.history_busy();
        let reading = integrations.history_reading();
        let permitted = interactive && !busy;
        let glass = self.glass_controls(cx);
        let snapshot = integrations.history_snapshot();
        let history = snapshot.map(|(rows, _)| rows);
        let stale = snapshot.is_some_and(|(_, stale)| stale);
        let read_note = if read_permitted {
            integrations.history_read_note()
        } else {
            None
        };
        let summary = history.and_then(|items| {
            if items.is_empty() {
                (!stale).then(|| crate::tr!("settings.integration.history-empty").to_owned())
            } else {
                let count = crate::localization::active().integer(items.len() as u64);
                Some(crate::trf!(
                    "settings.integration.listenbrainz-read-count",
                    count
                ))
            }
        });
        let stale_label = crate::tr!("settings.integration.history-snapshot-stale");
        let (status, tone) = if !read_permitted {
            (
                crate::tr!("settings.integration.history-read-off").to_owned(),
                StateTone::Neutral,
            )
        } else if reading {
            let label = if history.is_some() {
                crate::tr!("settings.integration.history-read-refreshing")
            } else {
                crate::tr!("settings.integration.history-read-loading")
            };
            (label.to_owned(), StateTone::Neutral)
        } else if let Some(message) = read_note {
            let label = if stale {
                format!("{message} {stale_label}")
            } else {
                message
            };
            (label, StateTone::Caution)
        } else if stale {
            (stale_label.to_owned(), StateTone::Caution)
        } else {
            let label = summary.clone().unwrap_or_else(|| {
                crate::tr!("settings.integration.history-not-loaded").to_owned()
            });
            (label, StateTone::Neutral)
        };
        let read = presentation::stack()
            .child(self.integration_switch(
                (
                    "settings-listenbrainz-read-consent",
                    crate::tr!("settings.integration.listenbrainz-read-consent"),
                    765,
                ),
                consent.remote_reads,
                interactive,
                |prefs| &mut prefs.consent_slot(Service::ListenBrainz).remote_reads,
                cx,
            ))
            .child(
                presentation::actions().child(
                    action(
                        "settings-listenbrainz-read",
                        if history.is_some() {
                            crate::tr!("settings.integration.history-refresh")
                        } else {
                            crate::tr!("settings.integration.listenbrainz-read")
                        },
                        766,
                        permitted && read_permitted,
                        glass,
                        ControlVariant::SecondaryButton,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.integrations
                            .update(cx, |state, cx| state.read_history(true, cx))
                    })),
                ),
            )
            .child(
                presentation::state("settings-listenbrainz-read-status", status, tone, cx)
                    .a11y_synthetic_children(|tree| tree.parent_node().set_live(Live::Polite)),
            )
            .when(reading || stale, |group| {
                group.when_some(summary, |group, label| {
                    group.child(presentation::note(label, cx))
                })
            })
            .when_some(history.filter(|items| !items.is_empty()), |group, items| {
                group.child(
                    presentation::stack()
                        .id("settings-listenbrainz-history-preview")
                        .role(Role::List)
                        .gap(px(space::SM))
                        .children(items.iter().take(8).enumerate().map(|(index, listen)| {
                            let stamp = chrono::DateTime::from_timestamp(listen.listened_at, 0)
                                .map(|at| {
                                    at.with_timezone(&chrono::Local)
                                        .format("%Y-%m-%d %H:%M")
                                        .to_string()
                                });
                            let label = format!("{} · {}", listen.title, listen.artist);
                            div()
                                .id(("settings-listenbrainz-listen", index))
                                .role(Role::ListItem)
                                .aria_label(label.clone())
                                .tooltip(guise::tooltip(label))
                                .flex()
                                .min_w_0()
                                .items_start()
                                .gap(px(space::SM))
                                .text_size(px(text::CAPTION))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(listen.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(theme(cx).dimmed())
                                                .child(listen.artist.clone()),
                                        ),
                                )
                                .when_some(stamp, |row, stamp| {
                                    row.aria_description(stamp.clone()).child(
                                        div()
                                            .flex_none()
                                            .text_color(theme(cx).dimmed())
                                            .child(stamp),
                                    )
                                })
                        })),
                )
            });
        let publication = presentation::stack()
            .child(self.integration_switch(
                (
                    "settings-listenbrainz-export-consent",
                    crate::tr!("settings.integration.listenbrainz-export-consent"),
                    767,
                ),
                consent.publish_history,
                interactive,
                |prefs| &mut prefs.consent_slot(Service::ListenBrainz).publish_history,
                cx,
            ))
            .child(presentation::note(
                crate::tr!("settings.integration.history-publication-details"),
                cx,
            ))
            .child(
                presentation::actions()
                    .child(
                        action(
                            "settings-listenbrainz-export",
                            crate::tr!("settings.integration.listenbrainz-export"),
                            768,
                            permitted && integrations.history_export_permitted(),
                            glass,
                            ControlVariant::SecondaryButton,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.integrations
                                .update(cx, |state, cx| state.export_history(cx))
                        })),
                    )
                    .child(
                        action(
                            "settings-listenbrainz-queue",
                            crate::tr!("settings.integration.listenbrainz-queue"),
                            769,
                            permitted,
                            glass,
                            ControlVariant::TextAction,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.integrations
                                .update(cx, |state, cx| state.queue_summary(false, cx))
                        })),
                    )
                    .child(
                        action(
                            "settings-listenbrainz-clear-queue",
                            if integrations.confirm_queue_clear() {
                                crate::tr!("settings.integration.listenbrainz-queue-confirm")
                            } else {
                                crate::tr!("settings.integration.listenbrainz-queue-clear")
                            },
                            770,
                            permitted,
                            glass,
                            ControlVariant::TextAction,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.integrations
                                .update(cx, |state, cx| state.queue_summary(true, cx))
                        })),
                    ),
            );
        presentation::subgroup(cx)
            .child(presentation::intro(
                crate::tr!("settings.integration.history-heading"),
                crate::tr!("settings.integration.history-description"),
                cx,
            ))
            .child(read)
            .child(publication)
            .when(busy && !reading, |group| {
                group.child(presentation::state(
                    "settings-listenbrainz-history-busy",
                    crate::tr!("settings.integration.history-busy"),
                    StateTone::Caution,
                    cx,
                ))
            })
            .when_some(
                integrations.history_operation_note(),
                |group, (message, warning)| {
                    group.child(presentation::state(
                        "settings-listenbrainz-history-note",
                        message,
                        if warning {
                            StateTone::Caution
                        } else {
                            StateTone::Neutral
                        },
                        cx,
                    ))
                },
            )
    }
}
