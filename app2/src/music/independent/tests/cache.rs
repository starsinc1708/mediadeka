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

#[test]
fn cancelled_and_oversized_results_never_become_warm_snapshots() {
    let source = CatalogSource::ITunes;
    let stop = AtomicBool::new(false);
    let cancel_key = || Operation::Search(ObjectKind::Album, "cancelled guest snapshot".into());
    let result = perform(source, "US", cancel_key(), &stop, || {
        stop.store(true, Ordering::Release);
        Ok(Payload::Search(Vec::new()))
    });
    assert!(matches!(result, Err(CatalogError::Cancelled)));

    stop.store(false, Ordering::Release);
    let parsed =
        |id| crate::model::public_link(&format!("https://music.apple.com/us/album/{id}")).unwrap();
    let result = perform(source, "US", cancel_key(), &stop, || {
        Ok(Payload::Search(vec![CatalogHit::new(
            parsed(85),
            "Replacement".into(),
        )]))
    })
    .unwrap();
    assert!(matches!(result, Payload::Search(hits) if hits.len() == 1 && hits[0].link.id == "85"));

    let oversize_key = || Operation::Search(ObjectKind::Album, "oversized guest snapshot".into());
    let calls = Cell::new(0);
    for _ in 0..2 {
        let data = perform(source, "US", oversize_key(), &stop, || {
            calls.set(calls.get() + 1);
            let mut rows = Vec::new();
            for id in 86..90 {
                let mut hit = CatalogHit::new(parsed(id), "Synthetic release".into());
                hit.tracklist = vec!["a".repeat(900); 80];
                rows.push(hit);
            }
            Ok(Payload::Search(rows))
        })
        .unwrap();
        assert!(matches!(data, Payload::Search(hits) if hits.len() == 4));
    }
    assert_eq!(calls.get(), 2);
}

#[test]
fn persisted_edition_is_not_cut_back_to_the_network_preview_limit() {
    let id = "00000000-0000-4000-8000-000000000057";
    let link = PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Album,
        id: id.into(),
        url: format!("https://musicbrainz.org/release/{id}"),
    };
    let mut album = CatalogHit::new(link.clone(), "Box set".into());
    let mut related = Vec::new();
    for n in 1..=513 {
        let id = format!("00000000-0000-4000-8000-{n:012x}");
        let mut track = CatalogHit::new(
            PublicLink {
                platform: "musicbrainz".into(),
                kind: ObjectKind::Track,
                url: format!("https://musicbrainz.org/recording/{id}"),
                id,
            },
            format!("Track {n}"),
        );
        track.disc_track = Some((1, n));
        album.tracklist.push(track.title.clone());
        related.push(track)
    }
    let raw = CatalogDetail {
        item: album,
        related,
        partial: false,
    };
    let bounded = clean_detail(
        raw.clone(),
        CatalogSource::MusicBrainz,
        &link,
        super::super::pages::DETAIL_LIMIT,
    )
    .unwrap();
    assert!(bounded.partial);
    let whole = clean_detail(
        raw,
        CatalogSource::MusicBrainz,
        &link,
        crate::storage::native_catalog::MAX_ITEMS + 64,
    )
    .unwrap();
    assert!(!whole.partial);
    assert_eq!(
        (whole.item.tracklist.len(), whole.related.len()),
        (513, 513)
    );
}
