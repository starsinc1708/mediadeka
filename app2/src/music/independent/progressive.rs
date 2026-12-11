use std::{
    array,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use super::{
    CatalogError, CatalogHit, CatalogResult, CatalogSearch, CatalogSource, SearchQuery, rank,
};

pub(super) const CANCEL_POLL: Duration = Duration::from_millis(40);
type Rows = Vec<(usize, CatalogHit)>;
const LANES: usize = CatalogSource::ALL.len();

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) fn progressive_with(
    terms: &SearchQuery,
    stop: &AtomicBool,
    budget: Duration,
    load: impl Fn(CatalogSource, &AtomicBool) -> CatalogResult<Vec<CatalogHit>> + Send + Sync + 'static,
    mut prepare: impl FnMut(&mut [(usize, CatalogHit)]),
    mut publish: impl FnMut(CatalogSearch),
) {
    if stop.load(Ordering::Acquire) {
        return;
    }
    let deadline = Instant::now() + budget;
    let cancel = CancelOnDrop(Arc::new(AtomicBool::new(false)));
    let load = Arc::new(load);
    let (tx, rx) = mpsc::sync_channel(LANES);
    for (index, source) in CatalogSource::ALL.into_iter().enumerate() {
        let cancelled = cancel.0.clone();
        let load = Arc::clone(&load);
        let done = tx.clone();
        let thread = thread::Builder::new().name(format!("catalog-{}", source.name()));
        if thread
            .spawn(move || {
                let batch = if cancelled.load(Ordering::Acquire) {
                    Err(CatalogError::Cancelled)
                } else if Instant::now() >= deadline {
                    Err(CatalogError::Temporary(Duration::from_secs(1)))
                } else {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        load(source, &cancelled)
                    }))
                    .unwrap_or(Err(CatalogError::Unavailable))
                };
                let _ = done.send((index, batch));
            })
            .is_err()
        {
            let _ = tx.send((index, Err(CatalogError::Unavailable)));
        }
    }
    drop(tx);
    let mut lanes: [Option<CatalogResult<Rows>>; LANES] = array::from_fn(|_| None);
    let mut ranking = Vec::new();
    while lanes.iter().any(Option::is_none) && !stop.load(Ordering::Acquire) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            cancel.0.store(true, Ordering::Release);
            for lane in &mut lanes {
                lane.get_or_insert_with(|| Err(CatalogError::Temporary(Duration::from_secs(1))));
            }
        } else {
            let (index, result) = match rx.recv_timeout(remaining.min(CANCEL_POLL)) {
                Ok(batch) => batch,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if stop.load(Ordering::Acquire) {
                return;
            }
            let rows = result.map(|found| {
                let mut rows: Rows = found.into_iter().enumerate().collect();
                if !rows.is_empty() {
                    prepare(&mut rows);
                }
                rows
            });
            let has_hits = rows.as_ref().is_ok_and(|rows| !rows.is_empty());
            lanes[index] = Some(rows);
            if has_hits {
                let all = lanes
                    .iter()
                    .flatten()
                    .filter_map(|batch| batch.as_ref().ok())
                    .flatten()
                    .cloned()
                    .collect();
                ranking = rank::aggregate(all, terms);
            }
        }
        if !stop.load(Ordering::Acquire) {
            let failures = lanes
                .iter()
                .zip(CatalogSource::ALL)
                .filter_map(|(lane, source)| match lane {
                    Some(Err(CatalogError::Cancelled)) => None,
                    Some(Err(error)) => Some((source, error.clone())),
                    _ => None,
                })
                .collect();
            publish(CatalogSearch {
                hits: ranking.clone(),
                failures,
            });
        }
    }
}
