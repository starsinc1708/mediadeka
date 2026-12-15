use gpui::{
    AnyWindowHandle, InputEvent, ListOffset, MouseButton, MouseDownEvent, MouseUpEvent,
    ScrollDelta, ScrollWheelEvent, TestAppContext, point, px, size,
};

use crate::{
    appearance::Appearance,
    music::library::{EntryAction, LibraryGroup, playlist_entry, source_entries},
    playback::{Playback, QueueEntry, QueueResume, Repeat},
    playlist::{PlaylistKey, PlaylistTrack},
    providers::{Home, HomeItem, Profile, ProviderId, collections::Collection},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{AccountSummary, LocalPlaylistSummary, Snapshot},
    ui::{
        music::detail::hero_motion::cover_span,
        workspace::{LibraryTab, Route},
    },
};

use super::{
    super::{CollectionUpdate, cards::Grid},
    *,
};

fn library(total: i64) -> Library {
    let mut library = Library {
        local: (0..total)
            .map(|id| {
                playlist_entry(&LocalPlaylistSummary {
                    id,
                    name: format!("Playlist {id:04}"),
                    track_count: 0,
                    added: None,
                    has_files: false,
                })
            })
            .collect(),
        library_pages: Some(LibraryPages::default()),
        ..Library::default()
    };
    library.publish_test_library_snapshot(false);
    library
}

fn request(library: &Library, visible: Range<usize>) -> PageRequest {
    let generation = library
        .library_pages
        .as_ref()
        .unwrap()
        .current
        .as_ref()
        .unwrap()
        .clone();
    PageRequest {
        range: chunk_window(&visible, generation.total),
        generation,
        current: None,
        position: None,
        fallback: 0,
        ready: true,
        loading: false,
    }
}

fn hold_read(
    library: &mut Library,
    request: PageRequest,
) -> (Arc<AtomicBool>, Result<Page, StoreError>) {
    let pages = library.library_pages.as_mut().unwrap();
    let missing = pages.prepare_read(&request).unwrap();
    let result = request.load(missing);
    let token = Arc::new(AtomicBool::new(false));
    pages.request = Some(Arc::new(request));
    pages.read = Some(Job {
        cancelled: token.clone(),
        _task: Task::ready(()),
    });
    (token, result)
}

#[test]
fn returning_to_cached_window_discards_held_sql_reply() {
    let mut library = library(2_000);
    let cached = request(&library, 0..24);
    let distant = request(&library, 896..920);
    let (token, result) = hold_read(&mut library, distant);
    let held = result.unwrap();
    assert!(held.chunks.contains_key(&896));

    let pages = library.library_pages.as_mut().unwrap();
    assert!(pages.prepare_read(&cached).is_none());
    assert!(token.load(Ordering::Acquire));
    assert!(!library.finish_library_read(&token, Ok(held), false));
    assert!(library.row_at(15).is_some());
    assert!(library.row_at(896).is_none());
    assert!(
        library
            .library_pages
            .as_mut()
            .unwrap()
            .prepare_read(&cached)
            .is_none()
    );
}

#[test]
fn failed_window_keeps_cached_rows_and_waits_for_explicit_retry() {
    let mut library = library(2_000);
    let distant = request(&library, 896..920);
    let (token, _) = hold_read(&mut library, distant);
    let error = StoreError::Sqlite(rusqlite::Error::InvalidQuery);
    let message = error.to_string();
    assert!(library.finish_library_read(&token, Err(error), false));
    assert_eq!(library.collection_error(), Some(&message));
    assert!(!library.projection_loading());
    assert!(library.row_at(15).is_some());
    assert!(library.row_at(896).is_none());

    for visible in [896..920, 896..920, 896..903, 0..24] {
        let next = request(&library, visible);
        let pages = library.library_pages.as_mut().unwrap();
        assert!(pages.prepare_read(&next).is_none());
        assert!(pages.read.is_none());
    }

    library.retry_library_projection();
    assert!(library.collection_error().is_none());
    let distant = request(&library, 896..920);
    let (token, result) = hold_read(&mut library, distant);
    assert!(library.finish_library_read(&token, result, false));
    assert!(library.row_at(896).is_some());
}

#[test]
fn large_grid_loads_every_visible_rank_from_bounded_sql_chunks() {
    let mut library = library(3_000);
    let actions = library.library_action_token();
    let grid = Grid::new(7_400.);
    let visible = grid.columns..grid.columns * (4_000.0 / grid.row_height()).ceil() as usize;
    assert!(visible.len() > 512);

    let large = request(&library, visible.clone());
    let (token, result) = hold_read(&mut library, large);
    let page = result.unwrap();
    assert!(page.chunks.len() > 4);
    assert!(!page.chunks.contains_key(&0));
    assert!(page.chunks.values().all(|rows| rows.len() <= CHUNK_SIZE));
    assert!(library.finish_library_read(&token, Ok(page), false));
    assert!(library.accepts_library_action(actions.as_ref()));
    for rank in visible.clone() {
        let row = library.row_at(rank).unwrap();
        assert_eq!(
            row.entry(library.row_sources()).title,
            format!("Playlist {rank:04}")
        );
    }
    let steady = request(&library, visible);
    let pages = library.library_pages.as_mut().unwrap();
    assert!(pages.prepare_read(&steady).is_none());
    assert!(pages.read.is_none());
}

#[test]
fn failed_group_projection_cannot_plan_from_the_previous_filter() {
    let tracks = Collection::Liked(vec![PlaylistTrack {
        id: "local-track".into(),
        title: "Fixture recording".into(),
        artist: "Fixture artist".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: None,
        artwork: None,
        added: None,
        duration: None,
        media: None,
    }]);
    let mut entries = source_entries(ProviderId::Spotify, "fixture", tracks);
    let first = &mut entries[0];
    first.key.0 = Scope::Local;
    first.downloaded = true;
    if let EntryAction::Track(key, _) = &mut first.action {
        *key = PlaylistKey::Local(1);
    }
    let mut library = Library {
        local: entries.into(),
        library_pages: Some(LibraryPages::default()),
        ..Default::default()
    };
    library.location.group = Some(LibraryGroup::Artist("Fixture artist".into()));
    library.location.sources = vec![Scope::Local];
    library.publish_test_library_snapshot(false);
    assert_eq!(
        library.local_group_projection().unwrap().results.downloaded,
        1
    );
    library.location.query = "excluded".into();
    let token = Arc::new(AtomicBool::new(false));
    let pages = library.library_pages.as_mut().unwrap();
    pages.build = Some(Job {
        cancelled: token.clone(),
        _task: Task::ready(()),
    });
    assert!(library.local_group_projection().is_none());
    assert!(
        library
            .library_pages
            .as_mut()
            .unwrap()
            .finish_build(&token, Err(StoreError::InvalidData))
    );
    assert_eq!(library.row_len(), 1);
    assert!(!library.projection_loading());
    assert!(library.collection_error().is_some());
    assert!(library.local_group_projection().is_none());
    library.publish_test_library_snapshot(false);
    assert_eq!(library.local_group_projection().unwrap().total, 0);
}

#[test]
fn newer_queue_playback_supersedes_group_start_without_fencing_append() {
    let mut playback = Playback::without_audio_worker();
    let scheduled = playback.queue_playback_revision();
    let entry = QueueEntry {
        playlist: PlaylistKey::Local(1),
        playlist_revision: None,
        index: 0,
        track: PlaylistTrack {
            id: "replacement".into(),
            title: "Replacement".into(),
            artist: String::new(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: None,
            media: None,
        },
        recommendations: Vec::new(),
    };
    let mut second = entry.clone();
    second.index = 1;
    second.track.id = "selected".into();
    playback.restore_queue(QueueResume {
        plan: serde_json::from_value(serde_json::json!({
            "session": "replacement-fixture",
            "entries": [{ "entry": entry, "autoplay": false }, { "entry": second, "autoplay": false }],
            "order": [0, 1],
            "shuffle": false,
        }))
        .unwrap(),
        progress: serde_json::from_value(serde_json::json!({
            "current": 0,
            "position_ms": 1000,
            "repeat": Repeat::Off,
        }))
        .unwrap(),
    });
    assert!(playback.dormant());
    let replacement = playback.queue_playback_revision();
    assert_ne!(scheduled, replacement);
    let replacement_revision = playback.queue_replacement_revision();
    assert!(playback.suspend_for_video().is_none());
    playback.play_queued(1);
    assert_eq!(playback.current_index(), Some(0));
    assert_eq!(playback.queue_playback_revision(), replacement);
    assert_eq!(playback.position(), 1.);
    playback.finish_video_suspend(None);
    playback.release_video();
    playback.play_queued(1);
    assert_eq!(playback.current_index(), Some(1));
    assert_eq!(playback.queue_replacement_revision(), replacement_revision);
    let selection = playback.queue_playback_revision();
    assert_ne!(selection, replacement);
    playback.previous();
    assert_eq!(playback.current_index(), Some(0));
    assert_eq!(playback.queue_playback_revision(), selection);
    let mut pages = LibraryPages::default();
    let pending = |action, playback_revision| {
        let token = Arc::new(AtomicBool::new(false));
        (
            token.clone(),
            GroupPlayback {
                job: Job {
                    cancelled: token,
                    _task: Task::ready(()),
                },
                action,
                playback_revision,
            },
        )
    };
    for (old, current) in [(scheduled, replacement), (replacement, selection)] {
        for action in [PlaybackAction::Play, PlaybackAction::Shuffle] {
            let (token, job) = pending(action, old);
            pages.group_playback = Some(job);
            assert!(pages.finish_group_playback(&token, current).is_none());
            assert!(pages.group_playback.is_none());
        }
    }
    let (token, job) = pending(PlaybackAction::Play, scheduled);
    pages.group_playback = Some(job);
    assert!(matches!(
        pages.finish_group_playback(&token, scheduled),
        Some(PlaybackAction::Play)
    ));
    let (token, job) = pending(PlaybackAction::Append, scheduled);
    pages.group_playback = Some(job);
    assert!(matches!(
        pages.finish_group_playback(&token, selection),
        Some(PlaybackAction::Append)
    ));
}

#[test]
fn failed_first_page_preserves_the_saved_key_and_offset_until_retry() {
    let mut library = library(2_000);
    let key = library.row_at(16).unwrap().entry(&[]).key.clone();
    let position = LibraryScroll {
        row: Some(key.clone()),
        offset: ListOffset {
            item_ix: 17,
            offset_in_item: px(7.),
        },
    };
    library.install_projected_results(library.results.clone(), position.clone(), false);
    let removed = request(&library, 0..24).generation;
    assert!(library.revoke_library_projection());
    let request = PageRequest {
        generation: removed,
        range: 0..24,
        current: None,
        position: Some(position),
        fallback: 16,
        ready: true,
        loading: false,
    };
    let (token, _) = hold_read(&mut library, request);
    assert!(library.finish_library_read(&token, Err(StoreError::InvalidData), false));
    library.finish_position();
    let preserved = library.scroll();
    assert_eq!(preserved.row, Some(key));
    assert_eq!(preserved.offset.item_ix, 17);
    assert_eq!(preserved.offset.offset_in_item, px(7.));
}

#[test]
fn revoked_playlist_scope_rejects_stale_click_and_failed_replacement() {
    let provider = ProviderId::Spotify;
    let profile = "revoked-fixture";
    let entries: Arc<[_]> = source_entries(
        provider,
        profile,
        Collection::Playlists(
            (0..400)
                .map(|id| HomeItem {
                    id: format!("spotify:playlist:Playlist{id:014}"),
                    title: format!("Remote playlist {id:04}"),
                    subtitle: String::new(),
                    artwork: None,
                    url: None,
                })
                .collect(),
        ),
    )
    .into();
    let first = entries[0].key.clone();
    let mut cx = TestAppContext::single();
    let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
        crate::ui::theme::install(cx);
        MainView::new(window, cx, false, Some(true), Appearance::default())
    });
    let raw = AnyWindowHandle::from(window);
    window
        .update(&mut cx, |view, _, cx| {
            let startup = view.state.begin(Intent::Startup);
            view.state.finish(
                &startup,
                Screen::Home(HomeView {
                    session: ActiveSession::Guest,
                    content: HomeContent::Fresh(Snapshot::received(Home {
                        title: String::new(),
                        items: Vec::new(),
                        sections: Vec::new(),
                    })),
                    accounts: vec![AccountSummary {
                        provider,
                        profile: Profile {
                            id: profile.into(),
                            name: "Fixture".into(),
                        },
                    }],
                    switch_issue: None,
                }),
            );
            view.workspace
                .routes
                .push(Route::Library(LibraryTab::Playlists));
            view.open_music_route(cx);
            view.music.request.take();
            assert!(view.receive_library_update(
                LibraryTab::Playlists,
                CollectionUpdate::Data {
                    provider,
                    profile: profile.into(),
                    entries
                },
                cx,
            ));
            let library = &mut view.music.collections;
            library.local = vec![playlist_entry(&LocalPlaylistSummary {
                id: 1,
                name: "Surviving local playlist".into(),
                track_count: 0,
                added: None,
                has_files: false,
            })]
            .into();
            library.location.sources = vec![first.0.clone()];
            library.publish_test_library_snapshot(false);
            assert_eq!(library.row_len(), 400);
        })
        .unwrap();
    cx.run_until_parked();
    let span = cover_span(("library", &first));
    raw.update(&mut cx, |root, window, cx| {
        window.draw(cx).clear(cx);
        let card = window.rendered_span(span).unwrap().center();
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: card,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        root.downcast::<MainView>().unwrap().update(cx, |view, cx| {
            let library = &mut view.music.collections;
            let actions = library.library_action_token();
            let distant = request(library, 256..280);
            let (stale, reply) = hold_read(library, distant);
            assert!(reply.as_ref().unwrap().chunks.contains_key(&256));
            assert!(view.receive_library_update(
                LibraryTab::Playlists,
                CollectionUpdate::Error {
                    provider,
                    profile: profile.into(),
                    message: "Revoked".into(),
                    hide: true,
                },
                cx,
            ));
            let library = &mut view.music.collections;
            assert!(stale.load(Ordering::Acquire));
            assert!(!library.finish_library_read(&stale, reply, false));
            assert!(!library.accepts_library_action(actions.as_ref()));
            assert_eq!(library.row_len(), 0);
            assert!(library.location.sources.is_empty());
            assert!(library.row_rank(&first).is_none());
            view.rebuild_active_library(cx);
        });
        assert_eq!(
            window.rendered_span(span).map(|bounds| bounds.center()),
            Some(card)
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: card,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            ScrollWheelEvent {
                position: card,
                delta: ScrollDelta::Pixels(point(px(0.), -px(18_000.))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    window
        .update(&mut cx, |view, _, cx| {
            assert!(view.music_page().library_tab() == Some(LibraryTab::Playlists));
            let library = &mut view.music.collections;
            assert!(library.row_at(256).is_none());
            let index = LibraryIndex::build([library.local.clone()], &library.matches);
            let generation = Arc::new(
                LibraryGeneration::new(index, &[], None, "", false, library.location.sort).unwrap(),
            );
            let pages = library.library_pages.as_mut().unwrap();
            pages.build = None;
            pages.candidate = Some(generation);
            view.request_library_window(cx);
            let library = &mut view.music.collections;
            let token = library
                .library_pages
                .as_ref()
                .unwrap()
                .read
                .as_ref()
                .unwrap()
                .cancelled
                .clone();
            let error = StoreError::Sqlite(rusqlite::Error::InvalidQuery);
            assert!(library.finish_library_read(&token, Err(error), false));
            assert!(library.collection_error().is_some());
            assert_eq!(library.row_len(), 0);
            assert!(library.row_at(0).is_none());
            assert!(library.row_at(256).is_none());
            assert!(!library.projection_loading());
            view.load_music_collections(LibraryTab::Playlists, cx);
            view.music.request.take();
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |view, _, _| {
            let library = &view.music.collections;
            assert_eq!(library.row_len(), 1);
            assert!(library.collection_error().is_none());
            assert_eq!(
                library
                    .row_at(0)
                    .unwrap()
                    .entry(library.row_sources())
                    .title,
                "Surviving local playlist"
            );
            assert!(library.row_rank(&first).is_none());
        })
        .unwrap();
}

fn liked_track(id: &str, provider: ProviderId) -> crate::playlist::PlaylistTrack {
    crate::playlist::PlaylistTrack {
        id: id.into(),
        title: "Огни".into(),
        artist: "Фонари".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album_ref: None,
        album: Some("Дорога домой".into()),
        artwork: None,
        added: None,
        duration: Some(200),
        media: Some(crate::playlist::Media::Provider {
            provider,
            id: id.into(),
        }),
    }
}

fn merged_library() -> Library {
    let spotify = ProviderId::Spotify;
    let youtube = ProviderId::YouTubeMusic;
    let mut library = Library {
        sources: [
            (
                spotify,
                super::super::Source {
                    entries: source_entries(
                        spotify,
                        "profile",
                        Collection::Liked(vec![liked_track("0000000000000000000001", spotify)]),
                    )
                    .into(),
                },
            ),
            (
                youtube,
                super::super::Source {
                    entries: source_entries(
                        youtube,
                        "profile",
                        Collection::Liked(vec![liked_track("aBCdeFGhijk", youtube)]),
                    )
                    .into(),
                },
            ),
        ]
        .into(),
        library_pages: Some(LibraryPages::default()),
        ..Library::default()
    };
    library.matches.native.push((
        library.sources[&spotify].entries[0].object().unwrap(),
        library.sources[&youtube].entries[0].object().unwrap(),
    ));
    library.publish_test_library_snapshot(false);
    library
}

#[test]
fn current_rank_finds_a_merged_row_by_any_member_key() {
    let library = merged_library();
    assert_eq!(library.row_len(), 1);
    let keys: Vec<_> = library
        .row_at(0)
        .unwrap()
        .entries()
        .map(|entry| entry.key.clone())
        .collect();
    assert_eq!(keys.len(), 2);
    for key in &keys {
        assert_eq!(library.current_rank(key), Some(0));
    }
}

#[test]
fn current_rank_is_none_when_the_recording_is_outside_the_projection() {
    let library = merged_library();
    let outside = crate::music::library::EntryKey(
        crate::music::library::Scope::Local,
        crate::music::library::EntryId::Source("missing".into()),
    );
    assert_eq!(library.current_rank(&outside), None);
}

#[test]
fn selected_tracks_survive_page_eviction_but_not_projection_replacement() {
    let provider = ProviderId::Spotify;
    let tracks = (0..640)
        .map(|i| {
            let mut track = liked_track(&format!("t{i:04}"), provider);
            track.title = format!("Song {i:04}");
            track
        })
        .collect();
    let mut library = Library {
        sources: [(
            provider,
            super::super::Source {
                entries: source_entries(provider, "profile", Collection::Liked(tracks)).into(),
            },
        )]
        .into(),
        library_pages: Some(LibraryPages::default()),
        ..Library::default()
    };
    library.publish_test_library_snapshot(false);
    let first = library.row_key(0).unwrap();
    library.selection_click(0, true, false);
    let page = request(&library, 512..536);
    let (token, result) = hold_read(&mut library, page);
    assert!(library.finish_library_read(&token, result, false));
    assert!(library.row_at(0).is_none());
    let second = library.row_key(512).unwrap();
    library.selection_toggle(512);
    assert_eq!(library.selection_len(), 2);
    let ids = library
        .selection_tracks()
        .into_iter()
        .map(|(key, track)| match key {
            PlaylistKey::Source {
                provider,
                profile: Some(profile),
                ..
            } => EntryKey(
                Scope::Provider { provider, profile },
                crate::music::library::EntryId::Source(track.id),
            ),
            other => panic!("unexpected source: {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(ids, [first, second]);
    assert!(library.revoke_library_projection());
    assert!(library.selection_tracks().is_empty());
}
