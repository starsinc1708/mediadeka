use gpui::{Context, Window};

use crate::{
    music::{CatalogBinding, CatalogEntity, CatalogId, ObjectKind},
    providers::ProviderId,
    storage::Store,
    ui::{
        MainView,
        workspace::{MusicTarget, Route},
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
        let route = self.workspace.routes.current();
        if route.catalog_id() == Some(&id) {
            return;
        }
        if let Some(hint) = route
            .music_target()
            .filter(|target| is_catalogue_kind(target.object.kind))
            .cloned()
        {
            self.workspace
                .routes
                .replace_current(Route::Catalog { id, hint });
            self.persist_workspace_route(cx);
        }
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
        let profile = self
            .connected_provider_profile(ProviderId::Jellyfin)
            .map(str::to_owned);
        let query = value.to_owned();
        let lookup = query.clone();
        let selection = self.workspace.routes.selection().0;
        self.music.catalog_address = Some(cx.spawn_in(window, async move |view, cx| {
            let entity = crate::runtime::database()
                .spawn(move || {
                    let store = Store::open_default().ok()?;
                    match link {
                        Some((kind, id)) => store
                            .catalog_entity(&id)
                            .ok()
                            .flatten()
                            .filter(|entity| entity.kind == kind),
                        None => store
                            .catalog_by_address(&lookup, profile.as_deref())
                            .ok()
                            .flatten(),
                    }
                })
                .await;
            let route = entity.and_then(route_to_entity);
            let _ = view.update_in(cx, |view, window, cx| {
                if view.workspace.routes.selection().0 == selection {
                    view.music.catalog_address = None;
                    if let Some(route) = route {
                        view.navigate(route, window, cx);
                    } else {
                        view.show_catalog_query(kind, query, window, cx);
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
    use super::*;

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
        use crate::music::ObjectRef;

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
