use gpui::{Context, Window};

use crate::{
    model::{PublicLink, public_link},
    music::{CatalogBinding, CatalogEntity, CatalogId, ObjectKind, independent::CatalogSource},
    providers::ProviderId,
    storage::Store,
    ui::{
        MainView,
        workspace::{CatalogPromotion, MusicTarget, Route},
    },
};

pub(in crate::ui) fn is_catalogue_kind(kind: ObjectKind) -> bool {
    matches!(kind, ObjectKind::Artist | ObjectKind::Album)
}

pub(in crate::ui) fn binding(target: &MusicTarget) -> Option<CatalogBinding> {
    CatalogBinding::new(
        target.object.clone(),
        target.profile.clone(),
        target.object.url(),
    )
}

/// Known aliases converge before history comparison. New bindings are written
/// by the page's background request so opening a page does not wait on a writer.
#[cfg(test)]
pub(in crate::ui) fn resolve_route(store: &Store, route: Route) -> Route {
    match route {
        Route::Object(target) if is_catalogue_kind(target.object.kind) => {
            if let Some(id) = binding(&target)
                .and_then(|source| store.get_catalog_binding(&source).ok().flatten())
            {
                Route::Catalog { id, hint: target }
            } else {
                Route::Object(target)
            }
        }
        Route::Catalog { id, hint } => Route::Catalog {
            id: store
                .catalog_entity(&id)
                .ok()
                .flatten()
                .map_or(id, |entity| entity.id),
            hint,
        },
        other => other,
    }
}

impl MainView {
    pub(in crate::ui) fn catalogue_connections_changed(&mut self, cx: &mut Context<Self>) {
        if self.workspace.routes.current().catalog_id().is_some() {
            self.remember_page_state(cx);
            self.open_music_route(cx);
            cx.notify();
        }
    }

    pub(super) fn promote_catalog_route(&mut self, id: CatalogId, cx: &mut Context<Self>) {
        let Some(hint) = self
            .workspace
            .routes
            .current()
            .music_target()
            .filter(|target| is_catalogue_kind(target.object.kind))
            .cloned()
        else {
            return;
        };
        match self.workspace.routes.promote_catalog(id, hint) {
            CatalogPromotion::Unchanged => return,
            CatalogPromotion::Updated => {}
            CatalogPromotion::RestoreState => {
                self.stop_workspace_scrolling();
                self.restore_scroll_state();
                if let Some(detail) = self.music.object.as_mut() {
                    detail.restore_page_state(self.workspace.routes.state(), cx);
                    detail.restoring_alias_focus = true;
                }
            }
        }
        self.persist_workspace_route(cx);
    }

    pub(super) fn open_catalogue_address(
        &mut self,
        kind: ObjectKind,
        value: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = value.trim();
        let link = catalog_address(value);
        let url = value.starts_with("http://") || value.starts_with("https://");
        if link.is_none() && !url {
            return false;
        }
        let apple = apple_catalog_address(value, self.independent_search_scope(cx));
        let apple_lookup = apple.clone();
        let initial_search_state = apple.as_ref().map(|_| {
            (
                self.catalog_search_session(),
                self.workspace.search.text(cx),
            )
        });
        let profile = self
            .connected_provider_profile(ProviderId::Jellyfin)
            .map(str::to_owned);
        let query = value.to_owned();
        let lookup = query.clone();
        let selection = self.workspace.routes.selection().0;
        self.music.catalog_address = Some(cx.spawn_in(window, async move |view, cx| {
            let (entity, native) = crate::runtime::database()
                .spawn(move || {
                    let Ok(store) = Store::open_default() else {
                        return (None, None);
                    };
                    let entity = match link {
                        Some((kind, id)) => store
                            .catalog_entity(&id)
                            .ok()
                            .flatten()
                            .filter(|entity| entity.kind == kind),
                        None => store
                            .catalog_by_address(&lookup, profile.as_deref())
                            .ok()
                            .flatten(),
                    };
                    let native = apple_lookup.filter(|_| entity.is_none()).and_then(|apple| {
                        store
                            .native_music_alias(&crate::model::region(), &apple)
                            .ok()
                            .flatten()
                            .filter(|object| {
                                object.kind == apple.kind
                                    && !object.provider.is_profile_scoped()
                                    && object.is_valid()
                            })
                    });
                    (entity, native)
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                if view.workspace.routes.selection().0 == selection {
                    view.music.catalog_address = None;
                    if let Some((session, text)) = initial_search_state
                        && (view.catalog_search_session() != session
                            || view.workspace.search.text(cx) != text
                            || !view.independent_search_scope(cx))
                    {
                        return;
                    }
                    let native = native.and_then(|object| {
                        let profile = view.connected_provider_profile(object.provider)?;
                        Some(MusicTarget {
                            object,
                            profile: Some(profile.to_owned()),
                            title: String::new(),
                            artwork: None,
                        })
                    });
                    if let Some(route) =
                        address_route(entity.and_then(route_to_entity), native, apple)
                    {
                        if let Route::PublicMusic { link } = &route
                            && view.workspace.routes.current().same_destination(&route)
                        {
                            if !view.music_request_pending()
                                && view
                                    .music
                                    .public_detail
                                    .as_ref()
                                    .is_some_and(Result::is_err)
                            {
                                view.load_public_detail(link.clone(), cx);
                            }
                        } else {
                            view.navigate(route, window, cx);
                        }
                    } else {
                        view.show_submitted_catalog_query(kind, query, window, cx);
                    }
                }
            });
        }));
        true
    }

    pub(in crate::ui) fn catalog_permalink(&self) -> Option<String> {
        let route = self.workspace.routes.current();
        let kind = route.music_target()?.object.kind;
        let id = route.catalog_id()?;
        Some(format!("mediadeka://{}/{id}", kind.path()))
    }
}

fn catalog_address(value: &str) -> Option<(ObjectKind, CatalogId)> {
    let path = value.strip_prefix("mediadeka://")?;
    let (kind, id) = path.split_once('/')?;
    let kind = match kind {
        "artist" => ObjectKind::Artist,
        "album" => ObjectKind::Album,
        _ => return None,
    };
    Some((kind, CatalogId::parse(id)?))
}

fn apple_catalog_address(value: &str, independent: bool) -> Option<PublicLink> {
    if !independent || value.len() > 2048 || value.chars().any(char::is_control) {
        return None;
    }
    let link = public_link(value)?;
    (CatalogSource::from_link(&link) == Some(CatalogSource::ITunes)
        && matches!(
            link.kind,
            ObjectKind::Artist | ObjectKind::Album | ObjectKind::Track
        )
        && link
            .id
            .parse::<u64>()
            .is_ok_and(|id| id != 0 && id.to_string() == link.id))
    .then_some(link)
}

fn address_route(
    canonical: Option<Route>,
    native: Option<MusicTarget>,
    apple: Option<PublicLink>,
) -> Option<Route> {
    canonical
        .or_else(|| native.map(Route::Object))
        .or_else(|| apple.map(|link| Route::PublicMusic { link }))
}

fn route_to_entity(entity: CatalogEntity) -> Option<Route> {
    let source = entity.bindings.into_iter().next()?;
    Some(Route::Catalog {
        id: entity.id,
        hint: MusicTarget {
            object: source.object,
            profile: source.profile,
            title: String::new(),
            artwork: None,
        },
    })
}

#[cfg(test)]
mod tests {
    use std::{
        future,
        sync::{Arc, atomic::AtomicBool},
    };

    use gpui::{
        AnyWindowHandle, Entity, InputEvent, ScrollDelta, ScrollWheelEvent, TestAppContext, div,
        point, prelude::*, px,
    };

    use crate::{
        appearance::Appearance,
        music::{MusicPage, ObjectRef, ReleaseProfile, ScopedPage},
        ui::{
            components::scrollbar::ScrollSurface,
            music::{Request, detail::Detail},
            playlist::navigation::Destination,
            workspace::PageState,
        },
    };

    use super::*;

    #[test]
    fn submitted_apple_addresses_keep_their_type_and_respect_catalog_scope() {
        for (address, kind, id) in [
            (
                "https://itunes.apple.com/ru/artist/fixture/42",
                ObjectKind::Artist,
                "42",
            ),
            (
                "https://music.apple.com/ru/album/fixture/42",
                ObjectKind::Album,
                "42",
            ),
            (
                "https://music.apple.com/us/song/42",
                ObjectKind::Track,
                "42",
            ),
            (
                "https://music.apple.com/us/album/fixture/42?i=17",
                ObjectKind::Track,
                "17",
            ),
        ] {
            assert!(apple_catalog_address(address, false).is_none());
            let apple = apple_catalog_address(address, true).unwrap();
            assert_eq!(apple.kind, kind);
            assert_eq!(apple.id, id);
            assert!(matches!(
                address_route(None, None, Some(apple)),
                Some(Route::PublicMusic { link }) if link.kind == kind && link.id == id
            ));
        }
        for address in [
            "https://music.apple.com/us/playlist/fixture/pl.fixture",
            "https://music.apple.com/us/album/0",
            "https://music.apple.com/us/album/001",
            "https://music.apple.com/us/album/42?i=wrong",
            "https://music.apple.com.example.test/us/album/42",
            "https://www.deezer.com/album/42",
        ] {
            assert!(apple_catalog_address(address, true).is_none(), "{address}");
        }
    }

    #[test]
    fn confirmed_catalog_or_connected_alias_precedes_apple_metadata() {
        let apple = apple_catalog_address("https://music.apple.com/us/album/42", true).unwrap();
        let alias = MusicTarget {
            object: ObjectRef::native(ProviderId::YandexMusic, ObjectKind::Album, "55".into())
                .unwrap(),
            profile: Some("fixture".into()),
            title: String::new(),
            artwork: None,
        };
        let canonical = Route::Catalog {
            id: CatalogId::parse("01aa1201201201201201201201201201").unwrap(),
            hint: alias.clone(),
        };
        assert!(
            address_route(
                Some(canonical.clone()),
                Some(alias.clone()),
                Some(apple.clone())
            ) == Some(canonical)
        );
        assert!(
            address_route(None, Some(alias.clone()), Some(apple)) == Some(Route::Object(alias))
        );
        assert!(address_route(None, None, None).is_none());
    }

    struct CachedRelease(Entity<MainView>);

    impl Render for CachedRelease {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let viewport = self.0.update(cx, |view, cx| {
                view.scroll_area(div().h(px(118.)).w_full(), px(20.), window, cx)
            });
            div().size(px(100.)).flex().flex_col().child(viewport)
        }
    }

    #[test]
    fn alias_promotion_restores_the_live_release_and_keeps_unapplied_scroll() {
        let canonical = CatalogId::parse("01aa1201201201201201201201201201").unwrap();
        let target = |kind, id| MusicTarget {
            object: ObjectRef {
                provider: ProviderId::YandexMusic,
                kind,
                id,
            },
            profile: None,
            title: "Альбом".into(),
            artwork: None,
        };
        let first = target(ObjectKind::Album, "11".into());
        let alias = target(ObjectKind::Album, "22".into());
        let link = Destination::Object(target(ObjectKind::Artist, "33".into()));
        let offset = px(72.);
        let page = |target: &MusicTarget| ScopedPage {
            page: Arc::new(MusicPage::new(target.object.clone(), target.title.clone())),
            profile: None,
            receipt: None,
        };
        let mut context = TestAppContext::single();
        let window = context.add_window(|window, cx| {
            crate::ui::theme::install(cx);
            MainView::new(window, cx, false, Some(true), Appearance::default())
        });
        let view = window.update(&mut context, |_, _, cx| cx.entity()).unwrap();
        let cached_release = AnyWindowHandle::from(context.add_window(|_, _| CachedRelease(view)));
        window
            .update(&mut context, |view, window, cx| {
                view.workspace.routes.push(Route::Catalog {
                    id: canonical.clone(),
                    hint: first.clone(),
                });
                let mut detail = Detail::new(first.clone());
                detail.data = Some(page(&first));
                view.music.object = Some(detail);
                view.remember_release_link("related-artist", 12, &link);
                let saved = view.release_location(offset).unwrap();
                view.workspace.routes.remember(PageState::Release(saved));

                view.workspace.routes.push(Route::Object(alias.clone()));
                view.workspace.routes.push(Route::History);
                view.workspace.routes.step(false);
                let selection = view.workspace.routes.selection();
                let mut detail = Detail::new(alias.clone());
                detail.data = detail.release.update(ReleaseProfile {
                    sources: vec![page(&alias), page(&first)],
                });
                assert_eq!(detail.data.as_ref().unwrap().page.reference, alias.object);
                view.music.object = Some(detail);
                let player_focus = cx.focus_handle();
                window.focus(&player_focus, cx);

                view.promote_catalog_route(canonical, cx);
                let detail = view.music.object.as_ref().unwrap();
                assert!(detail.target == alias);
                assert_eq!(detail.data.as_ref().unwrap().page.reference, first.object);
                assert_eq!(view.workspace.routes.selection(), selection);
                assert!(view.release_link_focus("related-artist", &link).is_some());
                view.restore_workspace_focus(true, window, cx);
                assert_eq!(window.focused(cx), Some(player_focus));
                assert!(view.take_release_link_focus().is_none());

                view.music.request = Some(Request {
                    cancelled: Arc::new(AtomicBool::new(false)),
                    _task: cx.spawn(async |_, _| future::pending().await),
                });
                view.settle_pending_scroll(window, cx);
                assert_eq!(view.scroll.offset().y, -offset);
            })
            .unwrap();
        cached_release
            .update(&mut context, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        window
            .update(&mut context, |view, window, cx| {
                let surface = ScrollSurface::Area(view.scroll.clone());
                assert_eq!(surface.extent(), px(18.));
                assert_eq!(view.scroll.offset().y, -px(18.));
                view.remember_page_state(cx);
                let PageState::Release(saved) = view.workspace.routes.state() else {
                    panic!("expected a release location");
                };
                assert_eq!(saved.scroll, offset);

                let dragged_offset = px(5.);
                view.set_scrollbar_offset(&surface, dragged_offset, None, window, cx);
                view.settle_pending_scroll(window, cx);
                assert_eq!(view.scroll.offset().y, -dragged_offset);
                view.remember_page_state(cx);
                let PageState::Release(saved) = view.workspace.routes.state() else {
                    panic!("expected a release location after dragging the scrollbar");
                };
                assert_eq!(saved.scroll, dragged_offset);

                view.workspace.routes.step(false);
                assert!(view.workspace.routes.current().catalog_id().is_none());
                view.workspace.routes.step(true);
                let PageState::Release(saved) = view.workspace.routes.state() else {
                    panic!("expected a release location after returning");
                };
                assert_eq!(saved.scroll, dragged_offset);
                let mut detail = view.music.object.take().unwrap();
                detail.restore_page_state(view.workspace.routes.state(), cx);
                view.music.object = Some(detail);
                let focus = view.release_link_focus("related-artist", &link).unwrap();
                assert!(view.take_release_link_focus() == Some(focus));

                let saved = view.release_location(offset).unwrap();
                view.workspace.routes.remember(PageState::Release(saved));
                view.restore_scroll_state();
                view.settle_pending_scroll(window, cx);
            })
            .unwrap();
        cached_release
            .update(&mut context, |_, window, cx| {
                window.draw(cx).clear(cx);
                for (delta, propagate) in [
                    (point(px(13.), px(0.)), true),
                    (point(px(0.), px(13.)), false),
                ] {
                    let result = window.dispatch_event(
                        ScrollWheelEvent {
                            position: point(px(50.), px(10.)),
                            delta: ScrollDelta::Pixels(delta),
                            ..Default::default()
                        }
                        .to_platform_input(),
                        cx,
                    );
                    assert_eq!(result.propagate, propagate);
                }
            })
            .unwrap();
        window
            .update(&mut context, |view, window, cx| {
                assert_eq!(view.scroll.offset().y, -px(5.));
                view.settle_pending_scroll(window, cx);
                assert_eq!(view.scroll.offset().y, -px(5.));
                view.remember_page_state(cx);
                let PageState::Release(saved) = view.workspace.routes.state() else {
                    panic!("expected a release location after scrolling the header");
                };
                assert_eq!(saved.scroll, px(5.));
                view.workspace.routes.step(true);
                assert!(view.workspace.routes.current() == &Route::History);
            })
            .unwrap();
    }

    #[test]
    fn catalogue_links_encode_the_object_kind_and_validate_the_whole_id() {
        let id = "01aa1201201201201201201201201201";
        assert_eq!(
            catalog_address(&format!("mediadeka://album/{id}"))
                .map(|(kind, id)| (kind, id.to_string())),
            Some((ObjectKind::Album, id.to_owned()))
        );
        assert!(catalog_address(&format!("mediadeka://track/{id}")).is_none());
        assert!(catalog_address(&format!("mediadeka://album/{id}?source=spotify")).is_none());
    }

    #[test]
    fn legacy_workspace_and_internal_bookmark_resolve_to_the_same_route_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let target = |provider, id: &str| MusicTarget {
            object: ObjectRef::native(provider, ObjectKind::Album, id.into()).unwrap(),
            profile: None,
            title: "Издание".into(),
            artwork: None,
        };
        let spotify = target(ProviderId::Spotify, "4m2880jivSbbyEGAKfITCa");
        let yandex = target(ProviderId::YandexMusic, "573515");
        let spotify_binding = binding(&spotify).unwrap();
        let yandex_binding = binding(&yandex).unwrap();
        let canonical = store.resolve_catalog_binding(&spotify_binding).unwrap();
        let old_id = store.resolve_catalog_binding(&yandex_binding).unwrap();
        assert_ne!(canonical, old_id);
        let old_workspace = serde_json::to_string(&Route::Object(yandex.clone())).unwrap();
        store.save_workspace_route(&old_workspace).unwrap();
        let generation = store.catalog_generation().unwrap();
        assert_eq!(
            store
                .confirm_catalog_bindings(&[spotify_binding, yandex_binding], generation)
                .unwrap(),
            Some(canonical.clone())
        );
        let store = Store::open(directory.path()).unwrap();
        let restored = serde_json::from_str(&store.workspace_route().unwrap().unwrap()).unwrap();
        let native = resolve_route(&store, restored);
        let bookmark = resolve_route(
            &store,
            Route::Catalog {
                id: old_id,
                hint: yandex,
            },
        );
        let alias = resolve_route(&store, Route::Object(spotify));
        assert_eq!(native.catalog_id(), Some(&canonical));
        assert!(native.same_destination(&bookmark));
        assert!(native.same_destination(&alias));
    }
}
