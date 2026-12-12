use gpui::Context;

#[cfg(any(test, feature = "capture"))]
use crate::storage::CollectionView;

use crate::{
    storage::{
        CollectionDisplay, CollectionDisplayChange, CollectionKind, LocalChange, LocalChangeState,
        Store,
    },
    ui::{MainView, workspace::LibraryTab},
};

#[derive(Default)]
pub(in crate::ui::music) struct CollectionViews {
    albums: Option<CollectionDisplay>,
    artists: Option<CollectionDisplay>,
    playlists: Option<CollectionDisplay>,
    error: Option<String>,
    loading: [bool; 3],
    saving: [bool; 3],
    pending: [[Option<CollectionDisplayChange>; 2]; 3],
}

fn slot_index(kind: CollectionKind) -> usize {
    match kind {
        CollectionKind::Albums => 0,
        CollectionKind::Playlists => 1,
        CollectionKind::Artists => 2,
    }
}

fn apply_change(display: &mut CollectionDisplay, change: CollectionDisplayChange) {
    match change {
        CollectionDisplayChange::View(view) => display.view = view,
        CollectionDisplayChange::CardEdge(edge) => display.card_edge = edge,
    }
}

impl LibraryTab {
    pub(super) fn collection_kind(self) -> Option<CollectionKind> {
        match self {
            Self::Albums => Some(CollectionKind::Albums),
            Self::Playlists => Some(CollectionKind::Playlists),
            Self::Tracks => None,
            Self::Artists => Some(CollectionKind::Artists),
        }
    }
}

impl CollectionViews {
    #[cfg(feature = "capture")]
    pub(super) fn set_album_view_for_capture(&mut self, view: CollectionView) {
        self.albums.get_or_insert_with(Default::default).view = view;
    }

    pub(super) fn get(&self, kind: CollectionKind) -> CollectionDisplay {
        self.saved(kind).unwrap_or_default()
    }

    fn saved(&self, kind: CollectionKind) -> Option<CollectionDisplay> {
        match kind {
            CollectionKind::Albums => self.albums,
            CollectionKind::Artists => self.artists,
            CollectionKind::Playlists => self.playlists,
        }
    }

    pub(super) fn layout_ready(&self, kind: CollectionKind) -> bool {
        self.saved(kind).is_some() || !self.loading[slot_index(kind)]
    }

    fn slot(&mut self, kind: CollectionKind) -> &mut Option<CollectionDisplay> {
        match kind {
            CollectionKind::Albums => &mut self.albums,
            CollectionKind::Artists => &mut self.artists,
            CollectionKind::Playlists => &mut self.playlists,
        }
    }

    pub(super) fn load(&mut self, kind: CollectionKind, cx: &mut Context<MainView>) {
        let index = slot_index(kind);
        if self.slot(kind).is_some() || self.loading[index] {
            return;
        }
        self.loading[index] = true;
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::database()
                .spawn(move || {
                    Store::open_default().and_then(|store| store.collection_display(kind))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let views = &mut view.music.collection_views;
                views.loading[index] = false;
                match result {
                    Ok(display) if views.slot(kind).is_none() => {
                        *views.slot(kind) = Some(display);
                        views.error = None;
                    }
                    Ok(_) => {}
                    Err(error) => views.error = Some(crate::trf!("library.read-view-error", error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(
        &mut self,
        kind: CollectionKind,
        change: CollectionDisplayChange,
        cx: &mut Context<MainView>,
    ) {
        let index = slot_index(kind);
        apply_change(self.slot(kind).get_or_insert_with(Default::default), change);
        let field = usize::from(matches!(change, CollectionDisplayChange::CardEdge(_)));
        self.pending[index][field] = Some(change);
        if self.saving[index] {
            return;
        }
        self.saving[index] = true;
        cx.spawn(async move |view, cx| {
            loop {
                let change = view
                    .update(cx, |view, _| {
                        view.music.collection_views.pending[index]
                            .iter_mut()
                            .find_map(Option::take)
                    })
                    .ok()
                    .flatten();
                let Some(change) = change else {
                    break;
                };
                let result = crate::runtime::database()
                    .spawn(move || {
                        let store = Store::open_default()?;
                        match store.write_local_change(LocalChange::Collection(kind, change))? {
                            LocalChangeState::Applied => store.collection_display(kind).map(Some),
                            LocalChangeState::Pending(_) => Ok(None),
                        }
                    })
                    .await;
                let _ = view.update(cx, |view, cx| {
                    let views = &mut view.music.collection_views;
                    match result {
                        Ok(Some(mut display)) => {
                            for change in views.pending[index].iter().flatten().copied() {
                                apply_change(&mut display, change);
                            }
                            *views.slot(kind) = Some(display);
                            views.error = None;
                        }
                        Ok(None) => views.error = None,
                        Err(error) => {
                            views.error = Some(crate::trf!("library.save-view-error", error))
                        }
                    }
                    cx.notify();
                });
            }
            let _ = view.update(cx, |view, cx| {
                view.music.collection_views.saving[index] = false;
                view.finish_shutdown(cx);
            });
        })
        .detach();
    }

    pub(in crate::ui) fn is_saving(&self) -> bool {
        self.saving.contains(&true)
    }
}

impl MainView {
    pub(super) fn update_collection_display(
        &mut self,
        kind: CollectionKind,
        change: CollectionDisplayChange,
        cx: &mut Context<Self>,
    ) {
        let views = &mut self.music.collection_views;
        let current = views.get(kind);
        let same = match change {
            CollectionDisplayChange::View(view) => current.view == view,
            CollectionDisplayChange::CardEdge(edge) => current.card_edge == edge,
        };
        if same {
            return;
        }
        self.music.collections.reset_pending_row_offset();
        self.music.collection_views.save(kind, change, cx);
        cx.notify();
    }

    pub(super) fn collection_display_error(&self) -> Option<&str> {
        self.music.collection_views.error.as_deref()
    }
}

#[cfg(feature = "capture")]
impl MainView {
    pub fn collection_views_saving_for_capture(&self) -> bool {
        self.music.collection_views.is_saving()
    }

    pub fn saved_collection_view_for_capture(&self) -> Option<(&'static str, u16)> {
        let kind = self.music_page().library_tab()?.collection_kind()?;
        let saved = Store::open_default().ok()?.collection_display(kind).ok()?;
        Some((saved.view.as_str(), saved.card_edge))
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use gpui::{
        AnyWindowHandle, InputEvent, ListOffset, MouseButton, MouseDownEvent, ScrollDelta,
        ScrollWheelEvent, TestAppContext, point, px, size,
    };

    use crate::{
        appearance::Appearance,
        music::library::{
            Entry, EntryAction, EntryId, EntryKey, LibraryGroup, LibrarySort, LikeChange, Scope,
            source_entries,
        },
        music::likes::Subject,
        playlist::{PlaylistKey, PlaylistTrack},
        providers::{
            Home, HomeItem, Profile, ProviderId,
            collections::{Collection, SavedItem},
        },
        state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
        storage::{AccountSummary, LocalPlaylistSummary, Snapshot},
        ui::{
            OpenSpaceSwitcher,
            likes::Gesture,
            music::collections::{CollectionUpdate, Source},
            music::detail::hero_motion::cover_span,
            playlist::popup::MenuKind,
            workspace::{
                LibraryLocation, LibraryScroll, PageState, Route, SpaceKey, SpaceView,
                SpaceViewTicket,
            },
        },
    };

    use super::*;

    fn library_paging_scroll() -> ScrollWheelEvent {
        ScrollWheelEvent {
            position: point(px(450.), px(400.)),
            delta: ScrollDelta::Pixels(point(px(0.), -px(18_000.))),
            ..Default::default()
        }
    }

    fn isolate_album_test(name: &str) -> bool {
        use std::{
            fs,
            process::Command,
            thread,
            time::{Duration, Instant},
        };

        const CHILD: &str = "MEDIADEKA_TEST_ISOLATED_ALBUM";
        if std::env::var(CHILD).ok().as_deref() == Some(name) {
            return false;
        }
        let profile = tempfile::tempdir().unwrap();
        let stdout = profile.path().join("stdout.txt");
        let stderr = profile.path().join("stderr.txt");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture"])
            .env(CHILD, name)
            .env("MEDIADEKA_PROFILE_DIR", profile.path().join("profile"))
            .stdout(fs::File::create(&stdout).unwrap())
            .stderr(fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                child.wait().unwrap();
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        let output = fs::read_to_string(stdout).unwrap_or_default();
        assert!(
            status.is_some_and(|status| status.success()) && output.contains("1 passed; 0 failed"),
            "isolated album test failed or timed out: {}{}",
            output,
            fs::read_to_string(stderr).unwrap_or_default()
        );
        true
    }

    #[test]
    fn playlist_back_restores_offset_when_source_arrives_before_layout() {
        check_playlist_restore(true, false);
    }

    #[test]
    fn playlist_back_restores_offset_when_source_arrives_after_layout() {
        check_playlist_restore(false, false);
    }

    #[test]
    fn playlist_back_preserves_user_scroll_during_provisional_layout() {
        check_playlist_restore(true, true);
    }

    fn show_guest_workspace(view: &mut MainView, cx: &mut Context<MainView>) {
        show_workspace_with_accounts(view, Vec::new(), cx);
    }

    fn show_workspace_with_accounts(
        view: &mut MainView,
        accounts: Vec<AccountSummary>,
        cx: &mut Context<MainView>,
    ) {
        let request = view.state.begin(Intent::Startup);
        view.state.finish(
            &request,
            Screen::Home(HomeView {
                session: ActiveSession::Guest,
                content: HomeContent::Fresh(Snapshot::received(Home {
                    title: String::new(),
                    items: Vec::new(),
                    sections: Vec::new(),
                })),
                accounts,
                switch_issue: None,
            }),
        );
        cx.notify();
    }

    #[test]
    fn clicking_a_playlist_pin_keeps_the_collection_open() {
        if isolate_album_test(
            "ui::music::collections::views::tests::clicking_a_playlist_pin_keeps_the_collection_open",
        ) {
            return;
        }
        let store = Store::open_default().unwrap();
        let title = "Playlist pin fixture";
        let id = store.create_local_playlist(title, &[]).unwrap();
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, window, cx| {
                show_guest_workspace(view, cx);
                view.show_music_page(crate::ui::workspace::Page::Playlists, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &cx);
        let pin_bounds = visual.debug_bounds("collection-card-pin-0").unwrap();
        visual.simulate_click(pin_bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, _| {
                assert!(view.workspace.routes.current() == &Route::Library(LibraryTab::Playlists));
                let target = crate::ui::workspace::Target::local(id, title.to_owned());
                let pin = crate::ui::workspace::pins::pin_of_target(&target);
                assert!(view.is_pinned(&pin.id));
            })
            .unwrap();
    }

    fn check_playlist_restore(source_first: bool, scroll_first: bool) {
        let provider = ProviderId::Spotify;
        let playlists = (1..=80)
            .map(|index| HomeItem {
                id: format!("spotify:playlist:Playlist{index:014}"),
                title: format!("{index:02} Spotify playlist"),
                subtitle: String::new(),
                artwork: None,
                url: None,
            })
            .collect();
        let entries: Arc<[Entry]> =
            source_entries(provider, "fixture", Collection::Playlists(playlists)).into();
        let anchor = entries[26].key.clone();
        let offset = ListOffset {
            item_ix: 33,
            offset_in_item: px(7.),
        };
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                let routes = &mut view.workspace.routes;
                routes.push(Route::Library(LibraryTab::Playlists));
                routes.remember(PageState::Library(LibraryLocation {
                    scroll: LibraryScroll {
                        offset,
                        row: Some(anchor.clone()),
                    },
                    ..LibraryLocation::default()
                }));
                routes.push(Route::Home);
                routes.step(false);
                view.playlist.local = vec![LocalPlaylistSummary {
                    id: 1,
                    name: "00 Local playlist".into(),
                    track_count: 0,
                    added: None,
                    has_files: false,
                }];
                view.restore_library(LibraryTab::Playlists, cx);
                let library = &mut view.music.collections;
                library.publish_test_library_snapshot(true);
                assert_eq!(library.row_len(), 1);
                let waiting = library.scroll();
                assert_eq!(waiting.row, Some(anchor.clone()));
                assert_eq!(waiting.offset.item_ix, offset.item_ix);
                assert_eq!(waiting.offset.offset_in_item, offset.offset_in_item);
                if source_first {
                    library.sources.insert(
                        provider,
                        Source {
                            entries: entries.clone(),
                        },
                    );
                    library.publish_test_library_snapshot(true);
                }
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        if scroll_first {
            raw.update(&mut cx, |_, window, cx| {
                window.dispatch_event(
                    ScrollWheelEvent {
                        position: point(px(450.), px(400.)),
                        delta: ScrollDelta::Pixels(point(px(0.), -px(680.))),
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();
        }
        let expected = window
            .update(&mut cx, |view, _, _| {
                assert!(!view.shows_library_rows());
                let current = view.music.collections.scroll();
                let expected = if scroll_first {
                    let row = current.row.unwrap();
                    assert_ne!(row, anchor);
                    row
                } else {
                    assert_eq!(current.row, Some(anchor.clone()));
                    assert_eq!(current.offset.offset_in_item, px(7.));
                    anchor
                };
                view.music.collection_views.playlists = Some(CollectionDisplay {
                    view: CollectionView::List,
                    ..CollectionDisplay::default()
                });
                view.music.collection_views.loading[slot_index(CollectionKind::Playlists)] = false;
                expected
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                assert!(view.shows_library_rows());
                let library = &mut view.music.collections;
                if !source_first {
                    let waiting = library.scroll();
                    assert_eq!(waiting.row, Some(expected.clone()));
                    assert_eq!(waiting.offset.offset_in_item, px(7.));
                    library.sources.insert(provider, Source { entries });
                    library.publish_test_library_snapshot(true);
                }
                library.finish_position();
                view.music.request.take();
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let restored = view.music.collections.scroll();
                assert_eq!(restored.row, Some(expected));
                assert_eq!(
                    restored.offset.offset_in_item,
                    if scroll_first { px(0.) } else { px(7.) }
                );
                if !scroll_first {
                    assert_eq!(restored.offset.item_ix, 28);
                }
            })
            .unwrap();
    }

    #[test]
    fn playlist_route_fetches_a_new_sql_window_and_restores_the_rank() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.music.collection_views.playlists = Some(CollectionDisplay {
                    view: CollectionView::List,
                    ..CollectionDisplay::default()
                });
                view.playlist.local = (0..1_000)
                    .map(|id| LocalPlaylistSummary {
                        id,
                        name: format!("Playlist {id:04}"),
                        track_count: 0,
                        added: None,
                        has_files: false,
                    })
                    .collect();
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Playlists));
                view.open_music_route(cx);
                view.music.request.take();
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 1_000);
                assert!(library.results.visible.is_empty());
                assert!(library.row_at(0).is_some());
                assert!(library.row_at(300).is_none());
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| {
            window.dispatch_event(library_paging_scroll().to_platform_input(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saved = window
            .update(&mut cx, |view, _, cx| {
                let library = &view.music.collections;
                let saved = library.scroll();
                assert!(saved.offset.item_ix > 128);
                assert!(saved.row.is_some());
                assert!(library.row_at(0).is_none());
                view.remember_page_state(cx);
                view.workspace.routes.push(Route::Home);
                view.open_music_route(cx);
                view.workspace.routes.step(false);
                view.open_music_route(cx);
                view.music.request.take();
                saved
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                let restored = library.scroll();
                assert_eq!(restored.row, saved.row, "restored offset {:?}, saved offset {:?}, rows {}, ready {}, loading {}, row at saved rank {}", restored.offset, saved.offset, library.row_len(), library.layout_ready(), library.projection_loading(), library.row_at(saved.offset.item_ix.saturating_sub(1)).is_some());
                assert_eq!(restored.offset.item_ix, saved.offset.item_ix);
                assert_eq!(restored.offset.offset_in_item, saved.offset.offset_in_item);
            })
            .unwrap();
        window
            .update(&mut cx, |view, _, cx| {
                view.filter_library("missing".into(), cx);
                view.filter_library("Playlist 0999".into(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 1);
                assert_eq!(
                    library
                        .row_at(0)
                        .unwrap()
                        .entry(library.row_sources())
                        .title,
                    "Playlist 0999"
                );
                assert!(library.results.visible.is_empty());
            })
            .unwrap();
    }

    fn local_group_entries(tab: LibraryTab, insert_first: bool) -> Vec<Entry> {
        let albums = tab == LibraryTab::Albums;
        let items = (0..1_000 + usize::from(insert_first))
            .map(|id| SavedItem {
                item: HomeItem {
                    id: if albums {
                        format!("spotify:album:Album{id:017}")
                    } else {
                        format!("spotify:artist:Artist{id:016}")
                    },
                    title: if id == 1_000 {
                        "00 New group".into()
                    } else {
                        let label = if albums { "Album" } else { "Artist" };
                        format!("{label} {id:04}")
                    },
                    subtitle: String::new(),
                    artwork: None,
                    url: None,
                },
                added: None,
                year: None,
            })
            .collect();
        let collection = if albums {
            Collection::Albums(items)
        } else {
            Collection::Artists(items)
        };
        let mut entries = source_entries(ProviderId::Spotify, "fixture", collection);
        for (index, entry) in entries.iter_mut().enumerate() {
            let group = if albums {
                LibraryGroup::Album {
                    title: entry.title.clone(),
                    artist: "Fixture Artist".into(),
                }
            } else {
                LibraryGroup::Artist(entry.title.clone())
            };
            entry.key = EntryKey(Scope::Local, EntryId::LocalGroup(group.clone()));
            entry.action = EntryAction::LocalGroup(group);
            entry.downloaded = index % 2 == 0;
        }
        entries
    }

    #[test]
    fn artists_route_pages_group_actions_and_restores_rank_after_refresh() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.music.collection_views.artists = Some(crate::storage::CollectionDisplay {
                    view: CollectionView::List,
                    ..Default::default()
                });
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Artists));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Artists,
                    CollectionUpdate::Local(local_group_entries(LibraryTab::Artists, false)),
                    cx,
                ));
                view.rebuild_active_library(cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 1_000);
                assert!(library.results.visible.is_empty());
                assert!(library.row_at(0).is_some());
                assert!(library.row_at(300).is_none());
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| {
            window.dispatch_event(library_paging_scroll().to_platform_input(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saved = window
            .update(&mut cx, |view, window, cx| {
                let library = &view.music.collections;
                let saved = library.scroll();
                assert!(saved.offset.item_ix > 128);
                let key = saved.row.as_ref().unwrap();
                let rank = library.row_rank(key).unwrap();
                let entry = library.row_at(rank).unwrap().entry(library.row_sources());
                let action = entry.action.clone();
                let title = entry.title.clone();
                view.activate_library_entry(&action, &title, None, window, cx);
                assert!(view.music_page().library_tab() == Some(LibraryTab::Tracks));
                assert_eq!(
                    view.music.collections.location.group,
                    Some(LibraryGroup::Artist(title))
                );
                view.music.request.take();
                view.workspace.routes.step(false);
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Artists,
                    CollectionUpdate::Local(local_group_entries(LibraryTab::Artists, true)),
                    cx,
                ));
                view.rebuild_active_library(cx);
                saved
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, cx| {
                let library = &view.music.collections;
                let restored = library.scroll();
                assert_eq!(restored.row, saved.row);
                assert_eq!(restored.offset.item_ix, saved.offset.item_ix + 1);
                assert_eq!(restored.offset.offset_in_item, saved.offset.offset_in_item);
                view.change_library_filters(|location| location.downloaded = true, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 501);
                assert!(library.row_at(0).unwrap().downloaded);
                assert!(library.results.visible.is_empty());
            })
            .unwrap();
    }

    #[test]
    fn albums_route_keeps_the_rank_across_grid_list_and_compact() {
        if isolate_album_test(
            "ui::music::collections::views::tests::albums_route_keeps_the_rank_across_grid_list_and_compact",
        ) {
            return;
        }
        let rank = 307;
        let key = EntryKey(
            Scope::Local,
            EntryId::LocalGroup(LibraryGroup::Album {
                title: format!("Album {rank:04}"),
                artist: "Fixture Artist".into(),
            }),
        );
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.music.collection_views.albums = Some(CollectionDisplay {
                    view: CollectionView::List,
                    card_edge: 112,
                });
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Albums));
                view.workspace
                    .routes
                    .remember(PageState::Library(LibraryLocation {
                        scroll: LibraryScroll {
                            row: Some(key.clone()),
                            offset: ListOffset {
                                item_ix: rank + 1,
                                offset_in_item: px(7.),
                            },
                        },
                        ..LibraryLocation::default()
                    }));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Albums,
                    CollectionUpdate::Local(local_group_entries(LibraryTab::Albums, false)),
                    cx,
                ));
                view.rebuild_active_library(cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 1_000);
                assert!(library.results.visible.is_empty());
                assert!(library.row_at(0).is_none());
                assert_eq!(library.scroll().row.as_ref(), Some(&key));
                assert_eq!(library.scroll().offset.item_ix, rank + 1);
                assert!(view.shows_library_rows());
            })
            .unwrap();
        for mode in [
            CollectionView::Grid,
            CollectionView::Compact,
            CollectionView::Grid,
        ] {
            window
                .update(&mut cx, |view, _, cx| {
                    view.update_collection_display(
                        CollectionKind::Albums,
                        CollectionDisplayChange::View(mode),
                        cx,
                    )
                })
                .unwrap();
            cx.run_until_parked();
            raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            cx.run_until_parked();
            window
                .update(&mut cx, |view, _, _| {
                    let library = &view.music.collections;
                    let entry = library.row_at(rank).unwrap().entry(library.row_sources());
                    let position = library.scroll();
                    let leading = library.absolute_index(position.offset);
                    if mode == CollectionView::Grid {
                        assert!(leading < rank);
                    } else {
                        assert_eq!(leading, rank);
                    }
                    assert_eq!(position.row.as_ref(), Some(&key));
                    assert_eq!(library.row_rank(&key), Some(rank));
                    assert!(matches!(
                        &entry.action,
                        EntryAction::LocalGroup(LibraryGroup::Album { .. })
                    ));
                    assert_eq!(view.shows_library_rows(), mode != CollectionView::Grid);
                    assert!(library.results.visible.is_empty());
                })
                .unwrap();
        }
        raw.update(&mut cx, |_, window, cx| {
            window.dispatch_event(
                ScrollWheelEvent {
                    position: point(px(450.), px(400.)),
                    delta: ScrollDelta::Pixels(point(px(0.), -px(725.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        let (scrolled, leading) = window
            .update(&mut cx, |view, _, cx| {
                let library = &view.music.collections;
                let position = library.scroll();
                let scrolled = position.row.unwrap();
                let leading = library.absolute_index(position.offset);
                assert_ne!(scrolled, key);
                assert_eq!(library.row_rank(&scrolled), Some(leading));
                view.update_collection_display(
                    CollectionKind::Albums,
                    CollectionDisplayChange::View(CollectionView::List),
                    cx,
                );
                (scrolled, leading)
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.scroll().row, Some(scrolled));
                assert_eq!(library.scroll().offset.item_ix, leading + 1);
            })
            .unwrap();
    }

    #[test]
    fn albums_grid_uses_the_new_leading_row_after_height_clamps_scroll() {
        if isolate_album_test(
            "ui::music::collections::views::tests::albums_grid_uses_the_new_leading_row_after_height_clamps_scroll",
        ) {
            return;
        }
        let rank = 998;
        let previous = EntryKey(
            Scope::Local,
            EntryId::LocalGroup(LibraryGroup::Album {
                title: format!("Album {rank:04}"),
                artist: "Fixture Artist".into(),
            }),
        );
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(1920.), px(320.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.music.collection_views.albums = Some(CollectionDisplay {
                    view: CollectionView::Grid,
                    card_edge: 112,
                });
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Albums));
                view.workspace
                    .routes
                    .remember(PageState::Library(LibraryLocation {
                        scroll: LibraryScroll {
                            row: Some(previous.clone()),
                            offset: ListOffset {
                                item_ix: rank + 1,
                                offset_in_item: px(0.),
                            },
                        },
                        ..LibraryLocation::default()
                    }));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Albums,
                    CollectionUpdate::Local(local_group_entries(LibraryTab::Albums, false)),
                    cx,
                ));
                view.rebuild_active_library(cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
        let before = window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                let saved = library.scroll();
                assert_eq!(saved.row.as_ref(), Some(&previous));
                let leading = library.absolute_index(saved.offset);
                assert!(leading < rank);
                leading
            })
            .unwrap();

        cx.simulate_window_resize(raw, size(px(1920.), px(1_250.)));
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
        let (leading, key) = window
            .update(&mut cx, |view, _, cx| {
                let library = &view.music.collections;
                let now = library.scroll();
                let leading = library.absolute_index(now.offset);
                assert!(leading < before, "leading rank {before} became {leading}");
                let key = library
                    .row_at(leading)
                    .unwrap()
                    .entry(library.row_sources())
                    .key
                    .clone();
                assert_ne!(key, previous);
                assert_eq!(now.row.as_ref(), Some(&key));
                view.update_collection_display(
                    CollectionKind::Albums,
                    CollectionDisplayChange::View(CollectionView::Compact),
                    cx,
                );
                (leading, key)
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let position = view.music.collections.scroll();
                assert_eq!(position.row, Some(key));
                assert_eq!(position.offset.item_ix, leading + 1);
            })
            .unwrap();
    }

    #[test]
    fn an_unsettled_space_view_is_not_captured() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();

                view.music.collections.space_ready = false;
                view.capture_space_view(cx);
                assert_eq!(view.pending_space_view_count(), 0);

                view.music.collections.space_ready = true;
                view.capture_space_view(cx);
                assert_eq!(view.pending_space_view_count(), 1);
            })
            .unwrap();
    }

    #[test]
    fn switching_to_a_fresh_profile_uses_defaults_and_returning_restores_the_queued_view() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                let provider = ProviderId::Jellyfin;
                let accounts = ["first", "second"]
                    .map(|id| AccountSummary {
                        provider,
                        profile: Profile {
                            id: id.into(),
                            name: id.into(),
                        },
                    })
                    .into();
                show_workspace_with_accounts(view, accounts, cx);
                let first = Scope::Provider {
                    provider,
                    profile: "first".into(),
                };
                let second = Scope::Provider {
                    provider,
                    profile: "second".into(),
                };
                let tab = LibraryTab::Tracks;
                let first_view = SpaceView {
                    query: "first-only".into(),
                    sort: LibrarySort::Title,
                    downloaded: true,
                    group: None,
                };
                let mut location = LibraryLocation {
                    sources: vec![first.clone()],
                    ready: true,
                    ..Default::default()
                };
                first_view.clone().apply(&mut location);
                view.workspace.routes.push(Route::Library(tab));
                view.workspace.routes.remember(PageState::Library(location));
                view.open_music_route(cx);
                view.music.request.take();

                let second_key = SpaceKey::from_sources(std::slice::from_ref(&second));
                view.change_library_filters(|location| location.sources = vec![second], cx);
                assert!(!view.space_view_ready());
                assert_eq!(
                    SpaceView::from_location(&view.library_location(cx)),
                    SpaceView::default()
                );
                let ticket = SpaceViewTicket {
                    generation: view.music.collections.space_generation,
                    tab,
                    key: second_key,
                };
                view.finish_space_view_restore(ticket.clone(), None, cx);
                assert!(view.space_view_ready());
                assert_eq!(
                    SpaceView::from_location(&view.library_location(cx)),
                    SpaceView::default()
                );

                view.change_library_filters(|location| location.sources = vec![first], cx);
                assert!(view.space_view_ready());
                view.finish_space_view_restore(ticket, Some("{}".into()), cx);
                assert_eq!(
                    SpaceView::from_location(&view.library_location(cx)),
                    first_view
                );
            })
            .unwrap();
    }

    #[test]
    fn opening_a_local_group_ignores_queued_library_filters() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, window, cx| {
                show_guest_workspace(view, cx);
                let tab = LibraryTab::Tracks;
                view.workspace.routes.push(Route::Library(tab));
                view.open_music_route(cx);
                view.music.request.take();
                view.persist_space_view(
                    SpaceKey::from_sources(&[Scope::Local]),
                    tab,
                    SpaceView {
                        query: "unrelated".into(),
                        sort: LibrarySort::Title,
                        downloaded: true,
                        group: None,
                    },
                );

                let group = LibraryGroup::Artist("selected".into());
                view.open_library_group(group.clone(), window, cx);
                let location = view.library_location(cx);
                assert_eq!(location.sources, vec![Scope::Local]);
                assert_eq!(
                    SpaceView::from_location(&location),
                    SpaceView {
                        group: Some(group),
                        ..SpaceView::default()
                    }
                );
                assert!(view.space_view_ready());
                assert!(view.music.collections.space_restore.is_none());
            })
            .unwrap();
    }

    #[test]
    fn back_after_reconnecting_does_not_restore_the_disconnected_profile_view() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, window, cx| {
                let provider = ProviderId::Jellyfin;
                let accounts = ["first", "second"].map(|id| AccountSummary {
                    provider,
                    profile: Profile {
                        id: id.into(),
                        name: id.into(),
                    },
                });
                show_workspace_with_accounts(view, accounts.to_vec(), cx);
                for (tab, account) in [LibraryTab::Albums, LibraryTab::Tracks]
                    .into_iter()
                    .zip(accounts.iter().rev())
                {
                    let scope = Scope::Provider {
                        provider,
                        profile: account.profile.id.clone(),
                    };
                    let key = SpaceKey::from_sources(std::slice::from_ref(&scope));
                    let scroll = LibraryScroll {
                        offset: ListOffset {
                            item_ix: 7,
                            offset_in_item: px(2.),
                        },
                        row: None,
                    };
                    view.remember_space_scroll(key, scroll.clone());
                    view.workspace.routes.push(Route::Library(tab));
                    view.workspace
                        .routes
                        .remember(PageState::Library(LibraryLocation {
                            sources: vec![scope],
                            query: account.profile.id.clone(),
                            scroll,
                            sort: LibrarySort::Title,
                            downloaded: true,
                            ready: true,
                            ..Default::default()
                        }));
                }
                view.workspace.routes.push(Route::Settings);

                show_workspace_with_accounts(view, vec![accounts[1].clone()], cx);
                view.discard_disconnected_space(provider, "first", cx);
                let first = SpaceKey::from_sources(&[Scope::Provider {
                    provider,
                    profile: "first".into(),
                }]);
                let second = SpaceKey::from_sources(&[Scope::Provider {
                    provider,
                    profile: "second".into(),
                }]);
                assert!(!view.music.collections.space_scroll.contains_key(&first));
                assert_eq!(
                    view.music.collections.space_scroll[&second].offset.item_ix,
                    7
                );

                show_workspace_with_accounts(view, accounts.into(), cx);
                view.step_workspace_route(false, window, cx);
                assert!(matches!(
                    view.workspace.routes.current(),
                    Route::Library(LibraryTab::Tracks)
                ));
                assert!(!view.space_view_ready());
                let location = view.library_location(cx);
                assert!(location.sources.is_empty());
                assert_eq!(location.scroll.offset.item_ix, 0);
                assert_eq!(SpaceView::from_location(&location), SpaceView::default());
                view.capture_space_view(cx);
                assert!(
                    view.pending_space_view(&first, LibraryTab::Tracks)
                        .is_none()
                );

                view.step_workspace_route(false, window, cx);
                assert!(matches!(
                    view.workspace.routes.current(),
                    Route::Library(LibraryTab::Albums)
                ));
                let location = view.library_location(cx);
                assert!(location.ready);
                assert_eq!(location.sources, second.to_sources());
                assert_eq!(location.query, "second");
                assert_eq!(location.scroll.offset.item_ix, 7);
            })
            .unwrap();
    }

    #[test]
    fn a_restored_space_selection_opens_the_last_library_source_once() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.restore_space_selection(Some((
                    crate::storage::SpaceKind::Local,
                    String::new(),
                    String::new(),
                )));
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                assert_eq!(view.music.collections.location.sources, vec![Scope::Local]);
                assert!(!view.music.collections.space_ready);

                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.music.collections.location.sources.is_empty());
            })
            .unwrap();
    }

    #[test]
    fn library_updates_from_an_unknown_profile_are_ignored() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                let changed = view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Data {
                        provider: ProviderId::Spotify,
                        profile: "revoked".into(),
                        entries: fixture_tracks().into(),
                    },
                    cx,
                );
                assert!(!changed);
                assert!(view.music.collections.sources.is_empty());
            })
            .unwrap();
    }

    #[test]
    fn switching_library_space_keeps_current_track_and_queue() {
        use crate::{
            playback::{CollectionKey, CollectionPlan, QueueEntry},
            playlist::Media,
        };

        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                let mut entries = fixture_tracks();
                let queued: Vec<QueueEntry> = entries
                    .iter_mut()
                    .filter_map(|entry| {
                        let EntryAction::Track(key, track) = &mut entry.action else {
                            return None;
                        };
                        track.media = Some(Media::File(track.id.clone().into()));
                        Some(QueueEntry {
                            playlist: key.clone(),
                            playlist_revision: None,
                            recommendations: Vec::new(),
                            index: 0,
                            track: track.clone(),
                        })
                    })
                    .take(3)
                    .collect();
                assert!(view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Local(entries),
                    cx,
                ));
                let plan = CollectionPlan::from_entries(
                    CollectionKey::Playlist(queued[0].playlist.clone()),
                    "fixture".into(),
                    None,
                    queued.clone(),
                );
                view.player.update(cx, |bar, cx| {
                    bar.command(cx, |playback| {
                        playback.play_collection(queued.clone(), 0, Arc::new(plan))
                    });
                });
                let before = view.player.read(cx);
                let revision = before.queue_revision();
                let track = before.current_entry().map(|entry| entry.track.id.clone());
                assert!(track.is_some());
                view.change_library_filters(|location| location.sources = vec![Scope::Local], cx);
                let after = view.player.read(cx);
                assert_eq!(after.queue_revision(), revision);
                assert_eq!(
                    after.current_entry().map(|entry| entry.track.id.clone()),
                    track
                );
                assert_eq!(after.queue_len(), 3);
            })
            .unwrap();
    }

    #[test]
    fn switching_space_restores_the_previous_scroll_position() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Local(fixture_tracks()),
                    cx,
                ));
                view.rebuild_active_library(cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        raw.update(&mut cx, |_, window, cx| {
            window.dispatch_event(library_paging_scroll().to_platform_input(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saved = window
            .update(&mut cx, |view, _, _| view.music.collections.scroll())
            .unwrap();
        assert!(saved.offset.item_ix > 1, "{saved:?}");
        assert!(saved.row.is_some());
        window
            .update(&mut cx, |view, _, cx| {
                view.change_library_filters(|location| location.sources = vec![Scope::Local], cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                assert_eq!(view.music.collections.location.sources, vec![Scope::Local]);
                assert_eq!(view.music.collections.scroll().offset.item_ix, 0);
            })
            .unwrap();
        window
            .update(&mut cx, |view, _, cx| {
                view.change_library_filters(|location| location.sources.clear(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let restored = view.music.collections.scroll();
                assert_eq!(restored.row, saved.row);
                assert_eq!(restored.offset.item_ix, saved.offset.item_ix);
                assert_eq!(restored.offset.offset_in_item, saved.offset.offset_in_item);
            })
            .unwrap();
    }

    #[test]
    fn the_global_space_action_opens_the_library_switcher() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, window, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(!view.music.library_source_select.is_open());
                window.focus(&view.focus, cx);
            })
            .unwrap();
        cx.dispatch_action(raw, OpenSpaceSwitcher);
        window
            .update(&mut cx, |view, _, _| {
                assert!(view.music.library_source_select.is_open());
            })
            .unwrap();
    }

    #[test]
    fn the_space_action_does_not_navigate_while_disconnecting() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, window, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                let before = view.workspace.routes.current().clone();
                view.state.begin(Intent::Disconnect(ProviderId::Spotify));
                view.open_space_switcher(window, cx);
                assert!(view.workspace.routes.current() == &before);
                assert!(!view.music.library_source_select.is_open());
            })
            .unwrap();
    }

    #[test]
    fn the_sidebar_space_switcher_opens_on_history_without_leaving_it() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace.routes.push(Route::History);
                view.open_music_route(cx);
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(raw, &cx);
        let bounds = visual.debug_bounds("library-source-select").unwrap();
        visual.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        window
            .update(&mut cx, |view, window, cx| {
                assert!(matches!(view.workspace.routes.current(), Route::History));
                assert!(view.music.library_source_select.is_open());
                assert_eq!(
                    window.focused(cx).as_ref(),
                    Some(view.music.library_source_select.menu_focus_for_test())
                );
            })
            .unwrap();
    }

    #[test]
    fn a_space_alone_does_not_turn_an_empty_library_into_search_results() {
        let mut library = super::super::Library::default();
        library.location.sources = vec![Scope::Local];
        assert!(!library.narrows_results());
        library.location.query = "unmatched".into();
        assert!(library.narrows_results());
        library.location.query.clear();
        library.location.downloaded = true;
        assert!(library.narrows_results());
    }

    #[test]
    fn selecting_local_space_replaces_the_entire_combined_selection() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                view.music.collections.location.sources = vec![
                    Scope::Local,
                    Scope::Provider {
                        provider: ProviderId::Spotify,
                        profile: "fixture".into(),
                    },
                ];
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, window, cx| {
                view.open_space_switcher(window, cx);
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.simulate_keystrokes(raw, "home down enter");
        window
            .update(&mut cx, |view, _, _| {
                assert_eq!(view.music.collections.location.sources, [Scope::Local]);
            })
            .unwrap();
    }

    #[test]
    fn the_space_menu_handles_home_end_and_down_keys() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            cx.bind_keys([gpui::KeyBinding::new("escape", crate::ui::Escape, None)]);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let trigger = window
            .update(&mut cx, |view, window, cx| {
                view.music.library_source_select.focus_trigger(window, cx);
                let trigger = window.focused(cx).unwrap();
                view.open_space_switcher(window, cx);
                trigger
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, window, cx| {
                assert!(view.music.library_source_select.is_open());
                assert_eq!(
                    window.focused(cx).as_ref(),
                    Some(view.music.library_source_select.menu_focus_for_test())
                );
            })
            .unwrap();
        let press = |cx: &mut TestAppContext, stroke: &str| {
            cx.simulate_keystrokes(raw, stroke);
        };
        press(&mut cx, "end");
        window
            .update(&mut cx, |view, _, _| {
                assert_eq!(view.music.library_source_select.cursor_for_test(), Some(2));
            })
            .unwrap();
        press(&mut cx, "home");
        window
            .update(&mut cx, |view, _, _| {
                assert_eq!(view.music.library_source_select.cursor_for_test(), Some(0));
            })
            .unwrap();
        press(&mut cx, "down");
        window
            .update(&mut cx, |view, _, _| {
                assert_eq!(view.music.library_source_select.cursor_for_test(), Some(1));
            })
            .unwrap();
        press(&mut cx, "escape");
        window
            .update(&mut cx, |view, window, cx| {
                assert!(!view.music.library_source_select.is_open());
                assert_eq!(window.focused(cx).as_ref(), Some(&trigger));
            })
            .unwrap();
        press(&mut cx, "down");
        window
            .update(&mut cx, |view, _, _| {
                assert!(view.music.library_source_select.is_open());
            })
            .unwrap();
        press(&mut cx, "escape");
        press(&mut cx, "alt-down");
        window
            .update(&mut cx, |view, _, _| {
                assert!(view.music.library_source_select.is_open());
            })
            .unwrap();
        press(&mut cx, "home");
        press(&mut cx, "down");
        press(&mut cx, "space");
        window
            .update(&mut cx, |view, _, _| {
                assert!(!view.music.library_source_select.is_open());
                assert_eq!(view.music.collections.location.sources, [Scope::Local]);
            })
            .unwrap();
    }

    fn fixture_tracks() -> Vec<Entry> {
        let tracks = (0..800)
            .map(|id| PlaylistTrack {
                id: format!("track-{id:04}"),
                title: format!("Track {id:04}"),
                artist: "Artist".into(),
                artists: Vec::new(),
                artist_credits: Vec::new(),
                album_ref: None,
                album: Some("Album".into()),
                artwork: None,
                added: None,
                duration: None,
                media: None,
            })
            .collect();
        let mut entries = source_entries(ProviderId::Spotify, "fixture", Collection::Liked(tracks));
        for (index, entry) in entries.iter_mut().enumerate() {
            entry.key.0 = Scope::Local;
            let EntryAction::Track(key, _) = &mut entry.action else {
                panic!("expected track entry");
            };
            *key = PlaylistKey::Local(index as i64);
            entry.liked = false;
            entry.downloaded = index % 2 == 0;
        }
        entries
    }

    #[cfg(feature = "capture")]
    #[test]
    fn clicking_a_library_track_queues_the_filtered_list_beyond_the_viewport() {
        use crate::{music::library::LibrarySort, playback::Playback, playlist::Media};

        let files = tempfile::tempdir().unwrap();
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                view.player.update(cx, |bar, cx| {
                    bar.set_silent_capture(false, cx);
                    bar.command(cx, Playback::toggle_shuffle);
                });
                let mut entries = fixture_tracks();
                for (index, entry) in entries.iter_mut().enumerate() {
                    let EntryAction::Track(_, track) = &mut entry.action else {
                        panic!("expected track entry");
                    };
                    if index % 2 == 0 && index != 2 {
                        let file = files.path().join(format!("{}.flac", track.id));
                        std::fs::write(
                            &file,
                            include_bytes!("../../../../tests/torrent_acquisition_chain/one.flac"),
                        )
                        .unwrap();
                        track.media = Some(Media::File(file));
                    }
                }
                entries.reverse();
                assert!(view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Local(entries),
                    cx,
                ));
                view.change_library_filters(
                    |location| {
                        location.query = "Track 0".into();
                        location.sort = LibrarySort::Title;
                        location.downloaded = true;
                    },
                    cx,
                );
                view.music.collections.folder_refresh.take();
            })
            .unwrap();
        cx.run_until_parked();
        let cover = window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 400);
                assert!(library.row_at(399).is_none());
                let entry = library.row_at(2).unwrap().entry(&[]);
                assert_eq!(entry.title, "Track 0004");
                cover_span(("library", &entry.key))
            })
            .unwrap();
        let position = raw
            .update(&mut cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.rendered_span(cover).unwrap().center()
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(raw, &cx);
        visual.simulate_click(position, gpui::Modifiers::default());
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, cx| {
                assert!(view.music_page().library_tab() == Some(LibraryTab::Tracks));
                let player = view.player.read(cx);
                assert_eq!(player.current_entry().unwrap().track.id, "track-0004");
                assert_eq!(player.current_index(), Some(1));
                assert_eq!(player.queue_len(), 399);
                assert_eq!(player.queued(0).unwrap().1.track.id, "track-0000");
                assert_eq!(player.queued(2).unwrap().1.track.id, "track-0006");
                assert_eq!(player.queued(398).unwrap().1.track.id, "track-0798");
                view.player
                    .update(cx, |bar, cx| bar.command(cx, Playback::next));
                let player = view.player.read(cx);
                assert_eq!(player.current_entry().unwrap().track.id, "track-0006");
            })
            .unwrap();
    }

    #[test]
    fn tracks_route_pages_queue_identity_and_preserves_a_like_update() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Local(fixture_tracks()),
                    cx,
                ));
                view.rebuild_active_library(cx);
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut cx, |view, _, _| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 800);
                assert!(library.results.visible.is_empty());
                assert!(view.library_recording(300).is_none());
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| {
            window.dispatch_event(library_paging_scroll().to_platform_input(), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let (saved, rank) = window
            .update(&mut cx, |view, window, cx| {
                let library = &view.music.collections;
                let saved = library.scroll();
                let key = saved.row.as_ref().unwrap();
                let rank = library.row_rank(key).unwrap();
                assert!(rank > 128);
                let queue = view.library_recording(rank).unwrap();
                assert_eq!(queue.playlist, PlaylistKey::Local(rank as i64));
                assert_eq!(queue.track.id, format!("track-{rank:04}"));
                let mut entry = fixture_tracks().into_iter().nth(rank).unwrap();
                assert_eq!(&entry.key, key);
                entry.liked = true;
                let return_focus = view.library_tab_focus(LibraryTab::Tracks).clone();
                window.focus(&return_focus, cx);
                view.show_playlist_menu(
                    MenuKind::LibraryTrack(rank),
                    Default::default(),
                    window,
                    cx,
                );
                assert!(view.playlist_menu_open());
                assert_ne!(window.focused(cx).as_ref(), Some(&return_focus));
                view.apply_library_like(
                    LikeChange {
                        key: key.clone(),
                        entry: Some(entry),
                        link: None,
                    },
                    cx,
                );
                (saved, rank)
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, cx| {
                let library = &view.music.collections;
                let restored = library.scroll();
                assert_eq!(restored.row, saved.row);
                assert_eq!(restored.offset.item_ix, saved.offset.item_ix);
                assert_eq!(restored.offset.offset_in_item, saved.offset.offset_in_item);
                assert!(
                    library
                        .row_at(rank)
                        .unwrap()
                        .entry(library.row_sources())
                        .liked
                );
                assert!(view.playlist_menu_open());
                view.change_library_filters(|location| location.downloaded = true, cx);
                view.music.collections.folder_refresh.take();
                assert!(!view.music.collections.row_downloaded_filter());
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, window, cx| {
                let library = &view.music.collections;
                assert_eq!(library.row_len(), 400);
                assert!(library.row_downloaded_filter());
                assert!(!view.playlist_menu_open());
                assert_eq!(
                    window.focused(cx).as_ref(),
                    Some(view.library_tab_focus(LibraryTab::Tracks))
                );
                assert_eq!(view.library_recording(0).unwrap().track.id, "track-0000");
                assert_eq!(view.library_recording(1).unwrap().track.id, "track-0002");
                view.show_playlist_menu(MenuKind::LibraryTrack(0), Default::default(), window, cx);
                assert!(view.playlist_menu_open());
                let newer_focus = view.library_tab_focus(LibraryTab::Albums).clone();
                window.focus(&newer_focus, cx);
                view.filter_library("Track 0002".into(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, window, cx| {
                assert!(!view.playlist_menu_open());
                assert_eq!(
                    window.focused(cx).as_ref(),
                    Some(view.library_tab_focus(LibraryTab::Albums))
                );
            })
            .unwrap();
    }

    #[test]
    fn replacing_track_projection_cancels_the_held_like_subject() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        window
            .update(&mut cx, |view, _, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Local(fixture_tracks().into_iter().take(2).collect()),
                    cx,
                ));
                view.rebuild_active_library(cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, window, cx| {
                let entry = view.library_recording(0).unwrap();
                assert_eq!(entry.track.id, "track-0000");
                let subject = Subject::new(&entry.playlist, &entry.track).unwrap();
                view.like_gesture(subject, Gesture::BeginPress, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, cx| {
                view.filter_library("Track 0001".into(), cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, _| {
                assert_eq!(view.music.collections.row_len(), 1);
                assert_eq!(view.library_recording(0).unwrap().track.id, "track-0001");
            })
            .unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        window
            .update(&mut cx, |view, window, cx| {
                assert!(view.like_menu_focus().is_none());
                let entry = view.library_recording(0).unwrap();
                let subject = Subject::new(&entry.playlist, &entry.track).unwrap();
                view.like_gesture(subject, Gesture::BeginPress, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        window
            .update(&mut cx, |view, _, _| {
                assert!(view.like_menu_focus().is_some())
            })
            .unwrap();
    }

    #[test]
    fn async_menu_dismissal_focuses_the_tab_when_the_focused_track_row_is_removed() {
        let mut cx = TestAppContext::single();
        let window = cx.open_window(size(px(900.), px(660.)), |window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let raw = AnyWindowHandle::from(window);
        window
            .update(&mut cx, |view, window, cx| {
                show_guest_workspace(view, cx);
                view.workspace
                    .routes
                    .push(Route::Library(LibraryTab::Tracks));
                view.open_music_route(cx);
                view.music.request.take();
                assert!(view.receive_library_update(
                    LibraryTab::Tracks,
                    CollectionUpdate::Local(fixture_tracks().into_iter().take(2).collect()),
                    cx,
                ));
                view.rebuild_active_library(cx);
                let tab = view.library_tab_focus(LibraryTab::Tracks).clone();
                window.focus(&tab, cx);
            })
            .unwrap();
        cx.run_until_parked();
        let span = window
            .update(&mut cx, |view, _, _| {
                let entry = view.music.collections.row_at(0).unwrap().entry(&[]);
                assert_eq!(entry.title, "Track 0000");
                assert!(!view.library_recording(0).unwrap().is_playable());
                cover_span(("library-row", &entry.key))
            })
            .unwrap();
        let position = raw
            .update(&mut cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.rendered_span(span).unwrap().center()
            })
            .unwrap();
        raw.update(&mut cx, |_, window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .unwrap();
        let removed = window
            .update(&mut cx, |view, window, cx| {
                let removed = window.focused(cx).unwrap();
                assert_ne!(&removed, view.library_tab_focus(LibraryTab::Tracks));
                view.show_playlist_menu(MenuKind::LibraryTrack(0), Default::default(), window, cx);
                assert!(view.playlist_menu_open());
                assert_ne!(window.focused(cx).as_ref(), Some(&removed));
                view.filter_library("Track 0001".into(), cx);
                removed
            })
            .unwrap();
        cx.run_until_parked();
        raw.update(&mut cx, |_, window, cx| {
            window.draw(cx).clear(cx);
            assert!(window.rendered_span(span).is_none());
        })
        .unwrap();
        let reopened = window
            .update(&mut cx, |view, window, cx| {
                assert!(!view.playlist_menu_open());
                assert_ne!(window.focused(cx).as_ref(), Some(&removed));
                assert_eq!(
                    window.focused(cx).as_ref(),
                    Some(view.library_tab_focus(LibraryTab::Tracks))
                );
                view.show_playlist_menu(MenuKind::LibraryTrack(0), Default::default(), window, cx);
                view.dismiss_library_track_menu(cx);
                view.show_playlist_menu(MenuKind::LibraryTrack(0), Default::default(), window, cx);
                window.focused(cx).unwrap()
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(&mut cx, |view, window, cx| {
                assert!(view.playlist_menu_open());
                assert_eq!(window.focused(cx), Some(reopened));
            })
            .unwrap();
    }
}
