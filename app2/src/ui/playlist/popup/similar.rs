use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::Task;

use crate::{
    music::recommendations::{radio, wave},
    storage::{Store, StoreError},
};

use super::*;

const LOCAL_MATCH_LIMIT: usize = 20;

pub(super) struct SimilarCheck {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
    source: Option<SimilarSource>,
}

enum SimilarSource {
    Local(Vec<(String, Destination)>),
    Provider,
}

impl SimilarCheck {
    pub(super) fn ready(&self) -> bool {
        self.source.is_some()
    }
}

impl Drop for SimilarCheck {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub(super) enum SimilarTracks {
    Loading {
        cancelled: Arc<AtomicBool>,
        _task: Task<()>,
    },
    Ready {
        rows: Vec<(String, Destination)>,
        incomplete: bool,
    },
    Failed,
}

impl Drop for SimilarTracks {
    fn drop(&mut self) {
        if let Self::Loading { cancelled, .. } = self {
            cancelled.store(true, Ordering::Relaxed);
        }
    }
}

impl SimilarTracks {
    pub(super) fn items(&self) -> impl Iterator<Item = Item> {
        let status = match self {
            Self::Loading { .. } => Some(tr!("playlist.similar-loading")),
            Self::Failed => Some(tr!("playlist.similar-failed")),
            Self::Ready {
                rows,
                incomplete: true,
            } if rows.is_empty() => Some(tr!("playlist.similar-failed")),
            Self::Ready {
                incomplete: true, ..
            } => Some(tr!("playlist.similar-partial")),
            Self::Ready { rows, .. } if rows.is_empty() => Some(tr!("playlist.similar-empty")),
            Self::Ready { .. } => None,
        };
        let rows = match self {
            Self::Ready { rows, .. } => rows.as_slice(),
            _ => &[],
        };
        status
            .into_iter()
            .map(|label| Item::new(label, IconName::Info, Command::Unavailable))
            .chain(rows.iter().map(|(title, destination)| {
                Item::new(
                    title.clone(),
                    IconName::AudioLines,
                    Command::Navigate(destination.clone()),
                )
            }))
    }
}

impl MainView {
    pub(super) fn check_similar_tracks(
        &self,
        entry: QueueEntry,
        cx: &mut Context<Self>,
    ) -> Option<SimilarCheck> {
        let local = wave::supports_local_track(&entry);
        let provider = self.has_radio_connections();
        if !local && !provider {
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let active = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let work = active.clone();
            let source = crate::runtime::disk()
                .spawn(move || {
                    let store = Store::open_default()?;
                    if local {
                        let matches = wave::local_track_matches(
                            &store,
                            &entry,
                            chrono::Utc::now().timestamp(),
                            &work,
                        )?;
                        let rows: Vec<_> = matches
                            .into_iter()
                            .filter_map(similar_row)
                            .take(LOCAL_MATCH_LIMIT)
                            .collect();
                        if !rows.is_empty() {
                            return Ok(Some(SimilarSource::Local(rows)));
                        }
                    }
                    let verified = provider
                        && !work.load(Ordering::Relaxed)
                        && radio::has_verified_track_source(&store, &entry)?;
                    Ok::<_, StoreError>(verified.then_some(SimilarSource::Provider))
                })
                .await;
            let Ok(Some(source)) = source else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                if !view.playlist.menu.as_ref().is_some_and(|menu| {
                    view.current_track_menu(menu, cx)
                        && menu
                            .similar
                            .as_ref()
                            .is_some_and(|check| Arc::ptr_eq(&active, &check.cancelled))
                }) {
                    return;
                }
                if let Some(check) = view
                    .playlist
                    .menu
                    .as_mut()
                    .and_then(|menu| menu.similar.as_mut())
                {
                    check.source = Some(source);
                }
                view.keep_menu_selection_after_insert(|command| {
                    matches!(command, Command::SimilarTracks)
                });
                cx.notify();
            });
        });
        Some(SimilarCheck {
            cancelled,
            _task: task,
            source: None,
        })
    }

    pub(super) fn open_similar_tracks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.playlist.menu else {
            return;
        };
        if matches!(menu.submenu, Some(TrackSubmenu::Similar(_))) {
            return self.close_track_submenu(window, cx);
        }
        let Some(entry) = self.menu_queue_entry(menu.kind, menu.recording.as_ref()) else {
            return;
        };
        let Some(source) = menu
            .similar
            .as_ref()
            .and_then(|check| check.source.as_ref())
        else {
            return;
        };
        let parent = self
            .root_menu_items(menu)
            .iter()
            .position(|item| matches!(item.command, Command::SimilarTracks))
            .unwrap_or_default();
        let related = match source {
            SimilarSource::Local(rows) => SimilarTracks::Ready {
                rows: rows.clone(),
                incomplete: false,
            },
            SimilarSource::Provider => self.load_provider_similar_tracks(entry, cx),
        };
        self.close_track_like_destinations();
        if let Some(menu) = &mut self.playlist.menu {
            menu.parent_selection = parent;
            menu.submenu = Some(TrackSubmenu::Similar(related));
            menu.selected = 0;
            menu.submenu_scroll = ScrollHandle::new();
        }
        window.focus(&self.playlist.menu_focus, cx);
        cx.notify();
    }

    fn load_provider_similar_tracks(
        &self,
        entry: QueueEntry,
        cx: &mut Context<Self>,
    ) -> SimilarTracks {
        let (mode, access) = self.recommendation_options();
        let cancelled = Arc::new(AtomicBool::new(false));
        let active = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let work = active.clone();
            let result = crate::runtime::network()
                .spawn(move || {
                    let store = Store::open_default()?;
                    let excluded = [entry.clone()];
                    let mut batch = radio::start(
                        &store,
                        &radio::Seed::Track(Box::new(entry)),
                        mode,
                        access,
                        &excluded,
                        &work,
                    )?;
                    Ok::<_, StoreError>((batch.take_initial_entries(), !batch.unavailable.is_empty()))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if !view.playlist.menu.as_ref().is_some_and(|menu| {
                    view.current_track_menu(menu, cx)
                        && matches!(&menu.submenu, Some(TrackSubmenu::Similar(SimilarTracks::Loading { cancelled, .. }))
                            if Arc::ptr_eq(cancelled, &active))
                }) {
                    return;
                }
                let related = match result {
                    Ok((entries, incomplete)) => SimilarTracks::Ready {
                        incomplete,
                        rows: entries.into_iter().filter_map(similar_row).collect(),
                    },
                    Err(_) => SimilarTracks::Failed,
                };
                if let Some(menu) = &mut view.playlist.menu {
                    menu.submenu = Some(TrackSubmenu::Similar(related));
                }
                cx.notify();
            });
        });
        SimilarTracks::Loading {
            cancelled,
            _task: task,
        }
    }
}

fn similar_row(entry: QueueEntry) -> Option<(String, Destination)> {
    let target = navigation::track_destination(&entry.playlist, &entry.track)?;
    let title = if entry.track.artist.trim().is_empty() {
        entry.track.title
    } else {
        format!("{} · {}", entry.track.title, entry.track.artist)
    };
    Some((title, target))
}
