use super::*;
use std::sync::{Arc, Mutex, mpsc};

fn mb_artist(id: &str, title: &str) -> CatalogHit {
    CatalogHit::new(
        PublicLink {
            platform: "musicbrainz".into(),
            kind: ObjectKind::Artist,
            id: id.into(),
            url: format!("https://musicbrainz.org/artist/{id}"),
        },
        title.into(),
    )
}

#[test]
fn guest_receives_fast_russian_hit_before_slow_source_with_namesake_and_partial_failure() {
    let title = "Овсянкин";
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let query = SearchQuery::parse(title).unwrap();
    let stop = AtomicBool::new(false);
    let mut snapshots = Vec::new();
    let mut release = Some(release);
    progressive_with(
        CatalogSource::active(false),
        &query,
        &stop,
        Duration::from_secs(5),
        move |source, _| match source {
            CatalogSource::ITunes => Ok(vec![artist("81", title)]),
            CatalogSource::MusicBrainz => {
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .map_err(|_| CatalogError::Unavailable)?;
                Ok(vec![mb_artist(
                    "6044f3d9-11b7-460c-b68d-5e37746fa2ab",
                    title,
                )])
            }
            CatalogSource::Discogs => Err(CatalogError::CredentialRequired),
            CatalogSource::Deezer => Ok(Vec::new()),
            CatalogSource::Lidarr => unreachable!(),
        },
        |_| {},
        |snapshot| {
            if snapshot.hits.iter().any(|h| h.link.id == "81")
                && let Some(sender) = release.take()
            {
                assert_eq!(snapshot.hits.len(), 1);
                sender.send(()).unwrap();
            }
            snapshots.push(snapshot);
        },
    );
    let last = snapshots.last().unwrap();
    assert!(release.is_none());
    assert_eq!(last.hits.len(), 2);
    assert!(last.hits.iter().all(|h| h.title == title));
    assert_eq!(
        last.failures,
        [(CatalogSource::Discogs, CatalogError::CredentialRequired)]
    );
    let first_fast = snapshots
        .iter()
        .position(|s| s.hits.iter().any(|h| h.link.id == "81"))
        .unwrap();
    assert!(
        snapshots[first_fast..]
            .iter()
            .all(|s| s.hits.iter().any(|h| h.link.id == "81"))
    );
}

#[test]
fn route_cancel_after_fast_english_hit_does_not_publish_late_results_or_errors() {
    let stop = Arc::new(AtomicBool::new(false));
    let (gate, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let query = SearchQuery::parse("Songs: Ohia").unwrap();
    let mut seen = 0;
    let mut post_cancel = false;
    progressive_with(
        CatalogSource::active(false),
        &query,
        &stop,
        Duration::from_secs(5),
        move |source, _| match source {
            CatalogSource::ITunes => Ok(vec![artist("82", "Songs: Ohia")]),
            CatalogSource::MusicBrainz => {
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .map_err(|_| CatalogError::Unavailable)?;
                Err(CatalogError::Unavailable)
            }
            _ => Ok(Vec::new()),
        },
        |_| {},
        |snapshot| {
            if stop.load(Ordering::Acquire) {
                post_cancel = true;
            } else if !snapshot.hits.is_empty() {
                seen += 1;
                stop.store(true, Ordering::Release);
                let _ = gate.send(());
            }
        },
    );
    assert_eq!(seen, 1);
    assert!(!post_cancel);
}

#[test]
fn expired_source_is_reported_as_temporary_without_losing_fast_hits() {
    let wait = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let hold = Arc::clone(&wait);
    let stop = AtomicBool::new(false);
    let mut last = CatalogSearch::default();
    progressive_with(
        CatalogSource::active(false),
        &SearchQuery::parse("Rare test artist").unwrap(),
        &stop,
        Duration::from_secs(1),
        move |source, _| match source {
            CatalogSource::MusicBrainz => {
                let (lock, cond) = &*hold;
                let (released, _) = cond
                    .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(3), |ready| {
                        !*ready
                    })
                    .unwrap();
                if *released {
                    Ok(Vec::new())
                } else {
                    Err(CatalogError::Unavailable)
                }
            }
            CatalogSource::ITunes => Ok(vec![artist("83", "Rare test artist")]),
            _ => Ok(Vec::new()),
        },
        |_| {},
        |snapshot| last = snapshot,
    );
    let (lock, cond) = &*wait;
    *lock.lock().unwrap() = true;
    cond.notify_all();
    assert_eq!(last.hits.len(), 1);
    assert_eq!(last.hits[0].link.id, "83");
    assert!(matches!(
        last.failures.as_slice(),
        [(CatalogSource::MusicBrainz, CatalogError::Temporary(_))]
    ));
}

#[test]
fn cross_catalog_snapshots_keep_stable_size_bound_and_unique_rows() {
    let stop = AtomicBool::new(false);
    let mut snapshots = Vec::new();
    progressive_with(
        CatalogSource::active(false),
        &SearchQuery::parse("Fixture artist").unwrap(),
        &stop,
        Duration::from_secs(5),
        |source, _| {
            let lane = (source as usize) + 1;
            Ok((0..30)
                .map(|row| artist(&(lane * 100 + row).to_string(), "Fixture artist"))
                .collect())
        },
        |_| {},
        |snapshot| snapshots.push(snapshot),
    );

    assert!(!snapshots.is_empty());
    assert!(snapshots.len() <= CatalogSource::PUBLIC.len());
    assert_eq!(snapshots.last().unwrap().hits.len(), 80);
    for snapshot in &snapshots {
        assert!(snapshot.hits.len() <= 80);
        assert!(snapshot.failures.is_empty());
        let keys: std::collections::BTreeSet<_> =
            snapshot.hits.iter().map(|hit| &hit.link.id).collect();
        assert_eq!(keys.len(), snapshot.hits.len());
    }
}

#[test]
fn configured_lidarr_is_optional_and_only_augments_public_identities() {
    const ID: &str = "6044f3d9-11b7-460c-b68d-5e37746fa2ab";
    const NAMESAKE: &str = "cef3739f-173f-429e-af69-44ec1ecd3a13";
    assert!(!CatalogSource::active(false).contains(&CatalogSource::Lidarr));
    for unavailable in [false, true] {
        let mut last = CatalogSearch::default();
        progressive_with(
            CatalogSource::active(true),
            &SearchQuery::parse("Fixture artist").unwrap(),
            &AtomicBool::new(false),
            Duration::from_secs(5),
            move |source, _| match source {
                CatalogSource::MusicBrainz => Ok(vec![mb_artist(ID, "Fixture artist")]),
                CatalogSource::Lidarr if unavailable => Err(CatalogError::Unavailable),
                CatalogSource::Lidarr => Ok([NAMESAKE, ID]
                    .map(|id| {
                        let mut row = mb_artist(id, "Fixture artist");
                        row.via_lidarr = true;
                        row
                    })
                    .to_vec()),
                _ => Ok(Vec::new()),
            },
            |_| {},
            |batch| last = batch,
        );
        assert_eq!(last.hits[0].link.id, ID);
        if unavailable {
            assert_eq!(last.hits.len(), 1);
            assert!(!last.hits[0].via_lidarr);
            assert_eq!(
                last.failures,
                [(CatalogSource::Lidarr, CatalogError::Unavailable)]
            );
        } else {
            assert_eq!(last.hits.len(), 2);
            assert_eq!(last.hits[1].link.id, NAMESAKE);
            assert!(last.hits.iter().all(|hit| hit.via_lidarr));
            assert!(last.failures.is_empty());
        }
    }
}

#[test]
fn managed_fallback_marks_lane_partial_without_a_duplicate_public_row() {
    const ID: &str = "6044f3d9-11b7-460c-b68d-5e37746fa2ab";
    let mut last = CatalogSearch::default();
    progressive_with(
        CatalogSource::active(true),
        &SearchQuery::parse("Fixture artist").unwrap(),
        &AtomicBool::new(false),
        Duration::from_secs(5),
        |source, _| match source {
            CatalogSource::MusicBrainz => Ok(vec![mb_artist(ID, "Fixture artist")]),
            CatalogSource::Lidarr => {
                let mut hit = mb_artist(ID, "Fixture artist");
                hit.via_lidarr = true;
                hit.lidarr_managed = true;
                Ok(vec![hit])
            }
            _ => Ok(Vec::new()),
        },
        |_| {},
        |batch| last = batch,
    );
    assert_eq!(last.hits.len(), 1);
    assert!(last.hits[0].lidarr_managed);
    assert_eq!(
        last.failures,
        [(CatalogSource::Lidarr, CatalogError::Unavailable)]
    );
}
