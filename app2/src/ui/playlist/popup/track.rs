use super::*;

impl MenuKind {
    pub(super) fn is_track(self) -> bool {
        matches!(
            self,
            Self::Track(_)
                | Self::LibraryTrack(_)
                | Self::ObjectTrack(_)
                | Self::SearchTrack(_)
                | Self::History(_)
                | Self::QueueTrack { .. }
                | Self::NowPlaying
        )
    }
}

pub(super) fn same_menu_entry(current: &QueueEntry, held: &QueueEntry) -> bool {
    current.playlist == held.playlist
        && current.playlist_revision == held.playlist_revision
        && current.same_recording(held)
}

impl MainView {
    pub(super) fn menu_recording(&self, kind: MenuKind, cx: &Context<Self>) -> Option<QueueEntry> {
        match kind {
            MenuKind::Track(index) => {
                let open = self.playlist.open.as_ref()?;
                let snapshot = open.snapshot()?;
                Some(QueueEntry {
                    playlist: open.target.key.clone(),
                    playlist_revision: snapshot.revision,
                    index,
                    track: snapshot.playlist.tracks.get(index)?.clone(),
                    recommendations: Vec::new(),
                })
            }
            MenuKind::LibraryTrack(index) => self.library_recording(index),
            MenuKind::ObjectTrack(index) => self.object_radio_entry(index),
            MenuKind::SearchTrack(index) => self.search_track_entry(index),
            MenuKind::History(id) => self.history_track_entry(id),
            MenuKind::QueueTrack {
                index,
                id,
                revision,
                ..
            } => {
                let player = self.player.read(cx);
                let (current_id, entry) = player.queued(index)?;
                (player.queue_revision() == revision && current_id == id).then(|| entry.clone())
            }
            MenuKind::NowPlaying => self.player.read(cx).current_entry().cloned(),
            _ => None,
        }
    }

    pub(super) fn menu_queue_entry(
        &self,
        kind: MenuKind,
        recording: Option<&QueueEntry>,
    ) -> Option<QueueEntry> {
        match kind {
            MenuKind::Track(index) => self.playlist.open.as_ref()?.queue_entry(index),
            MenuKind::LibraryTrack(index) => self.library_queue_recording(index),
            MenuKind::History(_) => recording
                .filter(|entry| self.history_source_available(&entry.playlist))
                .cloned(),
            _ => recording.cloned(),
        }
        .filter(QueueEntry::is_playable)
    }

    pub(super) fn current_track_menu(&self, menu: &Menu, cx: &Context<Self>) -> bool {
        &menu.route == self.workspace.routes.current()
            && menu.recording.as_ref().is_some_and(|held| {
                self.menu_recording(menu.kind, cx)
                    .is_some_and(|current| same_menu_entry(&current, held))
            })
    }

    pub(super) fn track_menu_recordings(&self, menu: &Menu) -> Vec<QueueEntry> {
        match menu.kind {
            MenuKind::LibraryTrack(rank) => self.library_recordings(rank),
            _ => menu.recording.iter().cloned().collect(),
        }
    }

    pub(super) fn play_menu_track(
        &mut self,
        kind: MenuKind,
        entry: QueueEntry,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            MenuKind::Track(index) => self.playlist_queue(QueueAction::Play, Some(index), cx),
            MenuKind::LibraryTrack(rank) => self.play_library_menu_track(rank, entry, window, cx),
            MenuKind::ObjectTrack(index) => self.play_object_menu_track(index, cx),
            MenuKind::SearchTrack(_) => self.play_library_track(&entry.playlist, &entry.track, cx),
            MenuKind::History(_) => self.play_history_entry(entry.playlist, entry.track, cx),
            MenuKind::QueueTrack { index, .. } => {
                self.player.update(cx, |bar, cx| {
                    bar.command(cx, |playback| playback.play_queued(index))
                });
            }
            MenuKind::NowPlaying => {
                if let Some(index) = self.player.read(cx).current_index() {
                    self.player.update(cx, |bar, cx| {
                        bar.command(cx, |playback| playback.play_queued(index))
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn track_menu_items(&self, menu: &Menu) -> Vec<Item> {
        let Some(recording) = &menu.recording else {
            return Vec::new();
        };
        let mut items = Vec::new();
        let playable = self.menu_queue_entry(menu.kind, Some(recording));
        if playable.is_some() {
            items.push(Item::new(
                tr!("action.listen"),
                IconName::Play,
                Command::PlayTrack,
            ));
            items.push(Item::new(
                tr!("playlist.play-next"),
                IconName::ListStart,
                Command::LibraryQueue { next: true },
            ));
            items.push(Item::new(
                tr!("playlist.queue-end"),
                IconName::ListEnd,
                Command::LibraryQueue { next: false },
            ));
        }
        let radio = playable
            .as_ref()
            .filter(|entry| self.can_start_track_radio(entry));
        if matches!(menu.kind, MenuKind::LibraryTrack(_))
            && radio.is_some()
            && self.library_radio_providers().next().is_some()
        {
            items.push(Item::new(
                tr!("playlist.track-radio"),
                IconName::Radio,
                Command::LibraryRadioMenu,
            ));
        } else if let Some(entry) = radio {
            let local = self.local_track_wave_balance(entry).is_some();
            items.push(Item::new(
                if local {
                    tr!("home.wave-local")
                } else {
                    tr!("playlist.track-radio")
                },
                IconName::Radio,
                if local {
                    Command::LocalTrackWave
                } else {
                    Command::TrackRadio
                },
            ));
        }
        if playable.is_some()
            && menu
                .similar
                .as_ref()
                .is_some_and(similar::SimilarCheck::ready)
        {
            items.push(Item::new(
                tr!("playlist.similar-tracks"),
                IconName::Search,
                Command::SimilarTracks,
            ));
        }
        if Subject::new(&recording.playlist, &recording.track).is_some() {
            items.push(Item::new(
                tr!("likes.destinations"),
                IconName::Heart,
                Command::LibraryLikeDestinations,
            ));
        }
        items.push(Item::new(
            tr!("playlist.membership.title"),
            IconName::ListMusic,
            Command::LibraryPlaylists,
        ));
        items.extend(
            navigation::track_links(&recording.playlist, &recording.track)
                .filter(|link| !self.destination_is_current(&link.destination))
                .map(|link| {
                    let command = if link.glyph == IconName::AudioLines {
                        Command::OpenTrack(link.destination)
                    } else {
                        Command::Navigate(link.destination)
                    };
                    Item::new(link.label, link.glyph, command)
                }),
        );
        if menu.download.as_ref().is_some_and(|check| check.ready) {
            items.push(Item::new(
                tr!("acq.music-download"),
                IconName::Download,
                Command::DownloadTrack,
            ));
        }
        items.extend(original_track_item(&recording.track));
        if matches!(
            menu.kind,
            MenuKind::QueueTrack {
                removable: true,
                ..
            }
        ) {
            items.push(Item::new(
                tr!("queue.remove-upcoming"),
                IconName::Trash,
                Command::RemoveQueuedTrack,
            ));
        }
        if let MenuKind::History(id) = menu.kind {
            items.push(Item::new(
                tr!("history.remove-entry"),
                IconName::Trash,
                Command::RemoveHistoryEntry(id),
            ));
        }
        if menu.kind == MenuKind::NowPlaying {
            if let Some(destination) = navigation::collection(&recording.playlist)
                .filter(|destination| !self.destination_is_current(destination))
            {
                items.push(Item::new(
                    tr!("playlist.playback-context"),
                    IconName::ListMusic,
                    Command::Navigate(destination),
                ));
            }
            if let Some(url) = navigation::track_target(&recording.playlist, &recording.track)
                .and_then(|target| target.object.url())
            {
                items.push(Item::new(
                    tr!("playlist.open-provider"),
                    IconName::ExternalLink,
                    Command::OpenSource(url),
                ));
            }
        }
        if let MenuKind::Track(index) = menu.kind
            && let Some(open) = &self.playlist.open
        {
            let track = &recording.track;
            items.push(Item::new(
                tr!("playlist.details"),
                IconName::Info,
                Command::Details(index),
            ));
            if matches!(open.target.key, PlaylistKey::Local(_))
                && matches!(track.media, Some(Media::File(_)))
                && !open.follows_folder()
                && !self.playlist.local_busy
            {
                items.push(Item::new(
                    tr!("playlist.remove-track"),
                    IconName::Trash,
                    Command::RemoveLocalTrack(index),
                ));
            }
            if self.spotify_owned_playlist().is_some() {
                let positions = if self.playlist.selection.contains(index) {
                    self.playlist.selection.ordered(open).collect::<Vec<_>>()
                } else {
                    vec![index]
                };
                let label = if positions.len() > 1 {
                    tr!("playlist.spotify.remove-selected")
                } else {
                    tr!("playlist.remove-track")
                };
                if let Some(command) = self.spotify_edit_command(SpotifyAction::Remove(positions)) {
                    items.push(Item::new(label, IconName::Trash, Command::Spotify(command)));
                }
                let moves = [
                    (
                        index.checked_sub(1),
                        tr!("playlist.spotify.move-up"),
                        IconName::ArrowUp,
                    ),
                    (
                        index.checked_add(1),
                        tr!("playlist.spotify.move-down"),
                        IconName::ArrowDown,
                    ),
                ];
                for (to, label, icon) in moves {
                    if let Some(to) = to
                        && let Some(command) =
                            self.spotify_edit_command(SpotifyAction::Move { from: index, to })
                    {
                        items.push(Item::new(label, icon, Command::Spotify(command)));
                    }
                }
            }
        }
        items
    }
}
