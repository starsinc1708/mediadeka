use gpui::{Context, Div, Role, Toggled, div, prelude::*, px};

use crate::{
    storage::{
        CollectionDisplay, CollectionDisplayChange, CollectionKind, CollectionView, LocalChange,
        LocalChangeState, Store,
    },
    ui::{
        MainView,
        components::{
            Activate, button, paint_section_tab,
            slider::{Slider, slider},
        },
        music::status,
        theme::secondary,
        workspace::LibraryTab,
    },
};

#[derive(Default)]
pub(in crate::ui::music) struct CollectionViews {
    albums: Option<CollectionDisplay>,
    playlists: Option<CollectionDisplay>,
    error: Option<String>,
    loading: [bool; 2],
    saving: [bool; 2],
    pending: [[Option<CollectionDisplayChange>; 2]; 2],
}

fn slot_index(kind: CollectionKind) -> usize {
    match kind {
        CollectionKind::Albums => 0,
        CollectionKind::Playlists => 1,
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
            Self::Tracks | Self::Artists => None,
        }
    }
}

impl CollectionViews {
    pub(super) fn get(&self, kind: CollectionKind) -> CollectionDisplay {
        self.saved(kind).unwrap_or_default()
    }

    fn saved(&self, kind: CollectionKind) -> Option<CollectionDisplay> {
        match kind {
            CollectionKind::Albums => self.albums,
            CollectionKind::Playlists => self.playlists,
        }
    }

    pub(super) fn layout_ready(&self, kind: CollectionKind) -> bool {
        self.saved(kind).is_some() || !self.loading[slot_index(kind)]
    }

    fn slot(&mut self, kind: CollectionKind) -> &mut Option<CollectionDisplay> {
        match kind {
            CollectionKind::Albums => &mut self.albums,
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
                    Err(error) => {
                        views.error = Some(format!("Не удалось прочитать вид коллекции. {error}"))
                    }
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
                            views.error =
                                Some(format!("Не удалось сохранить вид коллекции. {error}"))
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
    fn update_collection_display(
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

    fn set_collection_card_edge(&mut self, value: f64, cx: &mut Context<Self>) {
        let Some(kind) = self
            .music_page()
            .library_tab()
            .and_then(LibraryTab::collection_kind)
        else {
            return;
        };
        let min = f64::from(CollectionDisplay::MIN_CARD_EDGE);
        let step = f64::from(CollectionDisplay::CARD_EDGE_STEP);
        let edge = min + ((value - min) / step).round() * step;
        let edge = (edge as u16).clamp(
            CollectionDisplay::MIN_CARD_EDGE,
            CollectionDisplay::MAX_CARD_EDGE,
        );
        self.update_collection_display(kind, CollectionDisplayChange::CardEdge(edge), cx);
    }

    pub(super) fn collection_view_controls(&self, kind: CollectionKind, cx: &Context<Self>) -> Div {
        let views = &self.music.collection_views;
        let selected = views.get(kind);
        let material = crate::ui::design_system::controls::material(cx);
        let mode = div()
            .id("collection-view-modes")
            .accessibility_id("collection-view-modes")
            .role(Role::RadioGroup)
            .aria_label("Вид коллекции")
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(2.))
            .children(
                [
                    (CollectionView::Grid, "Сетка"),
                    (CollectionView::List, "Список"),
                    (CollectionView::Compact, "Компактный"),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (view, label))| {
                    let picked = view == selected.view;
                    paint_section_tab(
                        button(
                            format!("collection-view-{}", view.as_str()),
                            label,
                            33 + index as isize,
                        )
                        .role(Role::RadioButton)
                        .aria_selected(picked)
                        .aria_toggled(Toggled::from(picked))
                        .h(px(30.))
                        .px(px(8.))
                        .text_size(px(13.))
                        .child(label),
                        material,
                        picked,
                    )
                    .on_activate(cx.listener(move |main, _, _, cx| {
                        main.update_collection_display(
                            kind,
                            CollectionDisplayChange::View(view),
                            cx,
                        );
                    }))
                }),
            );
        let size = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(secondary())
                        .child("Размер обложек"),
                )
                .child(div().flex().w(px(96.)).child(slider(
                    "collection-card-size",
                    "Размер обложек",
                    36,
                    Slider {
                        value: f64::from(selected.card_edge),
                        min: f64::from(CollectionDisplay::MIN_CARD_EDGE),
                        max: f64::from(CollectionDisplay::MAX_CARD_EDGE),
                        step: f64::from(CollectionDisplay::CARD_EDGE_STEP),
                        enabled: true,
                    },
                    Self::set_collection_card_edge,
                    cx,
                )))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(14.))
                    .child(mode)
                    .children((selected.view == CollectionView::Grid).then(size)),
            )
            .children(
                views
                    .error
                    .as_ref()
                    .map(|error| status("collection-layout-error", error.clone())),
            )
    }
}

#[cfg(feature = "capture")]
impl MainView {
    pub fn saved_collection_view_for_capture(&self) -> Option<(&'static str, u16)> {
        let kind = self.music_page().library_tab()?.collection_kind()?;
        let saved = Store::open_default().ok()?.collection_display(kind).ok()?;
        Some((saved.view.as_str(), saved.card_edge))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{
        AnyWindowHandle, InputEvent, ListOffset, ScrollDelta, ScrollWheelEvent, TestAppContext,
        point, size,
    };

    use crate::{
        appearance::Appearance,
        music::library::{Entry, source_entries},
        providers::{Home, HomeItem, ProviderId, collections::Collection},
        state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
        storage::{LocalPlaylistSummary, Snapshot},
        ui::{
            music::collections::Source,
            workspace::{LibraryLocation, LibraryScroll, PageState, Route},
        },
    };

    use super::*;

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
                accounts: Vec::new(),
                switch_issue: None,
            }),
        );
        cx.notify();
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
                library.publish_test_playlist_snapshot(true);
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
                    library.publish_test_playlist_snapshot(true);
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
                    library.publish_test_playlist_snapshot(true);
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
            window.dispatch_event(
                ScrollWheelEvent {
                    position: point(px(450.), px(400.)),
                    delta: ScrollDelta::Pixels(point(px(0.), -px(18_000.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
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
                assert_eq!(restored.row, saved.row, "restored offset {:?}, saved offset {:?}, rows {}, ready {}, loading {}, row at saved rank {}", restored.offset, saved.offset, library.row_len(), library.layout_ready(), library.playlist_loading(), library.row_at(saved.offset.item_ix.saturating_sub(1)).is_some());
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
                    library.row_at(0).unwrap().entry(library.row_source()).title,
                    "Playlist 0999"
                );
                assert!(library.results.visible.is_empty());
            })
            .unwrap();
    }
}
