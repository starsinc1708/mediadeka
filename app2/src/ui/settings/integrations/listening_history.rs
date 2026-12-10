use gpui::{Context, Div, div, prelude::*, px};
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
    pub(super) fn listenbrainz_history_controls(&self, interactive: bool, cx: &Context<Self>) -> Div {
        let integrations = self.integrations.read(cx);
        let consent = integrations.preferences().consent(Service::ListenBrainz);
        let busy = integrations.history_busy();
        let reading = integrations.history_reading();
        let permitted = interactive && !busy;
        let glass = self.glass_controls(cx);
        let snapshot = if consent.remote_reads { integrations.history_snapshot() } else { None };
        let history = snapshot.map(|(rows, _)| rows);
        let stale = snapshot.is_some_and(|(_, stale)| stale);
        let read_note = if consent.remote_reads { integrations.history_read_note() } else { None };
        let empty = match (consent.remote_reads, history) {
            (false, _) => Some(crate::tr!("settings.integration.history-read-off")),
            (true, Some([])) if !stale => Some(crate::tr!("settings.integration.history-empty")),
            (true, None) if !busy && read_note.is_none() => {
                Some(crate::tr!("settings.integration.history-not-loaded"))
            }
            _ => None,
        };
        let read = presentation::stack()
            .child(self.integration_switch(
                ("settings-listenbrainz-read-consent", crate::tr!("settings.integration.listenbrainz-read-consent"), 765),
                consent.remote_reads,
                interactive,
                |prefs| &mut prefs.consent_slot(Service::ListenBrainz).remote_reads,
                cx,
            ))
            .child(presentation::actions().child(action(
                "settings-listenbrainz-read",
                if history.is_some() {
                    crate::tr!("settings.integration.history-refresh")
                } else {
                    crate::tr!("settings.integration.listenbrainz-read")
                },
                766,
                permitted && consent.remote_reads,
                glass,
                ControlVariant::SecondaryButton,
            ).on_click(cx.listener(|view, _, _, cx| {
                view.integrations.update(cx, |state, cx| state.read_history(true, cx))
            }))))
            .when(reading && consent.remote_reads, |group| {
                group.child(presentation::state(
                    "settings-listenbrainz-history-busy",
                    if history.is_some() {
                        crate::tr!("settings.integration.history-read-refreshing")
                    } else {
                        crate::tr!("settings.integration.history-read-loading")
                    },
                    StateTone::Neutral,
                    cx,
                ))
            })
            .when_some(read_note, |group, message| group.child(presentation::state(
                "settings-listenbrainz-read-note",
                message,
                StateTone::Caution,
                cx,
            )))
            .when(stale, |group| group.child(presentation::state(
                "settings-listenbrainz-snapshot-stale",
                crate::tr!("settings.integration.history-snapshot-stale"),
                StateTone::Caution,
                cx,
            )))
            .when_some(empty, |group, message| group.child(presentation::note(message, cx)))
            .when_some(history.filter(|items| !items.is_empty()), |group, items| {
                let count = crate::localization::active().integer(items.len() as u64);
                group.child(presentation::stack()
                    .gap(px(space::XS))
                    .child(presentation::state(
                        "settings-listenbrainz-remote-preview",
                        crate::trf!("settings.integration.listenbrainz-read-count", count),
                        StateTone::Neutral,
                        cx,
                    ))
                    .children(items.iter().take(8).map(|listen| {
                        let stamp = chrono::DateTime::from_timestamp(listen.listened_at, 0)
                            .map(|at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
                        div().min_w_0().flex().flex_wrap().justify_between().gap(px(space::SM))
                            .text_size(px(text::CAPTION))
                            .child(div().min_w_0().child(format!("{} · {}", listen.artist, listen.title)))
                            .when_some(stamp, |row, stamp| row.child(
                                div().flex_none().text_color(theme(cx).dimmed()).child(stamp)
                            ))
                    })))
            });
        let publication = presentation::stack()
            .child(self.integration_switch(
                ("settings-listenbrainz-export-consent", crate::tr!("settings.integration.listenbrainz-export-consent"), 767),
                consent.publish_history,
                interactive,
                |prefs| &mut prefs.consent_slot(Service::ListenBrainz).publish_history,
                cx,
            ))
            .child(presentation::note(crate::tr!("settings.integration.history-publication-details"), cx))
            .child(presentation::actions()
                .child(action(
                    "settings-listenbrainz-export", crate::tr!("settings.integration.listenbrainz-export"), 768,
                    permitted && consent.publish_history, glass, ControlVariant::SecondaryButton,
                ).on_click(cx.listener(|view, _, _, cx| {
                    view.integrations.update(cx, |state, cx| state.export_history(cx))
                })))
                .child(action(
                    "settings-listenbrainz-queue", crate::tr!("settings.integration.listenbrainz-queue"), 769,
                    permitted, glass, ControlVariant::TextAction,
                ).on_click(cx.listener(|view, _, _, cx| {
                    view.integrations.update(cx, |state, cx| state.queue_summary(false, cx))
                })))
                .child(action(
                    "settings-listenbrainz-clear-queue",
                    if integrations.confirm_queue_clear() {
                        crate::tr!("settings.integration.listenbrainz-queue-confirm")
                    } else {
                        crate::tr!("settings.integration.listenbrainz-queue-clear")
                    },
                    770, permitted, glass, ControlVariant::TextAction,
                ).on_click(cx.listener(|view, _, _, cx| {
                    view.integrations.update(cx, |state, cx| state.queue_summary(true, cx))
                }))));
        presentation::subgroup(cx)
            .child(presentation::intro(
                crate::tr!("settings.integration.history-heading"),
                crate::tr!("settings.integration.history-description"),
                cx,
            ))
            .child(read)
            .child(publication)
            .when(busy && !reading, |group| group.child(presentation::state(
                "settings-listenbrainz-history-busy",
                crate::tr!("settings.integration.history-busy"),
                StateTone::Caution,
                cx,
            )))
            .when_some(integrations.history_operation_note(), |group, (message, warning)| {
                group.child(presentation::state(
                    "settings-listenbrainz-history-note",
                    message,
                    if warning { StateTone::Caution } else { StateTone::Neutral },
                    cx,
                ))
            })
    }
}
