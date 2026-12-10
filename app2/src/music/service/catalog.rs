use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    music::{CatalogBinding, CatalogEntity, CatalogId, MusicPage, ObjectKind, ObjectRef},
    providers::{ErrorKind, ProviderError, ProviderId},
    storage::{Account, Store},
};

use super::{
    LoadFailure, PageQuery, PageUpdate, ScopedPage, artist, display_error, region, release,
    scoped_cache,
};

mod discovery;
#[cfg(test)]
mod tests;

pub(in crate::music) use discovery::{Discovery, discover};

#[derive(Clone, Copy)]
pub(in crate::music) enum Sources<'a> {
    Origin,
    Connected(&'a [Source]),
}

impl<'a> Sources<'a> {
    pub(in crate::music) fn known(self) -> &'a [Source] {
        match self {
            Self::Origin => &[],
            Self::Connected(known) => known,
        }
    }

    pub(in crate::music) fn accounts(
        self,
        store: &Store,
        origin: ProviderId,
    ) -> Result<Vec<Account>, LoadFailure> {
        if matches!(self, Self::Origin) {
            return Ok(Vec::new());
        }
        Ok(store
            .accounts()
            .map_err(display_error)?
            .into_iter()
            .filter(|summary| summary.provider != origin)
            .filter_map(|summary| {
                store
                    .account(summary.provider, &summary.profile.id)
                    .ok()
                    .flatten()
            })
            .filter(|account| matches!(store.account_revoked(account), Ok(false)))
            .collect())
    }
}

pub(in crate::music) struct Source {
    pub(in crate::music) object: ObjectRef,
    account: Option<Account>,
}

impl Source {
    pub(in crate::music) fn query<'a>(&self, store: &'a Store, region: &str) -> PageQuery<'a> {
        PageQuery::for_account(store, &self.object, self.account.clone(), region)
    }

    pub(in crate::music) fn public_cache(&self, store: &Store, region: &str) -> Option<ScopedPage> {
        if self.account.is_none() || self.object.provider.is_profile_scoped() {
            return None;
        }
        let query = PageQuery::for_account(store, &self.object, None, region);
        let page = query.cached().ok()??;
        exact(&page.data, &self.object).then(|| scoped_cache(page, &query))
    }

    pub(in crate::music) fn read(
        &self,
        store: &Store,
        region: &str,
        cancelled: &AtomicBool,
        emit: impl Fn(Result<ScopedPage, ProviderError>),
    ) {
        let query = self.query(store, region);
        if let Ok(Some(page)) = query.cached()
            && exact(&page.data, &self.object)
        {
            let fresh = page.fresh(self.object.kind);
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            emit(Ok(scoped_cache(page, &query)));
            if fresh {
                return;
            }
        } else if let Some(page) = self.public_cache(store, region)
            && !cancelled.load(Ordering::Relaxed)
        {
            emit(Ok(page));
        }
        let refreshed = query.refresh_cached(cancelled).and_then(|page| {
            if exact(&page.data, &self.object) {
                Ok(scoped_cache(page, &query))
            } else {
                Err(ProviderError {
                    kind: ErrorKind::InvalidResponse,
                    message: "Каталог вернул другой объект.".into(),
                })
            }
        });
        if !cancelled.load(Ordering::Relaxed) {
            if let Err(error) = &refreshed
                && error.kind == ErrorKind::Revoked
                && let Some(page) = self.public_cache(store, region)
            {
                emit(Ok(page));
            } else {
                emit(refreshed);
            }
        }
    }
}

pub(crate) fn load_catalog_page(id: &CatalogId, cancelled: &AtomicBool, emit: impl Fn(PageUpdate)) {
    if let Err(LoadFailure {
        message,
        hide,
        needs_sign_in,
    }) = load(id, cancelled, &emit)
        && !cancelled.load(Ordering::Relaxed)
    {
        emit(PageUpdate::Error {
            message,
            hide,
            needs_sign_in,
        });
    }
}

fn load(
    id: &CatalogId,
    cancelled: &AtomicBool,
    emit: &impl Fn(PageUpdate),
) -> Result<(), LoadFailure> {
    let store = Store::open_default().map_err(display_error)?;
    load_scoped(&store, &region(), id, cancelled, emit)
}

fn load_scoped(
    store: &Store,
    region: &str,
    id: &CatalogId,
    cancelled: &AtomicBool,
    emit: &impl Fn(PageUpdate),
) -> Result<(), LoadFailure> {
    let generation = store.catalog_generation().map_err(display_error)?;
    let entity = store
        .catalog_entity(id)
        .map_err(display_error)?
        .ok_or_else(|| display_error("Этой страницы нет в каталоге Mediadeka."))?;
    if cancelled.load(Ordering::Relaxed) {
        return Ok(());
    }
    emit(PageUpdate::Catalog(entity.id.clone()));
    let sources = available(store, region, &entity);
    let unavailable = sources
        .is_empty()
        .then(|| {
            entity
                .preferred
                .as_ref()
                .or_else(|| entity.bindings.first())
                .cloned()
        })
        .flatten();
    let selected = sources.first();
    let Some(object) = selected
        .map(|source| &source.object)
        .or_else(|| unavailable.as_ref().map(|binding| &binding.object))
    else {
        return Err(LoadFailure::access(
            "Подключите доступную площадку для этой страницы.",
            true,
        ));
    };
    let profile = selected
        .and_then(|source| {
            source
                .account
                .as_ref()
                .map(|account| account.profile.id.as_str())
        })
        .or_else(|| {
            unavailable
                .as_ref()
                .and_then(|binding| binding.profile.as_deref())
        });

    // Only the loaders' verified aggregates can add bindings. Detached or
    // superseded work cannot recreate records across a cache-generation change.
    let current = RefCell::new(entity.id);
    let recorded = RefCell::new(entity.bindings);
    let saw_origin = Cell::new(false);
    let forward = |update: PageUpdate| {
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        let pages = match &update {
            PageUpdate::Data(page) if exact(&page.page, object) => {
                saw_origin.set(true);
                &[]
            }
            PageUpdate::Artist(profile) => profile.sources.as_slice(),
            PageUpdate::Release(profile) => profile.sources.as_slice(),
            _ => &[],
        };
        let fresh = |scoped: &ScopedPage| {
            scoped
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.fresh())
        };
        let permitted = |source: &ScopedPage| {
            source
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.account_is_current(store))
        };
        let current_origin = pages.iter().find(|scope| {
            exact(&scope.page, object) && scope.profile.as_deref() == profile && permitted(scope)
        });
        let bindings: Vec<_> = if let Some(origin) = current_origin {
            pages
                .iter()
                .filter(|source| {
                    permitted(source)
                        && (std::ptr::eq(*source, origin)
                            || (fresh(origin) && fresh(source))
                            || stable_cached_pair(&origin.page, &source.page))
                })
                .filter_map(as_binding)
                .collect()
        } else if unavailable.is_some() && !saw_origin.get() {
            // With no origin data the discovery workers only accept exact, previously
            // verified associations or older UPC/track-list proofs. Restore those
            // aliases without opening the detached account's native snapshot.
            pages
                .iter()
                .filter(|source| permitted(source))
                .filter_map(as_binding)
                .collect()
        } else {
            Vec::new()
        };
        if bindings
            .iter()
            .any(|binding| !recorded.borrow().contains(binding))
        {
            let mut merged = bindings;
            // When the first source has gone offline, anchor any newly loaded
            // aliases to the existing entity without reading its private data.
            if let Some(anchor) = recorded.borrow().first() {
                merged.push(anchor.clone());
            }
            if let Ok(Some(next)) = store.confirm_catalog_bindings(&merged, generation) {
                for binding in merged {
                    if !recorded.borrow().contains(&binding) {
                        recorded.borrow_mut().push(binding);
                    }
                }
                if next != *current.borrow() {
                    *current.borrow_mut() = next.clone();
                    emit(PageUpdate::Catalog(next));
                }
            }
        }
        emit(update);
    };
    let outcome = match entity.kind {
        ObjectKind::Artist => artist::load(
            store,
            region,
            object,
            profile,
            cancelled,
            &forward,
            Sources::Connected(&sources),
        ),
        ObjectKind::Album => release::load(
            store,
            region,
            object,
            profile,
            cancelled,
            &forward,
            Sources::Connected(&sources),
        ),
        _ => Err(display_error(
            "Этот тип объекта не поддерживается внутренним каталогом.",
        )),
    };
    let current = current.into_inner();
    if !cancelled.load(Ordering::Relaxed)
        && let Ok(Some(updated)) = store.catalog_entity(&current)
        && updated.id != current
    {
        emit(PageUpdate::Catalog(updated.id));
    }
    outcome
}

fn available(store: &Store, region: &str, entity: &CatalogEntity) -> Vec<Source> {
    let mut choices = Vec::new();
    for binding in &entity.bindings {
        let provider = binding.object.provider;
        let account = if provider.is_profile_scoped() {
            binding
                .profile
                .as_deref()
                .and_then(|profile| store.account(provider, profile).ok().flatten())
        } else {
            store.preferred_account(provider).ok().flatten()
        }
        .filter(|account| matches!(store.account_revoked(account), Ok(false)));
        let accepts_public = matches!(provider, ProviderId::YandexMusic | ProviderId::YouTubeMusic);
        if provider.is_profile_scoped() && account.is_none() {
            continue;
        }
        let has_account = account.is_some();
        let source = Source {
            object: binding.object.clone(),
            account,
        };
        if has_account
            || accepts_public
            || source
                .query(store, region)
                .cached()
                .ok()
                .flatten()
                .is_some_and(|page| exact(&page.data, &source.object))
        {
            let profile = source
                .account
                .as_ref()
                .map(|account| account.profile.id.as_str());
            let preferred = entity.preferred.as_ref().is_some_and(|preferred| {
                preferred.object.provider == provider
                    && preferred.native_key() == binding.native_key()
                    && preferred.profile.as_deref() == profile
            });
            choices.push(((!preferred, provider, source.object.id.clone()), source));
        }
    }
    choices.sort_by(|(a, _), (b, _)| a.cmp(b));
    let mut seen = HashSet::new();
    choices
        .into_iter()
        .filter_map(|(_, source)| seen.insert(source.object.provider).then_some(source))
        .collect()
}

fn as_binding(page: &ScopedPage) -> Option<CatalogBinding> {
    let object = &page.page.reference;
    CatalogBinding::new(object.clone(), page.profile.clone(), page.page.url.clone())
        .or_else(|| CatalogBinding::new(object.clone(), page.profile.clone(), None))
}

fn exact(page: &MusicPage, address: &ObjectRef) -> bool {
    match address.kind {
        ObjectKind::Artist => artist::has_address(page, address),
        ObjectKind::Album => release::has_address(page, address),
        _ => false,
    }
}

fn stable_cached_pair(left: &MusicPage, right: &MusicPage) -> bool {
    match left.reference.kind {
        ObjectKind::Artist => artist::stable_cached_identity(left, right),
        ObjectKind::Album => release::stable_cached_edition(left, right),
        _ => false,
    }
}
