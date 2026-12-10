use super::*;
use std::cell::Cell;

#[test]
fn warm_guest_search_reuses_hits_but_not_across_storefronts_or_failures() {
    let stop = AtomicBool::new(false);
    let calls = Cell::new(0);
    let key = || Operation::Search(ObjectKind::Artist, "Овсянкин guest cache regression".into());
    let run = |region: &str, fail: bool| {
        perform(CatalogSource::ITunes, region, key(), &stop, || {
            calls.set(calls.get() + 1);
            if fail {
                return Err(CatalogError::Unavailable);
            }
            let hit = CatalogHit::new(
                crate::model::public_link(&format!("https://music.apple.com/{region}/artist/84"))
                    .unwrap(),
                "Овсянкин".into(),
            );
            Ok(Payload::Search(vec![hit]))
        })
    };
    assert!(matches!(run("us", true), Err(CatalogError::Unavailable)));
    for (region, count) in [("us", 2), ("us", 2), ("gb", 3), ("gb", 3)] {
        let Payload::Search(hits) = run(region, false).unwrap() else {
            panic!("not a search snapshot")
        };
        assert_eq!(hits.len(), 1);
        assert!(hits[0].link.url.contains(&format!("/{region}/")));
        assert_eq!(hits[0].title, "Овсянкин");
        assert_eq!(calls.get(), count);
    }
    stop.store(true, Ordering::Release);
    assert!(matches!(run("us", false), Err(CatalogError::Cancelled)));
    assert_eq!(calls.get(), 3);
}
