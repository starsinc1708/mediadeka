use gpui::{Context, Div, FontWeight, Role, div, prelude::*};
use guise::{Progress, Size};

use crate::{
    acquisition::{Action, JobFailure, JobState, JobView, OpenDownload},
    runtime,
    ui::{MainView, settings::offline_storage::bytes},
};

use super::super::queue_snapshot::QueueStatus;
use super::{
    PAGE, action,
    presentation::{self, Tone},
    quality_view,
};

fn open_status(item: &OpenDownload) -> (&'static str, Tone) {
    match item.state.as_str() {
        "queued" => status(JobState::Queued),
        "searching" => (crate::tr!("acq.open-searching"), Tone::Neutral),
        "resolving" => (crate::tr!("acq.open-resolving"), Tone::Neutral),
        "downloading" => status(JobState::Downloading),
        "paused" => status(JobState::Paused),
        "verifying" => status(JobState::Verifying),
        "importing" => status(JobState::Published),
        "finished" if item.imported => status(JobState::Imported),
        "finished" => (crate::tr!("acq.open-unconfirmed"), Tone::Caution),
        "cancelled" => status(JobState::Cancelled),
        "failed" => (
            match item.reason.as_deref() {
                Some("not_found") => crate::tr!("acq.open-not-found"),
                Some("timeout") => crate::tr!("acq.open-timeout"),
                Some("search") => crate::tr!("acq.open-search-failed"),
                Some("stalled") => crate::tr!("acq.open-stalled"),
                Some("transfer") => crate::tr!("acq.open-transfer-failed"),
                Some("import") => crate::tr!("acq.download-import-failed"),
                Some("storage") => crate::tr!("acq.open-storage-failed"),
                _ => crate::tr!("acq.failed"),
            },
            Tone::Error,
        ),
        _ => (crate::tr!("acq.open-unknown"), Tone::Caution),
    }
}

fn open_active(state: &str) -> bool {
    matches!(
        state,
        "queued" | "searching" | "resolving" | "downloading" | "verifying" | "importing"
    )
}

fn open_actions(state: &str) -> &'static [DownloadCommand] {
    use DownloadCommand::*;
    match state {
        "queued" | "searching" | "resolving" | "downloading" => &[Pause, Cancel],
        "paused" => &[Resume, Cancel],
        "failed" => &[Retry, Cancel],
        _ => &[Cancel],
    }
}

fn last_update(ms: i64) -> String {
    use chrono::{Datelike, Timelike};
    let Some(time) = chrono::DateTime::from_timestamp_millis(ms) else {
        return crate::tr!("acq.queue-stale").into();
    };
    let date = crate::ui::labels::readable_date_time(
        time.year() as u32,
        time.month(),
        time.day(),
        time.hour(),
        time.minute(),
    );
    crate::trf!("acq.open-stale", date)
}

fn status(state: JobState) -> (&'static str, Tone) {
    match state {
        JobState::Queued => (crate::tr!("acq.queued"), Tone::Neutral),
        JobState::Downloading => (crate::tr!("acq.download-receiving"), Tone::Neutral),
        JobState::Paused => (crate::tr!("acq.paused"), Tone::Caution),
        JobState::Verifying => (crate::tr!("acq.verifying"), Tone::Neutral),
        JobState::Published => (crate::tr!("acq.importing"), Tone::Neutral),
        JobState::Imported => (crate::tr!("acq.imported"), Tone::Good),
        JobState::Failed => (crate::tr!("acq.failed"), Tone::Error),
        JobState::Cancelled => (crate::tr!("acq.cancelled"), Tone::Neutral),
    }
}

fn transfer_progress(state: JobState, received: u64, total: u64) -> Option<(u64, f64)> {
    if state != JobState::Downloading || total == 0 {
        return None;
    }
    let received = received.min(total);
    Some((received, received as f64 / total as f64 * 100.0))
}

fn progress_name(title: &str) -> String {
    crate::trf!("acq.download-progress-name", title)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DownloadCommand {
    Pause,
    Resume,
    Retry,
    Cancel,
    Play,
}

impl DownloadCommand {
    fn for_state(state: JobState) -> &'static [Self] {
        use DownloadCommand::{Cancel, Pause, Play, Resume, Retry};
        match state {
            JobState::Queued | JobState::Downloading | JobState::Verifying => &[Pause, Cancel],
            JobState::Paused => &[Resume, Cancel],
            JobState::Failed => &[Retry, Cancel],
            JobState::Imported => &[Play],
            JobState::Published | JobState::Cancelled => &[],
        }
    }

    fn presentation(self) -> (&'static str, &'static str, Option<Action>) {
        match self {
            Self::Pause => ("pause", crate::tr!("acq.pause"), Some(Action::Pause)),
            Self::Resume => ("resume", crate::tr!("acq.resume"), Some(Action::Resume)),
            Self::Retry => ("resume", crate::tr!("acq.retry"), Some(Action::Resume)),
            Self::Cancel => ("cancel", crate::tr!("acq.cancel"), Some(Action::Cancel)),
            Self::Play => ("play", crate::tr!("acq.play"), None),
        }
    }
}

impl MainView {
    pub(super) fn acquisition_queue(&self, editable: bool, cx: &Context<Self>) -> Div {
        let pane = &self.acquisition;
        let banner = match pane.queue.status() {
            QueueStatus::Loading => Some((crate::tr!("acq.queue-loading"), Tone::Neutral)),
            QueueStatus::Empty
                if pane.discovery.downloads.failed
                    || pane.discovery.downloads.recovery_failed
                    || pane.discovery.downloads.recovery.is_some()
                    || !pane.discovery.downloads.items.is_empty()
                    || pane.discovery.downloads.updated_ms.is_none() =>
            {
                None
            }
            QueueStatus::Empty => Some((crate::tr!("acq.empty"), Tone::Neutral)),
            QueueStatus::Unavailable => Some((crate::tr!("acq.queue-unavailable"), Tone::Error)),
            QueueStatus::Stale => Some((crate::tr!("acq.queue-stale"), Tone::Caution)),
            QueueStatus::Ready => None,
        };
        presentation::stack()
            .child(
                self.acquisition_anchor(true, cx)
                    .text_size(gpui::px(crate::ui::fluid_glass::tokens::text::CARD_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("acq.download-title")),
            )
            .when_some(banner, |section, (label, tone)| {
                section.child(presentation::state("acq-download-state", label, tone, cx))
            })
            .when_some(pane.queue.error.as_ref(), |section, error| {
                section
                    .when(pane.technical_details, |section| {
                        section.child(presentation::note(error.clone(), cx))
                    })
                    .child(
                        presentation::actions().child(
                            action(
                                self.glass_controls(cx),
                                "acq-refresh-queue".into(),
                                crate::tr!("action.refresh-list"),
                                759,
                                editable && pane.poll.is_none(),
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.poll_acquisition_queue(cx);
                                cx.notify();
                            })),
                        ),
                    )
            })
            .children(
                pane.queue
                    .jobs
                    .iter()
                    .skip(pane.job_page * PAGE)
                    .take(PAGE)
                    .enumerate()
                    .map(|(row, job)| self.acquisition_job(job, row, editable, cx)),
            )
            .when(pane.queue.jobs.len() > PAGE, |section| {
                section.child(self.acquisition_pager(
                    false,
                    pane.job_page,
                    pane.queue.jobs.len(),
                    editable,
                    cx,
                ))
            })
            .when(!pane.queue.jobs.is_empty(), |section| {
                section.child(presentation::note(crate::tr!("acq.download-hint"), cx))
            })
            .child(self.acquisition_open_downloads(editable, cx))
            .child(self.acquisition_storage_quota(editable, cx))
            .when(pane.technical_details, |section| {
                section.child(presentation::note(
                    if crate::acquisition::uses_bundled_torrent_worker() {
                        crate::tr!("acq.torrent-rate-bundled")
                    } else {
                        crate::tr!("acq.torrent-rate-rust")
                    },
                    cx,
                ))
            })
    }

    fn acquisition_job(
        &self,
        job: &JobView,
        row: usize,
        editable: bool,
        cx: &Context<Self>,
    ) -> Div {
        let id = job.id;
        let (label, tone) = status(job.state);
        let glass = self.glass_controls(cx);
        let current = self.acquisition.queue.allows_commands();
        let controls = DownloadCommand::for_state(job.state);
        presentation::subgroup(cx)
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(job.label.clone()),
            )
            .child(presentation::state(
                format!("acq-download-{id}"),
                label,
                tone,
                cx,
            ))
            .when_some(
                transfer_progress(job.state, job.received, job.bytes),
                |group, (received, percent)| {
                    let received_label = bytes(received);
                    let total_label = bytes(job.bytes);
                    let text = if current {
                        crate::trf!(
                            "acq.download-progress",
                            received = received_label,
                            total = total_label
                        )
                    } else {
                        crate::trf!(
                            "acq.download-last-progress",
                            received = received_label,
                            total = total_label
                        )
                    };
                    group
                        .child(
                            div()
                                .id(format!("acq-progress-{id}"))
                                .accessibility_id(format!("acq-progress-{id}"))
                                .role(Role::ProgressIndicator)
                                .aria_label(progress_name(&job.label))
                                .aria_value(text.clone())
                                .aria_min_numeric_value(0.)
                                .aria_max_numeric_value(100.)
                                .aria_numeric_value(percent)
                                .child(Progress::new(percent as f32).size(Size::Xs)),
                        )
                        .child(presentation::note(text, cx))
                        .when_some(self.acquisition.queue.rate(id), |row, rate| {
                            let speed = crate::trf!("acq.download-speed", size = bytes(rate));
                            let remaining = job.bytes.saturating_sub(received);
                            let seconds = (rate != 0).then(|| remaining.div_ceil(rate));
                            let label =
                                match seconds.filter(|seconds| (1..=24 * 3600).contains(seconds)) {
                                    Some(seconds) => crate::trf!(
                                        "acq.download-eta",
                                        speed,
                                        minutes = seconds / 60,
                                        seconds = seconds % 60
                                    ),
                                    None => speed,
                                };
                            row.child(presentation::note(label, cx))
                        })
                },
            )
            .when_some(job.failure, |group, failure| {
                let message = match failure {
                    JobFailure::Import => crate::tr!("acq.download-import-failed"),
                    JobFailure::TransferOrVerification => crate::tr!("acq.download-error-help"),
                };
                group.child(presentation::note(message, cx))
            })
            .when(!controls.is_empty(), |group| {
                group.child(
                    presentation::actions().children(controls.iter().enumerate().map(
                        |(column, control)| {
                            let (suffix, label, command) = control.presentation();
                            action(
                                glass,
                                format!("acq-{suffix}-{id}"),
                                label,
                                760 + row as isize * 4 + column as isize,
                                editable && current,
                            )
                            .accessible_name(crate::trf!(
                                "acq.download-action",
                                action = label,
                                title = &job.label
                            ))
                            .on_click(cx.listener(
                                move |view, _, _, cx| view.acquisition_command(id, command, cx),
                            ))
                        },
                    )),
                )
            })
            .when(self.acquisition.technical_details, |group| {
                group.when_some(job.quality.as_ref(), |group, audio| {
                    group
                        .child(presentation::note(quality_view::quality_line(audio), cx))
                        .when(audio.suspected_lossy_source, |group| {
                            group.child(presentation::note(crate::tr!("acq.lossy"), cx))
                        })
                })
            })
    }

    pub(in crate::ui) fn open_download_message(item: &OpenDownload) -> String {
        let (label, _) = open_status(item);
        if item.name.is_empty() {
            label.to_owned()
        } else {
            format!("{label} · {}", item.name)
        }
    }

    pub(in crate::ui) fn recover_open_downloads(&mut self, cx: &mut Context<Self>) {
        let queue = &mut self.acquisition.discovery.downloads;
        if queue.recovery.is_some() {
            return;
        }
        queue.recovery = Some(cx.spawn(async move |view, cx| {
            let result = runtime::disk()
                .spawn(crate::acquisition::resume_open_downloads)
                .await;
            let _ = view.update(cx, |view, cx| {
                let queue = &mut view.acquisition.discovery.downloads;
                queue.recovery = None;
                queue.recovery_failed = result.is_err();
                view.player.update(cx, |bar, cx| {
                    if result.is_err() {
                        bar.show_notice(crate::tr!("acq.open-recovery-failed").into(), cx);
                    } else {
                        bar.clear_localized_notice("acq.open-recovery-failed", cx);
                    }
                });
                if view.workspace.on_settings() {
                    view.refresh_open_downloads(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn refresh_open_downloads(&mut self, cx: &mut Context<Self>) {
        self.acquisition.discovery.downloads.reset();
        self.poll_open_downloads(cx);
    }

    pub(in crate::ui) fn poll_open_downloads(&mut self, cx: &mut Context<Self>) {
        let queue = &mut self.acquisition.discovery.downloads;
        if queue.task.is_some() {
            return;
        }
        let generation = queue.generation;
        queue.task = Some(cx.spawn(async move |view, cx| {
            loop {
                let result = runtime::disk()
                    .spawn(crate::acquisition::list_open_downloads)
                    .await;
                let active = view.update(cx, |view, cx| {
                    let queue = &mut view.acquisition.discovery.downloads;
                    if queue.generation != generation {
                        return false;
                    }
                    let imported = queue.apply(result, crate::music::likes::timestamp_ms());
                    let active =
                        !queue.failed && queue.items.iter().any(|item| open_active(&item.state));
                    if !active {
                        queue.task = None;
                    }
                    if imported {
                        view.refresh_local_folder_library(cx);
                    }
                    cx.notify();
                    active
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
            }
        }));
        cx.notify();
    }

    fn open_download_command(&mut self, id: String, cmd: DownloadCommand, cx: &mut Context<Self>) {
        let queue = &mut self.acquisition.discovery.downloads;
        if queue.command.is_some()
            || queue.failed
            || !queue
                .items
                .iter()
                .any(|item| item.id == id && open_actions(&item.state).contains(&cmd))
        {
            return;
        }
        queue.command_failed = false;
        queue.command = Some(cx.spawn(async move |view, cx| {
            let result = runtime::network()
                .spawn(move || match cmd {
                    DownloadCommand::Retry => crate::acquisition::retry_open_download(&id),
                    DownloadCommand::Pause | DownloadCommand::Resume => {
                        crate::acquisition::set_open_download_paused(
                            &id,
                            cmd == DownloadCommand::Pause,
                        )
                    }
                    DownloadCommand::Cancel => crate::acquisition::remove_open_download(&id),
                    DownloadCommand::Play => Ok(false),
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let queue = &mut view.acquisition.discovery.downloads;
                queue.command = None;
                queue.command_failed = !matches!(result, Ok(true));
                view.refresh_open_downloads(cx);
            });
        }));
        cx.notify();
    }

    fn acquisition_open_downloads(&self, editable: bool, cx: &Context<Self>) -> Div {
        let queue = &self.acquisition.discovery.downloads;
        let glass = self.glass_controls(cx);
        let mut section = presentation::stack();
        if queue.recovery.is_some() {
            section = section.child(presentation::state(
                "acq-open-recovering",
                crate::tr!("acq.open-recovering"),
                Tone::Neutral,
                cx,
            ));
        } else if queue.recovery_failed {
            section = section
                .child(presentation::state(
                    "acq-open-recovery-error",
                    crate::tr!("acq.open-recovery-failed"),
                    Tone::Error,
                    cx,
                ))
                .child(
                    action(
                        glass,
                        "acq-open-recover".into(),
                        crate::tr!("acq.open-recover"),
                        1288,
                        editable,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.recover_open_downloads(cx))),
                );
        }
        if queue.failed {
            let message = queue
                .updated_ms
                .map(last_update)
                .unwrap_or_else(|| crate::tr!("acq.queue-unavailable").into());
            section = section
                .child(presentation::state(
                    "acq-open-error",
                    message,
                    Tone::Error,
                    cx,
                ))
                .child(
                    action(
                        glass,
                        "acq-open-retry".into(),
                        crate::tr!("acq.retry"),
                        1289,
                        editable && queue.task.is_none(),
                    )
                    .accessible_name(crate::tr!("acq.open-refresh"))
                    .on_click(cx.listener(|view, _, _, cx| view.poll_open_downloads(cx))),
                );
        } else if queue.updated_ms.is_none() && queue.task.is_some() {
            section = section.child(presentation::state(
                "acq-open-loading",
                crate::tr!("acq.queue-loading"),
                Tone::Neutral,
                cx,
            ));
        }
        if queue.command_failed {
            section = section.child(presentation::state(
                "acq-open-command-error",
                crate::tr!("acq.open-command-failed"),
                Tone::Error,
                cx,
            ));
        }
        if queue.items.is_empty() {
            return section;
        }
        section
            .when(self.acquisition.technical_details, |section| {
                section.child(presentation::note(
                    crate::tr!("acq.open-downloads-title"),
                    cx,
                ))
            })
            .children(queue.items.iter().enumerate().map(|(index, item)| {
                let name = if item.name.is_empty() {
                    crate::tr!("acq.download-title")
                } else {
                    item.name.as_str()
                };
                let (label, tone) = open_status(item);
                let mut row = presentation::subgroup(cx)
                    .child(div().child(name.to_owned()))
                    .child(presentation::state(
                        format!("acq-open-stage-{index}"),
                        label,
                        tone,
                        cx,
                    ));
                if item.state == "downloading" {
                    let text = if let Some((count, percent)) = transfer_progress(
                        JobState::Downloading,
                        item.downloaded_bytes,
                        item.total_bytes,
                    ) {
                        let received = bytes(count);
                        let total = bytes(item.total_bytes);
                        let value = if queue.failed {
                            crate::trf!("acq.download-last-progress", received, total)
                        } else {
                            crate::trf!("acq.download-progress", received, total)
                        };
                        row = row.child(
                            div()
                                .id(format!("acq-open-meter-{index}"))
                                .accessibility_id(format!("acq-open-meter-{index}"))
                                .role(Role::ProgressIndicator)
                                .aria_label(progress_name(name))
                                .aria_value(value.clone())
                                .aria_min_numeric_value(0.)
                                .aria_max_numeric_value(100.)
                                .aria_numeric_value(percent)
                                .child(Progress::new(percent as f32).size(Size::Xs)),
                        );
                        value
                    } else {
                        bytes(item.downloaded_bytes)
                    };
                    row = row.child(presentation::note(text, cx));
                }
                row.child(
                    presentation::actions().children(
                        open_actions(&item.state).iter().copied().enumerate().map(
                            |(column, cmd)| {
                                let (suffix, label) = match cmd {
                                    DownloadCommand::Cancel => {
                                        ("delete", crate::tr!("acq.public-remove"))
                                    }
                                    DownloadCommand::Retry => ("retry", crate::tr!("acq.retry")),
                                    _ => ("pause", cmd.presentation().1),
                                };
                                let id = item.id.clone();
                                action(
                                    glass,
                                    format!("acq-open-{suffix}-{id}"),
                                    label,
                                    1290 + index as isize * 2 + column as isize,
                                    editable && !queue.failed && queue.command.is_none(),
                                )
                                .accessible_name(crate::trf!(
                                    "acq.download-action",
                                    action = label,
                                    title = name
                                ))
                                .on_click(cx.listener(
                                    move |view, _, _, cx| {
                                        view.open_download_command(id.clone(), cmd, cx)
                                    },
                                ))
                            },
                        ),
                    ),
                )
            }))
    }
}

#[cfg(test)]
mod tests {
    use crate::localization::{Locale, activate};

    use super::{DownloadCommand as Command, JobState as State, progress_name, transfer_progress};

    #[test]
    fn existing_open_download_reports_its_actual_state() {
        let mut item = super::OpenDownload {
            name: "ILLIT".into(),
            state: "finished".into(),
            ..Default::default()
        };
        for locale in [Locale::Russian, Locale::English] {
            activate(locale);
            item.state = "finished".into();
            item.imported = false;
            assert!(
                super::MainView::open_download_message(&item)
                    .contains(crate::tr!("acq.open-unconfirmed"))
            );
            item.imported = true;
            assert!(
                super::MainView::open_download_message(&item).contains(crate::tr!("acq.imported"))
            );
            item.imported = false;
            item.state = "paused".into();
            assert!(
                super::MainView::open_download_message(&item).contains(crate::tr!("acq.paused"))
            );
            item.state = "failed".into();
            item.reason = Some("timeout".into());
            assert!(
                super::MainView::open_download_message(&item)
                    .contains(crate::tr!("acq.open-timeout"))
            );
        }
    }

    #[test]
    fn open_jobs_stop_polling_and_only_retry_failed_transfers() {
        for state in ["finished", "failed", "paused", "cancelled"] {
            assert!(!super::open_active(state));
            assert_eq!(
                super::open_actions(state).contains(&Command::Retry),
                state == "failed"
            );
        }
        for state in [
            "searching",
            "resolving",
            "downloading",
            "verifying",
            "importing",
        ] {
            assert!(super::open_active(state));
            assert!(!super::open_actions(state).contains(&Command::Retry));
        }
    }

    #[test]
    fn download_meter_name_identifies_the_job_in_both_languages() {
        for (locale, title, expected) in [
            (
                Locale::Russian,
                "Original album",
                "Ход загрузки: Original album",
            ),
            (Locale::English, "Альбом", "Download progress: Альбом"),
        ] {
            activate(locale);
            assert_eq!(progress_name(title), expected);
            assert_ne!(progress_name(title), progress_name("Other title"));
        }
    }

    #[test]
    fn download_meter_uses_received_bytes_only_while_receiving_with_known_total() {
        for state in [
            State::Queued,
            State::Paused,
            State::Verifying,
            State::Published,
            State::Imported,
            State::Failed,
            State::Cancelled,
        ] {
            assert_eq!(transfer_progress(state, 40, 100), None, "{state:?}");
        }
        assert_eq!(transfer_progress(State::Downloading, 0, 0), None);
        assert_eq!(
            transfer_progress(State::Downloading, 40, 100),
            Some((40, 40.))
        );
        assert_eq!(
            transfer_progress(State::Downloading, 120, 100),
            Some((100, 100.))
        );
    }

    #[test]
    fn download_actions_follow_the_queue_state_not_the_received_byte_count() {
        let commands = Command::for_state;
        assert_eq!(commands(State::Queued), &[Command::Pause, Command::Cancel]);
        assert_eq!(commands(State::Downloading), commands(State::Queued));
        assert_eq!(commands(State::Verifying), commands(State::Queued));
        assert_eq!(commands(State::Paused), &[Command::Resume, Command::Cancel]);
        assert_eq!(commands(State::Failed), &[Command::Retry, Command::Cancel]);
        assert_eq!(commands(State::Imported), &[Command::Play]);
        assert!(commands(State::Published).is_empty());
        assert!(commands(State::Cancelled).is_empty());
    }
}
