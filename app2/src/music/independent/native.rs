use super::*;
use crate::music::{likes::timestamp_ms, links::musicbrainz::catalog::fetch_native_page};
use crate::storage::native_catalog::{NativeCatalogSnapshot, NativePage};

pub(crate) fn refresh_native_catalog(
    store: &Store,
    link: &PublicLink,
    stop: &AtomicBool,
) -> CatalogResult<NativeCatalogSnapshot> {
    refresh(store, link, stop, false)
}
#[cfg(test)]
fn refresh_artist_appearances(
    store: &Store,
    link: &PublicLink,
    stop: &AtomicBool,
) -> CatalogResult<NativeCatalogSnapshot> {
    refresh(store, link, stop, true)
}
fn refresh(
    store: &Store,
    link: &PublicLink,
    stop: &AtomicBool,
    appearances: bool,
) -> CatalogResult<NativeCatalogSnapshot> {
    refresh_with(store, link, stop, appearances, fetch_native_page)
}

fn refresh_with(
    store: &Store,
    link: &PublicLink,
    stop: &AtomicBool,
    appearances: bool,
    fetch: impl FnOnce(
        &PublicLink,
        Option<CatalogHit>,
        usize,
        bool,
        &AtomicBool,
    ) -> CatalogResult<NativePage>,
) -> CatalogResult<NativeCatalogSnapshot> {
    if stop.load(Ordering::Acquire) {
        return Err(CatalogError::Cancelled);
    }
    if CatalogSource::from_link(link) != Some(CatalogSource::MusicBrainz) {
        return Err(CatalogError::Unavailable);
    }
    let from = if appearances {
        store.native_appearances_cursor(link)
    } else {
        store.native_catalog_cursor(link)
    }
    .map_err(|_| CatalogError::Unavailable)?;
    let cached = store
        .native_catalog_staged_parent(from)
        .map_err(|_| CatalogError::Unavailable)?;
    let page = match fetch(link, cached, from.offset, appearances, stop) {
        Ok(page) => page,
        Err(CatalogError::Cancelled) => return Err(CatalogError::Cancelled),
        Err(error) => {
            let _ = store.native_catalog_failed(link, from);
            return Err(error);
        }
    };
    if stop.load(Ordering::Acquire) {
        return Err(CatalogError::Cancelled);
    }
    if let Err(error) = store.save_native_page(link, from, page, timestamp_ms()) {
        match error {
            crate::storage::StoreError::InvalidData => {
                let _ = store.abandon_native_stage(link, from);
            }
            crate::storage::StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
                if code.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                let _ = store.abandon_native_stage(link, from);
            }
            _ => {}
        }
        return Err(CatalogError::Unavailable);
    }
    if !appearances {
        super::cache::forget_native_page(link);
    }
    if appearances {
        store.native_catalog_appearances(link)
    } else {
        store.native_catalog_snapshot(link)
    }
    .map_err(|_| CatalogError::Unavailable)?
    .ok_or(CatalogError::Unavailable)
}

pub(super) fn detail(
    store: &Store,
    link: &PublicLink,
    stop: &AtomicBool,
) -> CatalogResult<CatalogDetail> {
    if stop.load(Ordering::Acquire) {
        return Err(CatalogError::Cancelled);
    }
    let cached = store
        .native_catalog_snapshot(link)
        .map_err(|_| CatalogError::Unavailable)?;
    if let Some(snapshot) = &cached
        && !snapshot.refresh_incomplete
        && timestamp_ms().saturating_sub(snapshot.fetched_at_ms) < 86_400_000
    {
        return Ok(snapshot.detail.clone());
    }
    match refresh_native_catalog(store, link, stop) {
        Ok(snapshot) => Ok(snapshot.detail),
        Err(CatalogError::Cancelled) => Err(CatalogError::Cancelled),
        Err(err) => cached.map(|s| s.detail).ok_or(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporary_service_failure_keeps_complete_result_and_continuation_across_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path()).unwrap();
        let id = "00000000-0000-4000-8000-000000000057";
        let parent = PublicLink {
            platform: "musicbrainz".into(),
            kind: ObjectKind::Artist,
            id: id.into(),
            url: format!("https://musicbrainz.org/artist/{id}"),
        };
        let group = |n: usize| {
            let id = format!("00000000-0000-4000-8000-{n:012x}");
            CatalogHit::new(
                PublicLink {
                    platform: "musicbrainz".into(),
                    kind: ObjectKind::Album,
                    url: format!("https://musicbrainz.org/release-group/{id}"),
                    id,
                },
                format!("Group {n}"),
            )
        };
        let page = |n, total| NativePage {
            item: CatalogHit::new(parent.clone(), "Artist".into()),
            entries: vec![("credited_group", group(n))],
            received: 1,
            total,
        };
        let stop = AtomicBool::new(false);
        let full = refresh_with(&store, &parent, &stop, false, |_, _, offset, _, _| {
            assert_eq!(offset, 0);
            Ok(page(1, 1))
        })
        .unwrap();
        let partial = refresh_with(&store, &parent, &stop, false, |_, _, offset, _, _| {
            assert_eq!(offset, 0);
            Ok(page(2, 2))
        })
        .unwrap();
        assert_eq!(partial.detail, full.detail);
        let failure = refresh_with(&store, &parent, &stop, false, |_, item, offset, _, _| {
            assert_eq!(offset, 1);
            assert!(item.is_some());
            Err(CatalogError::Temporary(Duration::from_secs(31)))
        });
        assert!(
            matches!(failure,Err(CatalogError::Temporary(delay)) if delay==Duration::from_secs(31))
        );
        drop(store);
        let store = Store::open(tmp.path()).unwrap();
        let cached = store.native_catalog_snapshot(&parent).unwrap().unwrap();
        assert!(cached.refresh_incomplete);
        assert_eq!(cached.next_offset, Some(1));
        assert_eq!(cached.detail, full.detail);
        let recovered = refresh_with(&store, &parent, &stop, false, |_, _, offset, _, _| {
            assert_eq!(offset, 1);
            Ok(page(3, 2))
        })
        .unwrap();
        assert_eq!(
            recovered
                .detail
                .related
                .iter()
                .map(|r| r.title.as_str())
                .collect::<Vec<_>>(),
            ["Group 2", "Group 3"]
        );
        assert!(!recovered.refresh_incomplete);
        stop.store(true, Ordering::Release);
        let cancelled = refresh_with(&store, &parent, &stop, false, |_, _, _, _, _| {
            panic!("cancelled call fetched data")
        });
        assert!(matches!(cancelled, Err(CatalogError::Cancelled)));
        assert!(matches!(
            refresh_artist_appearances(&store, &parent, &stop),
            Err(CatalogError::Cancelled)
        ));
    }
}
