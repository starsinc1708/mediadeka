use gpui::{Context, Div, FontWeight, Role, div, prelude::*};
use guise::{Progress, Size};

use crate::{
    acquisition::{Action, JobFailure, JobState, JobView},
    runtime,
    ui::{MainView, settings::offline_storage::bytes},
};

use super::super::discovery::State;
use super::super::queue_snapshot::QueueStatus;
use super::{
    PAGE, action,
    presentation::{self, Tone},
    quality_view,
};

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
            .child(presentation::note(
                if crate::acquisition::uses_bundled_torrent_worker() {
                    crate::tr!("acq.torrent-rate-bundled")
                } else {
                    crate::tr!("acq.torrent-rate-rust")
                },
                cx,
            ))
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

    pub(in crate::ui) fn poll_open_downloads(&mut self, cx: &mut Context<Self>) {
        if self.acquisition.discovery.downloads.task.is_some() {
            return;
        }
        let discovery = &mut self.acquisition.discovery;
        let (generation, _) = discovery.downloads.begin();
        discovery.downloads.task = Some(cx.spawn(async move |view, cx| {
            loop {
                let result = runtime::network()
                    .spawn(crate::acquisition::list_open_downloads)
                    .await;
                let active = view.update(cx, |view, cx| {
                    let finished = matches!(&result, Ok(items) if items
                        .iter()
                        .any(|item| item.state == "finished"));
                    let active = {
                        let search = &mut view.acquisition.discovery.downloads;
                        if search.generation != generation {
                            return false;
                        }
                        let active = match &result {
                            Ok(items) => items
                                .iter()
                                .any(|item| item.state != "finished" && item.state != "paused"),
                            Err(_) => false,
                        };
                        search.state = Some(match result {
                            Ok(items) => State::Ready(items),
                            Err(_) => State::Failed,
                        });
                        active
                    };
                    if finished {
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
            let _ = view.update(cx, |view, cx| {
                let search = &mut view.acquisition.discovery.downloads;
                if search.generation == generation {
                    search.task = None;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn acquisition_open_downloads(&self, editable: bool, cx: &Context<Self>) -> Div {
        let discovery = &self.acquisition.discovery;
        let Some(State::Ready(items)) = discovery.downloads.state.as_ref() else {
            return div();
        };
        if items.is_empty() {
            return div();
        }
        let glass = self.glass_controls(cx);
        presentation::stack()
            .child(presentation::note(
                crate::tr!("acq.open-downloads-title"),
                cx,
            ))
            .children(items.iter().enumerate().map(|(index, item)| {
                let paused = item.state == "paused";
                let name = if item.name.is_empty() {
                    item.id.clone()
                } else {
                    item.name.clone()
                };
                let total = if item.total_bytes == 0 {
                    String::new()
                } else {
                    format!(" / {}", bytes(item.total_bytes))
                };
                let meta = format!(
                    "{}% · {} · {} seeds · {}{}",
                    item.progress.round() as u32,
                    item.state,
                    item.seeds,
                    bytes(item.downloaded_bytes),
                    total
                );
                let id = item.id.clone();
                let toggle_id = item.id.clone();
                presentation::subgroup(cx)
                    .child(div().child(name))
                    .child(presentation::note(meta, cx))
                    .child(
                        presentation::actions()
                            .child(
                                action(
                                    glass,
                                    format!("acq-open-pause-{index}"),
                                    if paused {
                                        crate::tr!("acq.resume")
                                    } else {
                                        crate::tr!("acq.pause")
                                    },
                                    1_290 + index as isize * 2,
                                    editable,
                                )
                                .on_click(cx.listener(
                                    move |_view, _, _, cx| {
                                        let toggle_id = toggle_id.clone();
                                        let _ = cx.spawn(async move |view, cx| {
                                            let _ = runtime::network()
                                                .spawn(move || {
                                                    crate::acquisition::set_open_download_paused(
                                                        &toggle_id, !paused,
                                                    )
                                                })
                                                .await;
                                            let _ = view.update(cx, |view, cx| {
                                                view.poll_open_downloads(cx);
                                                cx.notify();
                                            });
                                        });
                                    },
                                )),
                            )
                            .child(
                                action(
                                    glass,
                                    format!("acq-open-delete-{index}"),
                                    crate::tr!("acq.public-remove"),
                                    1_291 + index as isize * 2,
                                    editable,
                                )
                                .on_click(cx.listener(
                                    move |_view, _, _, cx| {
                                        let id = id.clone();
                                        let _ = cx.spawn(async move |view, cx| {
                                            let _ = runtime::network()
                                                .spawn(move || {
                                                    crate::acquisition::remove_open_download(&id)
                                                })
                                                .await;
                                            let _ = view.update(cx, |view, cx| {
                                                view.poll_open_downloads(cx);
                                                cx.notify();
                                            });
                                        });
                                    },
                                )),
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
