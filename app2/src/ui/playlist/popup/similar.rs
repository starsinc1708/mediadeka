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
    pub(super) fn open_similar_tracks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.playlist.menu else {
            return;
        };
        if matches!(menu.submenu, Some(TrackSubmenu::Similar(_))) {
            return self.close_track_submenu(window, cx);
        }
        let Some(entry) = self
            .menu_queue_entry(menu.kind, menu.recording.as_ref())
            .filter(|entry| self.can_start_track_radio(entry))
        else {
            return;
        };
        let parent = self
            .root_menu_items(menu)
            .iter()
            .position(|item| matches!(item.command, Command::SimilarTracks))
            .unwrap_or_default();
        let (mode, access) = self.recommendation_options();
        let balance = self.local_track_wave_balance(&entry);
        let pool = if balance.is_some() {
            crate::runtime::disk()
        } else {
            crate::runtime::network()
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let active = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let work = active.clone();
            let result = pool
                .spawn(move || {
                    let store = Store::open_default()?;
                    let mut batch = if let Some(balance) = balance {
                        wave::start_local_track(&store, entry, balance, access, &work)?
                    } else {
                        let excluded = [entry.clone()];
                        radio::start(
                            &store,
                            &radio::Seed::Track(Box::new(entry)),
                            mode,
                            access,
                            &excluded,
                            &work,
                        )?
                    };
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
                        rows: entries.into_iter().filter_map(|entry| {
                        let target = navigation::track_destination(&entry.playlist, &entry.track)?;
                        let title = if entry.track.artist.trim().is_empty() {
                            entry.track.title
                        } else {
                            format!("{} · {}", entry.track.title, entry.track.artist)
                        };
                        Some((title, target))
                        }).collect(),
                    },
                    Err(_) => SimilarTracks::Failed,
                };
                if let Some(menu) = &mut view.playlist.menu {
                    menu.submenu = Some(TrackSubmenu::Similar(related));
                }
                cx.notify();
            });
        });
        self.close_track_like_destinations();
        if let Some(menu) = &mut self.playlist.menu {
            menu.parent_selection = parent;
            menu.submenu = Some(TrackSubmenu::Similar(SimilarTracks::Loading {
                cancelled,
                _task: task,
            }));
            menu.selected = 0;
            menu.submenu_scroll = ScrollHandle::new();
        }
        window.focus(&self.playlist.menu_focus, cx);
        cx.notify();
    }
}
