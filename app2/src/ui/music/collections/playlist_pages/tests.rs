use gpui::{
    AnyWindowHandle, InputEvent, ListOffset, MouseButton, MouseDownEvent, MouseUpEvent,
    ScrollDelta, ScrollWheelEvent, TestAppContext, point, px, size,
};

use crate::{
    appearance::Appearance,
    music::library::{playlist_entry, source_entries},
    providers::{Home, HomeItem, Profile, ProviderId, collections::Collection},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{AccountSummary, LocalPlaylistSummary, Snapshot},
    ui::{music::detail::hero_motion::cover_span, workspace::Route},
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
        playlist_pages: Some(PlaylistPages::default()),
        ..Library::default()
    };
    library.publish_test_playlist_snapshot(false);
    library
}

fn request(library: &Library, visible: Range<usize>) -> PageRequest {
    let generation = library
        .playlist_pages
        .as_ref()
        .unwrap()
        .current
        .as_ref()
        .unwrap()
        .clone();
    PageRequest {
        range: chunk_window(&visible, generation.total),
        generation,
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
    let pages = library.playlist_pages.as_mut().unwrap();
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

    let pages = library.playlist_pages.as_mut().unwrap();
    assert!(pages.prepare_read(&cached).is_none());
    assert!(token.load(Ordering::Acquire));
    assert!(!library.finish_playlist_read(&token, Ok(held), false));
    assert!(library.row_at(15).is_some());
    assert!(library.row_at(896).is_none());
    assert!(
        library
            .playlist_pages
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
    assert!(library.finish_playlist_read(&token, Err(error), false));
    assert_eq!(library.collection_error(), Some(&message));
    assert!(!library.playlist_loading());
    assert!(library.row_at(15).is_some());
    assert!(library.row_at(896).is_none());

    for visible in [896..920, 896..920, 896..903, 0..24] {
        let next = request(&library, visible);
        let pages = library.playlist_pages.as_mut().unwrap();
        assert!(pages.prepare_read(&next).is_none());
        assert!(pages.read.is_none());
    }

    library.retry_playlist_window();
    assert!(library.collection_error().is_none());
    let distant = request(&library, 896..920);
    let (token, result) = hold_read(&mut library, distant);
    assert!(library.finish_playlist_read(&token, result, false));
    assert!(library.row_at(896).is_some());
}

#[test]
fn large_grid_loads_every_visible_rank_from_bounded_sql_chunks() {
    let mut library = library(3_000);
    let grid = Grid::new(7_400., 112);
    let visible = grid.columns..grid.columns * (4_000.0 / grid.row_height()).ceil() as usize;
    assert!(visible.len() > 512);

    let large = request(&library, visible.clone());
    let (token, result) = hold_read(&mut library, large);
    let page = result.unwrap();
    assert!(page.chunks.len() > 4);
    assert!(!page.chunks.contains_key(&0));
    assert!(page.chunks.values().all(|rows| rows.len() <= CHUNK_SIZE));
    assert!(library.finish_playlist_read(&token, Ok(page), false));
    for rank in visible.clone() {
        let row = library.row_at(rank).unwrap();
        assert_eq!(
            row.entry(library.row_source()).title,
            format!("Playlist {rank:04}")
        );
    }
    let steady = request(&library, visible);
    let pages = library.playlist_pages.as_mut().unwrap();
    assert!(pages.prepare_read(&steady).is_none());
    assert!(pages.read.is_none());
}

#[test]
fn failed_first_page_preserves_the_saved_key_and_offset_until_retry() {
    let mut library = library(2_000);
    let key = library.row_at(16).unwrap().entry(None).key.clone();
    let position = LibraryScroll {
        row: Some(key.clone()),
        offset: ListOffset {
            item_ix: 17,
            offset_in_item: px(7.),
        },
    };
    library.install_playlist_results(library.results.clone(), position.clone(), false);
    let removed = request(&library, 0..24).generation;
    assert!(library.revoke_playlist_projection());
    let request = PageRequest {
        generation: removed,
        range: 0..24,
        position: Some(position),
        fallback: 16,
        ready: true,
        loading: false,
    };
    let (token, _) = hold_read(&mut library, request);
    assert!(library.finish_playlist_read(&token, Err(StoreError::InvalidData), false));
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
            library.location.source = Some(first.0.clone());
            library.publish_test_playlist_snapshot(false);
            assert_eq!(library.row_len(), 400);
        })
        .unwrap();
    cx.run_until_parked();
    let span = cover_span(("library", &first));
    let card = raw
        .update(&mut cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.rendered_span(span).unwrap().center()
        })
        .unwrap();
    raw.update(&mut cx, |_, window, cx| {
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
    })
    .unwrap();
    window
        .update(&mut cx, |view, _, cx| {
            let library = &mut view.music.collections;
            let actions = library.playlist_actions();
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
            assert!(!library.finish_playlist_read(&stale, reply, false));
            assert!(!library.accepts_playlist_actions(actions.as_ref()));
            assert_eq!(library.row_len(), 0);
            assert!(library.location.source.is_none());
            assert!(library.row_rank(&first).is_none());
            view.rebuild_active_library(cx);
        })
        .unwrap();

    raw.update(&mut cx, |_, window, cx| {
        assert!(window.rendered_span(span).is_some());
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
                PlaylistGeneration::new(index, None, "", false, library.location.sort).unwrap(),
            );
            let pages = library.playlist_pages.as_mut().unwrap();
            pages.build = None;
            pages.candidate = Some(generation);
            view.request_playlist_window(cx);
            let library = &mut view.music.collections;
            let token = library
                .playlist_pages
                .as_ref()
                .unwrap()
                .read
                .as_ref()
                .unwrap()
                .cancelled
                .clone();
            let error = StoreError::Sqlite(rusqlite::Error::InvalidQuery);
            assert!(library.finish_playlist_read(&token, Err(error), false));
            assert!(library.collection_error().is_some());
            assert_eq!(library.row_len(), 0);
            assert!(library.row_at(0).is_none());
            assert!(library.row_at(256).is_none());
            assert!(!library.playlist_loading());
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
                library.row_at(0).unwrap().entry(library.row_source()).title,
                "Surviving local playlist"
            );
            assert!(library.row_rank(&first).is_none());
        })
        .unwrap();
}
