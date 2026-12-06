use std::{path::PathBuf, sync::atomic::AtomicBool};

use gpui::{Bounds, Context, Pixels, Window};
use serde_json::{Value, json};

use crate::{
    music::{
        ObjectKind, ObjectRef,
        library::{CollectionUpdate, MatchLinks, Scope, source_entries, spotify_album_snapshot},
    },
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{ProviderId, collections::Collection},
    storage::{CollectionKind, CollectionView},
    ui::{
        MainView,
        music::detail::hero_motion::cover_span,
        workspace::{LibraryTab, Page, Route},
    },
};

impl MainView {
    pub fn select_library_rows_for_capture(&mut self, ranks: &[usize], cx: &mut Context<Self>) {
        for &rank in ranks {
            self.music.collections.selection_toggle(rank);
        }
        cx.notify();
    }

    pub fn toggle_selection_playlists_for_capture(&mut self, cx: &mut Context<Self>) {
        self.selection_playlists_toggle(cx);
    }

    pub fn library_selection_for_capture(&self, cx: &gpui::App) -> (usize, Option<usize>, f64) {
        let player = self.player.read(cx);
        (
            self.music.collections.selection_len(),
            player.current_index(),
            player.position(),
        )
    }

    pub fn library_track_geometry_for_capture(
        &self,
        index: usize,
        window: &Window,
    ) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
        let library = &self.music.collections;
        let row = library.row_at(index)?;
        let entry = row.entry(library.row_sources());
        Some((
            window.rendered_span(cover_span(("library-row", &entry.key)))?,
            window.rendered_span(cover_span(("library", &entry.key)))?,
        ))
    }

    pub fn show_cached_spotify_albums_for_capture(
        &mut self,
        directory: &std::path::Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let provider = ProviderId::Spotify;
        let albums = spotify_album_snapshot(directory)
            .map_err(|error| error.to_string())?
            .ok_or("Снимок альбомов Spotify не найден.")?;
        self.show_music_page(Page::Albums, window, cx);
        self.music.request = None;
        self.music
            .collection_views
            .set_album_view_for_capture(CollectionView::Grid);
        let profile = format!("capture-{}", provider.as_str());
        let entries = source_entries(provider, &profile, albums).into();
        self.receive_library_update(
            LibraryTab::Albums,
            CollectionUpdate::Data {
                provider,
                profile,
                entries,
            },
            cx,
        );
        self.rebuild_active_library(cx);
        cx.notify();
        Ok(())
    }

    pub fn toggle_album_view_for_capture(&mut self, cx: &mut Context<Self>) {
        let kind = CollectionKind::Albums;
        let view = match self.music.collection_views.get(kind).view {
            CollectionView::Grid => CollectionView::List,
            CollectionView::List | CollectionView::Compact => CollectionView::Grid,
        };
        self.music.collections.reset_pending_row_offset();
        self.music.collection_views.set_album_view_for_capture(view);
        cx.notify();
    }

    pub async fn create_track_playlist_for_capture(
        name: String,
        files: Vec<PathBuf>,
    ) -> Result<i64, String> {
        crate::runtime::database()
            .spawn(move || {
                crate::storage::Store::open_default()
                    .and_then(|store| store.create_local_playlist(&name, &files))
                    .map_err(|error| error.to_string())
            })
            .await
    }

    pub async fn track_destination_count_for_capture(id: i64) -> Result<usize, String> {
        crate::runtime::database()
            .spawn(move || {
                crate::storage::Store::open_default()
                    .and_then(|store| store.local_playlists())
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .find(|playlist| playlist.id == id)
                    .map(|playlist| playlist.track_count)
                    .ok_or_else(|| "Проверочный плейлист недоступен.".to_owned())
            })
            .await
    }

    pub async fn reset_local_library_for_capture() -> Result<(), String> {
        crate::runtime::database()
            .spawn(move || {
                crate::storage::Store::open_default()
                    .and_then(|store| store.clear_local_capture_state())
                    .map_err(|error| error.to_string())
            })
            .await
    }

    pub async fn seed_stale_local_state_for_capture(
        playlist_file: PathBuf,
        liked_file: PathBuf,
    ) -> Result<(), String> {
        crate::runtime::database()
            .spawn(move || {
                let store =
                    crate::storage::Store::open_default().map_err(|error| error.to_string())?;
                store
                    .create_local_playlist("Устаревшая сцена", &[playlist_file])
                    .map_err(|error| error.to_string())?;
                let identity = crate::music::likes::LikeIdentity {
                    provider: None,
                    profile: None,
                    id: liked_file.to_string_lossy().into_owned(),
                };
                let track = crate::playlist::PlaylistTrack {
                    id: identity.id.clone(),
                    title: "Устаревшая запись".into(),
                    artist: "Домашняя запись".into(),
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album: Some("Кассета".into()),
                    album_ref: None,
                    artwork: None,
                    added: Some("2026-12-06T00:00:00Z".into()),
                    duration: Some(1),
                    media: Some(crate::playlist::Media::File(liked_file)),
                };
                store
                    .set_local_like(&identity, &track, true, &AtomicBool::new(false))
                    .map_err(|error| error.to_string())
            })
            .await
    }

    pub fn library_representative_playlist_for_capture(&self, rank: usize) -> Option<i64> {
        match self.library_recording(rank)?.playlist {
            PlaylistKey::Local(id) => Some(id),
            _ => None,
        }
    }

    pub fn sample_library_for_capture(
        &mut self,
        file: &std::path::Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let spotify = ProviderId::Spotify;
        let yandex = ProviderId::YandexMusic;
        let youtube = ProviderId::YouTubeMusic;
        let jellyfin = ProviderId::Jellyfin;
        self.show_combined_home_for_capture(cx);
        self.show_music_page(Page::Tracks, window, cx);
        if self.music.collections.library_pages.is_none() {
            self.restore_library(LibraryTab::Tracks, cx);
        }
        self.music.request = None;

        for (provider, titles) in [
            (
                spotify,
                ["Огни", "Улица без названия", "Ночью", "Тёплый ветер"].as_slice(),
            ),
            (
                youtube,
                ["City Lights", "Рассвет", "Над рекой", "Касание"].as_slice(),
            ),
            (
                jellyfin,
                ["Осенний сад", "К морю", "Северный берег", "Медленный танец"].as_slice(),
            ),
            (yandex, ["Огни", "Огни (Live)"].as_slice()),
        ] {
            let profile = format!("capture-{}", provider.as_str());
            let tracks = titles
                .iter()
                .enumerate()
                .map(|(index, &title)| {
                    let id = if provider == spotify {
                        format!("1AbCdEfgHiJkL0mNOpQR{index:02}")
                    } else if provider == yandex {
                        format!("{}:400", 100 + index)
                    } else {
                        format!("xyzabc01_{index:02}")
                    };
                    PlaylistTrack {
                        id: id.clone(),
                        title: title.into(),
                        artist: if index % 2 == 0 || provider == yandex {
                            "Фонари"
                        } else {
                            "Море"
                        }
                        .into(),
                        artists: Vec::new(),
                        artist_credits: Vec::new(),
                        album_ref: None,
                        album: Some(
                            if index < 2 {
                                "Дорога домой"
                            } else {
                                "Горизонт"
                            }
                            .into(),
                        ),
                        artwork: None,
                        added: Some(format!(
                            "2026-11-{}",
                            if index == 0 && (provider == spotify || provider == yandex) {
                                24
                            } else if index == 0 && provider == youtube {
                                23
                            } else if provider == youtube {
                                3 + index
                            } else {
                                21 - index
                            }
                        )),
                        duration: Some(if provider == yandex {
                            161
                        } else {
                            160 + index as u32 * 19
                        }),
                        media: Some(Media::Provider { provider, id }),
                    }
                })
                .collect();
            let entries = source_entries(provider, &profile, Collection::Liked(tracks)).into();
            self.receive_library_update(
                LibraryTab::Tracks,
                CollectionUpdate::Data {
                    provider,
                    profile,
                    entries,
                },
                cx,
            );
        }
        self.receive_library_update(
            LibraryTab::Tracks,
            CollectionUpdate::Links(MatchLinks {
                native: vec![(
                    ObjectRef {
                        provider: spotify,
                        kind: ObjectKind::Track,
                        id: "1AbCdEfgHiJkL0mNOpQR00".into(),
                    },
                    ObjectRef {
                        provider: youtube,
                        kind: ObjectKind::Track,
                        id: "xyzabc01_00".into(),
                    },
                )],
                ..Default::default()
            }),
            cx,
        );
        let local = ["Первые шаги", "Тихий вечер"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                crate::music::library::Entry::sample_file_for_capture(PlaylistTrack {
                    id: format!("file-{index}"),
                    title: title.into(),
                    artist: "Домашняя запись".into(),
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album_ref: None,
                    album: Some("Кассета".into()),
                    artwork: None,
                    added: Some(format!("2026-11-{}", 22 + index)),
                    duration: Some(230 + index as u32 * 17),
                    media: Some(Media::File(file.into())),
                })
            })
            .collect();
        self.receive_library_update(LibraryTab::Tracks, CollectionUpdate::Local(local), cx);
        self.rebuild_active_library(cx);
        cx.notify();
    }

    pub fn set_library_filters_for_capture(&mut self, cx: &mut Context<Self>) {
        let library = &mut self.music.collections;
        library.location.sources = vec![Scope::Local];
        library.location.downloaded = true;
        library.location.sort = crate::music::library::LibrarySort::Title;
        self.music
            .filter
            .update(cx, |input, cx| input.set_text("вечер", cx));
        self.filter_library("вечер".into(), cx);
        cx.notify();
    }

    #[cfg(windows)]
    pub fn sample_cached_track_for_capture(
        &mut self,
        audio: &std::path::Path,
        duration: u32,
        cx: &mut Context<Self>,
    ) -> gpui::Result<()> {
        use crate::{
            music::{library::EntryAction, likes::LikeIdentity},
            playback::QueueEntry,
            playlist::PlaylistKey,
            storage::{Store, StoreError},
        };

        let provider = ProviderId::Spotify;
        let source = &self.music.collections.sources[&provider];
        let Some(EntryAction::Track(playlist, track)) =
            source.entries.first().map(|entry| &entry.action)
        else {
            return Err(std::io::Error::other("Нет тестовой строки Spotify.").into());
        };
        let mut track = track.clone();
        track.duration = Some(duration);
        let identity = LikeIdentity::from_track(playlist, &track).ok_or(StoreError::InvalidData)?;
        let entry = QueueEntry {
            playlist: PlaylistKey::Local(0),
            playlist_revision: None,
            recommendations: Vec::new(),
            index: 0,
            track: PlaylistTrack {
                id: format!("liked:{}", serde_json::to_string(&identity)?),
                ..track.clone()
            },
        };
        let quality = self
            .player
            .read(cx)
            .sound_report()
            .1
            .quality
            .as_ref()
            .ok_or_else(|| std::io::Error::other("Нет данных libmpv для тестового файла."))?;
        let store = Store::open_default()?;
        store.publish_cached_audio(&entry, audio, quality, None)?;
        let profile = format!("capture-{}", provider.as_str());
        let entries = source_entries(provider, &profile, Collection::Liked(vec![track]));
        self.receive_library_update(
            LibraryTab::Tracks,
            CollectionUpdate::Data {
                provider,
                profile: profile.clone(),
                entries: entries.into(),
            },
            cx,
        );
        let downloads = store.cached_recordings()?;
        self.receive_library_update(
            LibraryTab::Tracks,
            CollectionUpdate::Downloads(downloads),
            cx,
        );
        let library = &mut self.music.collections;
        library.location.sources = vec![Scope::Provider { provider, profile }];
        library.location.downloaded = true;
        self.music
            .filter
            .update(cx, |input, cx| input.set_text("огни", cx));
        library.location.query = "огни".into();
        self.rebuild_active_library(cx);
        cx.notify();
        Ok(())
    }

    pub fn check_library_history_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.navigate(Route::Library(LibraryTab::Albums), window, cx);
        self.navigate(Route::Home, window, cx);
        self.workspace.routes.step(false);
        self.workspace.routes.step(false);
        self.show_route(window, cx);
    }

    pub fn sort_library_by_title_for_capture(&mut self, cx: &mut Context<Self>) {
        self.sort_library_for_capture(crate::music::library::LibrarySort::Title, cx);
    }

    pub fn sort_library_by_date_for_capture(&mut self, cx: &mut Context<Self>) {
        self.sort_library_for_capture(crate::music::library::LibrarySort::Recent, cx);
    }

    fn sort_library_for_capture(
        &mut self,
        sort: crate::music::library::LibrarySort,
        cx: &mut Context<Self>,
    ) {
        self.music.collections.location.sort = sort;
        self.rebuild_active_library(cx);
        cx.notify();
    }

    pub fn library_rank_of_title_for_capture(&self, title: &str) -> Option<usize> {
        let library = &self.music.collections;
        (0..library.row_len()).find(|&rank| {
            library
                .row_at(rank)
                .is_some_and(|row| row.entries().any(|entry| entry.title == title))
        })
    }

    pub fn press_library_jump_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library_jump_to_current(window, cx);
    }

    pub fn library_jump_state_for_capture(
        &self,
        rank: usize,
        window: &Window,
        cx: &gpui::App,
    ) -> Value {
        let player = self.player.read(cx);
        let viewport = self.liked_viewport_for_capture();
        let row = self
            .library_track_geometry_for_capture(rank, window)
            .map(|(row, _)| row);
        json!({
            "index": player.current_index(),
            "position": player.position(),
            "first_item": self.liked_audit_for_capture()["first_item"],
            "rank": rank,
            "row_visible": row.is_some(),
            "row_top_dip": row.map(|row| f32::from(row.top() - viewport.top())),
        })
    }
}
