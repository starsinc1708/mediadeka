use std::{path::PathBuf, sync::atomic::AtomicBool};

use gpui::{Bounds, Context, Pixels, Window};
use serde_json::{Value, json};

use crate::{
    music::{
        ObjectKind, ObjectRef,
        library::{CollectionUpdate, MatchLinks, Scope, source_entries, spotify_album_snapshot},
    },
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{Profile, ProviderId, collections::Collection},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{AccountSummary, CollectionKind, CollectionView},
    ui::{
        MainView,
        music::detail::hero_motion::cover_span,
        workspace::{LibraryTab, Page, Route},
    },
};

pub(super) const GROUP_TRACKS: usize = 40;
const GROUP_ALBUM: &str = "Кассета";
const GROUP_ARTIST: &str = "Домашняя запись";
const GROUP_PLAYLIST: &str = "Кассетная подборка";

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

    pub fn library_selection_ranks_for_capture(&self) -> Vec<usize> {
        let library = &self.music.collections;
        (0..library.row_len())
            .filter(|&rank| library.row_is_selected(rank))
            .collect()
    }

    pub fn library_visible_ranks_for_capture(&self, window: &Window) -> Vec<usize> {
        let viewport = self.liked_viewport_for_capture();
        (0..self.music.collections.row_len())
            .filter(|&rank| {
                self.library_track_geometry_for_capture(rank, window)
                    .is_some_and(|(row, _)| {
                        row.top() < viewport.bottom() && row.bottom() > viewport.top()
                    })
            })
            .collect()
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
                native: vec![
                    (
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
                    ),
                    (
                        ObjectRef {
                            provider: spotify,
                            kind: ObjectKind::Track,
                            id: "1AbCdEfgHiJkL0mNOpQR00".into(),
                        },
                        ObjectRef {
                            provider: yandex,
                            kind: ObjectKind::Track,
                            id: "100:400".into(),
                        },
                    ),
                ],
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

    pub fn play_library_row_for_capture(&mut self, rank: usize, cx: &mut Context<Self>) {
        let library = &self.music.collections;
        let Some(row) = library.row_at(rank) else {
            return;
        };
        let entry = row.entry(library.row_sources());
        let crate::music::library::EntryAction::Track(key, track) = &entry.action else {
            return;
        };
        let (key, track) = (key.clone(), track.clone());
        self.play_library_track(&key, &track, cx);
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
            "playback": self.playback_command_state_for_capture(cx),
            "position": player.position(),
            "first_item": self.liked_audit_for_capture()["first_item"],
            "rank": rank,
            "row_visible": row.is_some(),
            "row_top_dip": row.map(|row| f32::from(row.top() - viewport.top())),
        })
    }

    pub fn sample_selected_tracks_for_capture(
        &mut self,
        sound: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let titles = ["Первые шаги", "Тихий вечер"];
        let store = crate::storage::Store::open_default().map_err(|error| error.to_string())?;
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let mut local = Vec::new();
        for (index, title) in titles.iter().enumerate() {
            let path = sound.with_file_name(format!("mass-{index}.wav"));
            std::fs::copy(sound, &path).map_err(|error| error.to_string())?;
            let id = path.to_string_lossy().into_owned();
            let track = PlaylistTrack {
                id,
                title: (*title).into(),
                artist: "Домашняя запись".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: Some("Кассета".into()),
                artwork: None,
                added: Some(format!("2026-11-{}", 22 + index)),
                duration: Some(230 + index as u32 * 17),
                media: Some(Media::File(path)),
            };
            let identity =
                crate::music::likes::LikeIdentity::from_track(&PlaylistKey::Local(0), &track)
                    .ok_or_else(|| "Локальная запись без опознания.".to_owned())?;
            store
                .set_local_like(&identity, &track, true, &cancelled)
                .map_err(|error| error.to_string())?;
            local.push(crate::music::library::Entry::sample_file_for_capture(track));
        }
        self.receive_library_update(LibraryTab::Tracks, CollectionUpdate::Local(local), cx);
        self.rebuild_active_library(cx);
        cx.notify();
        Ok(())
    }

    pub fn sample_group_tracks_for_capture(
        &mut self,
        sound: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let local = (0..GROUP_TRACKS)
            .map(|index| {
                crate::music::library::Entry::sample_file_for_capture(PlaylistTrack {
                    id: format!("file-s{index:02}"),
                    title: format!("Кассетная запись {index:02}"),
                    artist: GROUP_ARTIST.into(),
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album_ref: None,
                    album: Some(GROUP_ALBUM.into()),
                    artwork: None,
                    added: Some(format!("2026-11-{:02}", 1 + index)),
                    duration: Some(180 + index as u32 * 7),
                    media: Some(Media::File(sound.into())),
                })
            })
            .collect();
        self.receive_library_update(LibraryTab::Tracks, CollectionUpdate::Local(local), cx);
        self.rebuild_active_library(cx);
        cx.notify();
    }

    pub async fn create_local_smart_playlist_for_capture() -> Result<i64, String> {
        crate::runtime::database()
            .spawn(|| {
                let store =
                    crate::storage::Store::open_default().map_err(|error| error.to_string())?;
                store
                    .create_smart_playlist(
                        GROUP_PLAYLIST,
                        &crate::storage::SmartPlaylistRules {
                            source: crate::storage::SmartSource::Local,
                            ..Default::default()
                        },
                    )
                    .map(|playlist| playlist.id)
                    .map_err(|error| error.to_string())
            })
            .await
    }

    pub fn open_smart_playlist_for_capture(
        &mut self,
        id: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(Route::SmartPlaylist(id), window, cx);
    }

    pub fn smart_playlist_ready_for_capture(&self) -> bool {
        self.smart_playlist().is_some() && self.music.collections.library_pages.is_some()
    }

    pub fn open_albums_page_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Albums, window, cx);
    }

    pub fn open_artists_page_for_capture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Artists, window, cx);
    }

    pub fn reset_library_location_for_capture(&mut self, cx: &mut Context<Self>) {
        self.music.collections.location = crate::ui::workspace::LibraryLocation::default();
        self.rebuild_active_library(cx);
        cx.notify();
    }

    pub fn open_local_group_for_capture(
        &mut self,
        artist: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Result<()> {
        use crate::music::library::LibraryGroup;

        let group = match (self.music_page(), artist) {
            (Page::Artists, true) => LibraryGroup::Artist(GROUP_ARTIST.into()),
            (Page::Albums, false) => LibraryGroup::Album {
                title: GROUP_ALBUM.into(),
                artist: GROUP_ARTIST.into(),
            },
            _ => {
                return Err(std::io::Error::other("Открылась другая страница медиатеки.").into());
            }
        };
        self.open_library_group(group.clone(), window, cx);
        if self.music_page() != Page::Tracks
            || self.music.collections.location.group.as_ref() != Some(&group)
        {
            return Err(std::io::Error::other("Не открылась локальная группа треков.").into());
        }
        Ok(())
    }

    pub fn sync_audit_for_capture(&self) -> Value {
        let library = &self.music.collections;
        json!({
            "request": self.music.request.is_some(),
            "loading": self.music_request_pending(),
            "rows": library.row_len(),
            "caption": library.sync.caption(),
            "loading_label": library.sync.loading_label(),
            "refreshing_label": library.sync.refreshing_label(),
            "updated": library.sync.updated,
            "errors": library.errors.iter().map(|(provider, (message, _))| json!({
                "provider": provider.as_str(),
                "message": message,
            })).collect::<Vec<_>>(),
        })
    }

    pub fn show_capture_accounts_for_capture(
        &mut self,
        accounts: Vec<(ProviderId, String)>,
        cx: &mut Context<Self>,
    ) {
        let accounts = accounts
            .into_iter()
            .map(|(provider, id)| AccountSummary {
                provider,
                profile: Profile {
                    id,
                    name: "Стенд приёмки".into(),
                },
            })
            .collect();
        let request = self.state.begin(Intent::Startup);
        self.state.finish(
            &request,
            Screen::Home(HomeView {
                session: ActiveSession::Guest,
                content: HomeContent::Loading,
                accounts,
                switch_issue: None,
            }),
        );
        self.load_like_defaults(cx);
        cx.notify();
    }

    pub fn refresh_sync_library_for_capture(&mut self, cx: &mut Context<Self>) {
        self.refresh_library(cx);
    }

    pub fn sample_jellyfin_for_capture(
        &mut self,
        profile: &str,
        ids: &[&str],
        cx: &mut Context<Self>,
    ) {
        let provider = ProviderId::Jellyfin;
        let tracks = ids
            .iter()
            .enumerate()
            .map(|(index, id)| PlaylistTrack {
                id: (*id).into(),
                title: format!("Стендовая запись {index:02}"),
                artist: "Стенд".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: Some("Стенд".into()),
                artwork: None,
                added: None,
                duration: Some(120),
                media: Some(Media::Provider {
                    provider,
                    id: (*id).into(),
                }),
            })
            .collect();
        let entries = source_entries(provider, profile, Collection::Liked(tracks));
        self.receive_library_update(
            LibraryTab::Tracks,
            CollectionUpdate::Data {
                provider,
                profile: profile.into(),
                entries: entries.into(),
            },
            cx,
        );
        self.rebuild_active_library(cx);
        cx.notify();
    }

    pub async fn connect_jellyfin_stand_for_capture(
        server: String,
        user: String,
    ) -> Result<String, String> {
        crate::runtime::database()
            .spawn(move || {
                use crate::providers::{Capabilities, Credentials, Profile, Session};
                let store =
                    crate::storage::Store::open_default().map_err(|error| error.to_string())?;
                let profile_id = format!("{server}#{user}");
                let token = user.clone();
                let session = Session {
                    provider: ProviderId::Jellyfin,
                    profile: Profile {
                        id: profile_id.clone(),
                        name: user,
                    },
                    credentials: Credentials::Jellyfin {
                        server,
                        device: "capture-stand".into(),
                        access_token: token,
                    },
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: true,
                    },
                };
                store
                    .connect_account(&session, || Some(()), || {})
                    .map_err(|error| error.to_string())?;
                if let Ok(Some(account)) = store.account(ProviderId::Jellyfin, &profile_id) {
                    eprintln!(
                        "capture stand account {:?} credentials {:?}",
                        account.profile.id,
                        store.credentials(&account).ok().flatten().is_some()
                    );
                }
                Ok(profile_id)
            })
            .await
    }

    pub async fn disconnect_jellyfin_stand_for_capture(profile: String) -> Result<(), String> {
        if !profile.starts_with("http://127.0.0.1:") {
            return Err("Ожидалось подключение к стенду Jellyfin на loopback.".into());
        }
        crate::runtime::database()
            .spawn(move || {
                let store =
                    crate::storage::Store::open_default().map_err(|error| error.to_string())?;
                store
                    .disconnect_account(ProviderId::Jellyfin, &profile, || Some(()))
                    .map_err(|error| error.to_string())?
                    .map(|_| ())
                    .ok_or_else(|| "Не закрыто подключение стенда Jellyfin.".to_owned())
            })
            .await
    }

    pub async fn connect_opensubsonic_stand_for_capture(
        server: String,
        user: String,
    ) -> Result<String, String> {
        crate::runtime::database()
            .spawn(move || {
                use crate::providers::{
                    Capabilities, Credentials, OpenSubsonicAuth, Profile, Session,
                };
                let store =
                    crate::storage::Store::open_default().map_err(|error| error.to_string())?;
                let profile_id = format!("{server}#{user}");
                let session = Session {
                    provider: ProviderId::OpenSubsonic,
                    profile: Profile {
                        id: profile_id.clone(),
                        name: user.clone(),
                    },
                    credentials: Credentials::OpenSubsonic {
                        server,
                        username: user.clone(),
                        auth: OpenSubsonicAuth::ApiKey { key: user },
                    },
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: true,
                    },
                };
                store
                    .connect_account(&session, || Some(()), || {})
                    .map_err(|error| error.to_string())?;
                Ok(profile_id)
            })
            .await
    }

    pub fn selection_playlists_open_for_capture(&mut self, cx: &mut Context<Self>) {
        if !self.music.collections.selection_playlists_open {
            self.selection_playlists_toggle(cx);
        }
    }

    pub fn selection_add_to_local_playlist_for_capture(&mut self, id: i64, cx: &mut Context<Self>) {
        self.selection_add_to_playlist(id, cx);
    }

    pub fn selection_save_favorites_for_capture(&mut self, cx: &mut Context<Self>) {
        self.set_like_defaults_for_capture(vec![Some(ProviderId::Jellyfin)]);
        self.selection_save_favorites(cx);
    }

    pub fn remote_playlist_error_for_capture(&self) -> Option<String> {
        self.music
            .collections
            .selection_remote
            .choices
            .as_ref()?
            .as_ref()
            .err()
            .cloned()
    }

    pub fn remote_playlist_choices_for_capture(&self) -> Option<usize> {
        self.music
            .collections
            .selection_remote
            .choices
            .as_ref()?
            .as_ref()
            .ok()
            .map(|choices| choices.targets.len())
    }

    pub fn selection_choose_remote_playlist_for_capture(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        self.selection_choose_remote_playlist(
            self.music.collections.selection_remote.epoch(),
            index,
            cx,
        );
    }

    pub fn selection_cancel_remote_playlist_for_capture(&mut self, cx: &mut Context<Self>) {
        self.selection_cancel_remote_playlist(self.music.collections.selection_remote.epoch(), cx);
    }

    pub fn selection_confirm_remote_playlist_for_capture(&mut self, cx: &mut Context<Self>) {
        self.selection_confirm_remote_playlist(self.music.collections.selection_remote.epoch(), cx);
    }
}
