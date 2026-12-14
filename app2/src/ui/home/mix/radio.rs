use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Window};

use crate::{
    music::{
        ObjectKind, ScopedPage,
        recommendations::radio::{self, Seed},
    },
    playback::QueueEntry,
    storage::{PanelTab, Store},
    ui::{MainView, player::PlayerBar},
};

use super::{Job, Start, ranked_entries, unavailable_notice};

#[derive(Clone, Copy, Eq, PartialEq)]
struct RadioQueue {
    replacement: u64,
    revision: u64,
    generation: u64,
}

impl RadioQueue {
    fn capture(player: &PlayerBar) -> Self {
        Self {
            replacement: player.queue_replacement_revision(),
            revision: player.queue_revision(),
            generation: player.playback_generation(),
        }
    }
}

enum PreparedRadio {
    Stale,
    Empty,
    Ready(Vec<QueueEntry>),
}

enum RadioSource {
    Providers(Option<crate::providers::ProviderId>),
    Local(crate::music::recommendations::wave::DiscoveryBalance),
}

fn first_radio_queue(
    previous: RadioQueue,
    current: RadioQueue,
    seed: Option<QueueEntry>,
    mut entries: Vec<QueueEntry>,
) -> PreparedRadio {
    if previous != current {
        return PreparedRadio::Stale;
    }
    if let Some(seed) = seed {
        entries.retain(|entry| !entry.same_recording(&seed));
        if !entries.is_empty() {
            entries.insert(0, seed);
        }
    }
    if entries.is_empty() {
        PreparedRadio::Empty
    } else {
        PreparedRadio::Ready(entries)
    }
}

impl MainView {
    pub(in crate::ui) fn recommendation_options(
        &self,
    ) -> (
        crate::music::recommendations::Mode,
        crate::music::recommendations::wave::Access,
    ) {
        (self.home.mix.mode, self.home.mix.access())
    }

    pub(in crate::ui) fn can_start_track_radio(&self, entry: &QueueEntry) -> bool {
        entry.is_playable()
            && (self.has_radio_connections() || self.local_track_wave_balance(entry).is_some())
    }

    pub(in crate::ui) fn local_track_wave_balance(
        &self,
        entry: &QueueEntry,
    ) -> Option<crate::music::recommendations::wave::DiscoveryBalance> {
        let balance = &self.home.mix.local_wave_balance;
        (self.home_personalization_enabled()
            && balance.ready
            && crate::music::recommendations::wave::supports_local_track(entry))
        .then_some(balance.value)
    }

    pub(in crate::ui) fn can_start_artist_radio(&self, data: &ScopedPage) -> bool {
        data.page.reference.kind == ObjectKind::Artist && self.has_radio_connections()
    }

    pub(in crate::ui) fn can_start_collection_radio(&self, data: &ScopedPage) -> bool {
        radio::has_collection_radio(data)
            && self.state.home_view().is_some_and(|(home, _)| {
                home.accounts.iter().any(|account| {
                    account.provider == data.page.reference.provider
                        && data.profile.as_deref() == Some(account.profile.id.as_str())
                })
            })
    }

    pub(in crate::ui) fn has_radio_connections(&self) -> bool {
        self.state.home_view().is_some_and(|(home, _)| {
            home.accounts
                .iter()
                .any(|account| radio::has_track_radio(account.provider))
        })
    }

    pub(in crate::ui) fn start_track_radio(
        &mut self,
        entry: QueueEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_start_track_radio(&entry) {
            let source = self
                .local_track_wave_balance(&entry)
                .map_or(RadioSource::Providers(None), RadioSource::Local);
            self.start_contextual_radio(Seed::Track(Box::new(entry)), source, window, cx);
        }
    }

    pub(in crate::ui) fn start_local_track_radio(
        &mut self,
        entry: QueueEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if entry.is_playable()
            && let Some(balance) = self.local_track_wave_balance(&entry)
        {
            self.start_contextual_radio(
                Seed::Track(Box::new(entry)),
                RadioSource::Local(balance),
                window,
                cx,
            );
        }
    }

    pub(in crate::ui) fn start_artist_radio(
        &mut self,
        data: ScopedPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_start_artist_radio(&data) {
            self.start_contextual_radio(
                Seed::Artist(data),
                RadioSource::Providers(None),
                window,
                cx,
            );
        }
    }

    pub(in crate::ui) fn start_collection_radio(
        &mut self,
        data: ScopedPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_start_collection_radio(&data) {
            self.start_contextual_radio(
                Seed::Collection(data),
                RadioSource::Providers(None),
                window,
                cx,
            );
        }
    }

    pub(in crate::ui) fn start_library_track_radio(
        &mut self,
        entry: QueueEntry,
        provider: crate::providers::ProviderId,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let player = self.player.read(cx);
        let previous = RadioQueue::capture(player);
        let queue = player.queue_replacement_revision();
        let cancelled = Arc::new(AtomicBool::new(false));
        let active = cancelled.clone();
        let task = cx.spawn_in(window, async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    let ready =
                        radio::track_source_available(&Store::open_default()?, &entry, provider)?;
                    Ok::<_, crate::storage::StoreError>((entry, ready))
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if active.load(Ordering::Relaxed) {
                    return;
                }
                view.home.mix.starting = None;
                view.home.mix.pending_radio_queue = None;
                if RadioQueue::capture(view.player.read(cx)) != previous {
                    view.home.mix.radio_notice = None;
                    view.recommendation_player_changed(cx);
                    view.autoplay_player_changed(cx);
                    cx.notify();
                    return;
                }
                if let Ok((entry, true)) = result {
                    view.start_contextual_radio(
                        Seed::Track(Box::new(entry)),
                        RadioSource::Providers(Some(provider)),
                        window,
                        cx,
                    );
                } else {
                    view.home.mix.radio_notice = None;
                    view.player.update(cx, |bar, cx| {
                        bar.show_notice(
                            crate::trf!(
                                "home.radio-track-missing",
                                provider = provider.display_name()
                            ),
                            cx,
                        );
                    });
                    view.recommendation_player_changed(cx);
                    view.autoplay_player_changed(cx);
                    cx.notify();
                }
            });
        });
        self.home.mix.pending_radio_queue = Some(queue);
        self.home.mix.radio_notice = Some(crate::tr!("home.radio-loading").into());
        self.home.mix.starting = Some((
            Start::Radio,
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }

    fn start_contextual_radio(
        &mut self,
        seed: Seed,
        source: RadioSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.home.mix.starting = None;
        let focus_queue = !crate::ui::panel::inline(window)
            || (self.panel_is_open_on_queue() && self.panel_contains_focus(window, cx));
        self.open_panel(PanelTab::Queue, focus_queue, window, cx);
        let player = self.player.read(cx);
        let queue = player.queue_replacement_revision();
        let previous = RadioQueue::capture(player);
        let access = self.home.mix.access();
        let mode = self.home.mix.mode;
        let pool = match source {
            RadioSource::Local(_) => crate::runtime::disk(),
            RadioSource::Providers(_) => crate::runtime::network(),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let work = cancelled.clone();
        let applying = cancelled.clone();
        let task = cx.spawn(async move |view, cx| {
            let result = pool
                .spawn(move || {
                    let store = Store::open_default()?;
                    let track = match &seed {
                        Seed::Track(entry) => Some((**entry).clone()),
                        _ => None,
                    };
                    let queued = track.as_slice();
                    let mut batch = match source {
                        RadioSource::Local(balance) => {
                            let track = track
                                .as_ref()
                                .ok_or(crate::storage::StoreError::InvalidData)?;
                            crate::music::recommendations::wave::start_local_track(
                                &store,
                                track.clone(),
                                balance,
                                access,
                                &work,
                            )?
                        }
                        RadioSource::Providers(Some(provider)) => {
                            radio::start_on(&store, &seed, provider, mode, access, queued, &work)?
                        }
                        RadioSource::Providers(None) => {
                            radio::start(&store, &seed, mode, access, queued, &work)?
                        }
                    };
                    let picks = batch.take_initial_picks();
                    Ok::<_, crate::storage::StoreError>((batch, track, picks))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if applying.load(Ordering::Relaxed) {
                    return;
                }
                view.home.mix.starting = None;
                view.home.mix.pending_radio_queue = None;
                let current = RadioQueue::capture(view.player.read(cx));
                match result {
                    Ok((batch, track, picks)) => {
                        let (entries, reasons) = ranked_entries(picks);
                        match first_radio_queue(previous, current, track, entries) {
                            PreparedRadio::Ready(entries) => {
                                view.ensure_playlist_favorites(&entries[0].playlist, cx);
                                view.player.update(cx, |bar, cx| {
                                    bar.command(cx, |playback| playback.play(entries, 0));
                                });
                                let player = view.player.read(cx);
                                if player.queue_replacement_revision() != queue {
                                    let queue = player.queue_replacement_revision();
                                    view.home.mix.radio_notice =
                                        unavailable_notice(&batch.unavailable);
                                    view.home.mix.reasons =
                                        (!reasons.is_empty()).then_some((queue, reasons));
                                    view.home
                                        .mix
                                        .wave
                                        .begin(Some((Start::Radio, batch.feed)), queue);
                                } else {
                                    view.home.mix.radio_notice = None;
                                }
                            }
                            PreparedRadio::Empty => {
                                view.home.mix.radio_notice =
                                    Some(crate::tr!("home.radio-empty").into());
                            }
                            PreparedRadio::Stale => view.home.mix.radio_notice = None,
                        }
                    }
                    Err(error) if current == previous => {
                        eprintln!("Не удалось открыть радио Mediadeka: {error}");
                        view.home.mix.radio_notice = Some(crate::tr!("home.radio-failed").into());
                    }
                    Err(_) => view.home.mix.radio_notice = None,
                }
                view.recommendation_player_changed(cx);
                view.autoplay_player_changed(cx);
                cx.notify();
            });
        });
        self.home.mix.radio_notice = Some(crate::tr!("home.radio-loading").into());
        self.home.mix.pending_radio_queue = Some(queue);
        self.home.mix.starting = Some((
            Start::Radio,
            Job {
                cancelled,
                _task: task,
            },
        ));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playlist::{Media, PlaylistKey, PlaylistTrack};

    fn file(id: &str, index: usize) -> QueueEntry {
        QueueEntry {
            playlist: PlaylistKey::Local(1),
            playlist_revision: None,
            index,
            track: PlaylistTrack {
                id: id.into(),
                title: id.into(),
                artist: "Fixture".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: None,
                media: Some(Media::File(id.into())),
            },
            recommendations: Vec::new(),
        }
    }

    #[test]
    fn track_radio_empty_or_stale_preserves_current_queue_before_one_successful_replacement() {
        let before = RadioQueue {
            replacement: 4,
            revision: 6,
            generation: 12,
        };
        let mut queue = vec![file("old-current", 0), file("old-next", 1)];
        let mut replacements = 0;
        let seed = file("new-seed", 0);
        let suggestion = file("suggestion", 1);
        let apply = |queue: &mut Vec<QueueEntry>, replacements: &mut usize, current, tracks| {
            if let PreparedRadio::Ready(next) =
                first_radio_queue(before, current, Some(seed.clone()), tracks)
            {
                *queue = next;
                *replacements += 1;
            }
        };
        apply(&mut queue, &mut replacements, before, Vec::new());
        apply(
            &mut queue,
            &mut replacements,
            before,
            vec![file("new-seed", 9)],
        );
        for stale in [
            RadioQueue {
                replacement: 5,
                ..before
            },
            RadioQueue {
                revision: 7,
                ..before
            },
            RadioQueue {
                generation: 13,
                ..before
            },
        ] {
            apply(
                &mut queue,
                &mut replacements,
                stale,
                vec![suggestion.clone()],
            );
        }
        assert_eq!(replacements, 0);
        assert_eq!(queue[0].track.id, "old-current");
        assert_eq!(queue[1].track.id, "old-next");
        assert!(matches!(
            first_radio_queue(before, before, None, Vec::new()),
            PreparedRadio::Empty
        ));
        apply(
            &mut queue,
            &mut replacements,
            before,
            vec![file("new-seed", 9), suggestion],
        );
        assert_eq!(replacements, 1);
        assert_eq!(
            queue
                .into_iter()
                .map(|entry| entry.track.id)
                .collect::<Vec<_>>(),
            ["new-seed", "suggestion"]
        );
    }
}
