use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use super::{CatalogError, CatalogHit, CatalogResult};

pub(crate) const DETAIL_LIMIT: usize = 512;
const MAX_REQUESTS: usize = 4;

pub(crate) struct Page {
    pub(crate) hits: Vec<CatalogHit>,
    pub(crate) received: usize,
    pub(crate) total: Option<u64>,
    pub(crate) more: Option<bool>,
}

pub(crate) fn read(
    stop: &AtomicBool,
    distinct: bool,
    requested: usize,
    mut fetch: impl FnMut(usize, usize) -> CatalogResult<Page>,
) -> CatalogResult<(Vec<CatalogHit>, bool)> {
    let start = Instant::now();
    let mut result = Vec::new();
    let mut offset = 0;
    let mut seen = HashSet::new();
    let mut partial = false;
    let mut previous_total = None;
    for page in 1..=MAX_REQUESTS {
        if stop.load(Ordering::Acquire) {
            return Err(CatalogError::Cancelled);
        }
        if page > 1 && start.elapsed() >= Duration::from_secs(8) {
            return Ok((result, true));
        }
        let block = match fetch(page, offset) {
            Ok(block) => block,
            Err(CatalogError::Cancelled) => return Err(CatalogError::Cancelled),
            Err(_) => return Ok((result, true)),
        };
        let before = result.len();
        for row in block.hits {
            if result.len() >= DETAIL_LIMIT {
                return Ok((result, true));
            }
            if !distinct || seen.insert(row.link.url.clone()) {
                result.push(row);
            }
        }
        partial |= result.len() - before != block.received
            || previous_total
                .zip(block.total)
                .is_some_and(|(old, current)| old != current);
        previous_total = block.total;
        offset = offset.saturating_add(block.received);
        if block.received > requested {
            return Ok((result, true));
        }
        if block.received == 0
            || block.more == Some(false)
            || block.total.is_some_and(|total| offset as u64 >= total)
        {
            partial |= block.total.is_some_and(|n| n != offset as u64) || block.more == Some(true);
            return Ok((result, partial));
        }
        if block.more.is_none() && block.total.is_none() {
            return Ok((result, true));
        }
    }
    Ok((result, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ObjectKind, PublicLink};

    #[test]
    fn nonempty_pages_advance_even_when_every_row_is_duplicate_or_filtered() {
        let stop = AtomicBool::new(false);
        let hit = |id: &str| {
            CatalogHit::new(
                PublicLink {
                    platform: "musicbrainz".into(),
                    kind: ObjectKind::Album,
                    url: format!("https://example.invalid/{id}"),
                    id: id.into(),
                },
                "EP".into(),
            )
        };
        let mut offsets = Vec::new();
        let (rows, partial) = read(&stop, true, 10, |page, offset| {
            offsets.push(offset);
            let (hits, received) = match page {
                1 => (vec![hit("first")], 1),
                2 => (vec![hit("first")], 1),
                3 => (vec![], 3),
                4 => (vec![hit("last")], 1),
                _ => unreachable!(),
            };
            Ok(Page {
                hits,
                received,
                total: Some(6),
                more: Some(page < 4),
            })
        })
        .unwrap();
        assert_eq!(offsets, [0, 1, 2, 5]);
        assert_eq!(
            rows.iter()
                .map(|row| row.link.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "last"]
        );
        assert!(partial);
    }

    #[test]
    fn short_pages_use_actual_offsets_and_late_failure_keeps_rows() {
        let stop = AtomicBool::new(false);
        for hard_failure in [false, true] {
            let mut offsets = Vec::new();
            let (rows, partial) = read(&stop, true, 100, |page, offset| {
                offsets.push(offset);
                if hard_failure && page == 2 {
                    return Err(CatalogError::Unavailable);
                }
                let id = page.to_string();
                let hit = CatalogHit::new(
                    PublicLink {
                        platform: "musicbrainz".into(),
                        kind: ObjectKind::Album,
                        url: format!("https://example.invalid/{id}"),
                        id,
                    },
                    "EP".into(),
                );
                Ok(Page {
                    hits: vec![hit],
                    received: 1,
                    total: Some(2),
                    more: None,
                })
            })
            .unwrap();
            assert_eq!(offsets, [0, 1]);
            assert_eq!(partial, hard_failure);
            assert_eq!(rows.len(), if hard_failure { 1 } else { 2 });
        }
        let (rows, partial) =
            read(&stop, true, 100, |_, _| Err(CatalogError::Unavailable)).unwrap();
        assert!(rows.is_empty() && partial);
        stop.store(true, Ordering::Release);
        assert!(matches!(
            read(&stop, true, 100, |_, _| unreachable!()),
            Err(CatalogError::Cancelled)
        ));
    }
}
