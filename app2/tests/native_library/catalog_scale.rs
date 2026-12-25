use std::time::{Duration, Instant};

use crate::{
    model::{ObjectKind, PublicLink, SearchQuery},
    music::independent::CatalogHit,
    storage::Store,
};

#[test]
#[ignore = "25k persisted MusicBrainz-like metadata records; no network"]
fn catalog_search_after_restart() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    for start in (0..25_000).step_by(100) {
        let batch: Vec<_> = (start..start + 100)
            .map(|i| {
                let id = format!("10000000-0000-4000-8000-{i:012x}");
                let link = PublicLink {
                    platform: "musicbrainz".into(),
                    kind: ObjectKind::Album,
                    url: format!("https://musicbrainz.org/release/{id}"),
                    id,
                };
                let mut hit = CatalogHit::new(link, format!("Fixture release {i:05}"));
                hit.artists = vec![format!("Ensemble {:03}", i % 127)];
                hit
            })
            .collect();
        store.cache_native_hits(&batch, start as i64).unwrap();
    }
    drop(store);
    let store = Store::open(temp.path()).unwrap();
    let queries = [
        ("release 24998", 1),
        ("Ensemble 019", 30),
        ("release", 30),
        ("absent", 0),
    ];
    let mut samples = Vec::new();
    for i in 0..100 {
        let (q, expected) = queries[i % queries.len()];
        let start = Instant::now();
        let hits = store
            .native_catalog_search(&SearchQuery::parse(q).unwrap(), ObjectKind::Album, 30)
            .unwrap();
        samples.push(start.elapsed());
        assert_eq!(hits.len(), expected, "{q}");
    }
    samples.sort_unstable();
    eprintln!(
        "NATIVE_QA {}",
        serde_json::json!({"stage":"cached_native_catalog_search","records":25000,"queries":samples.len(),
        "p95_us":samples[94].as_micros() as u64, "sorted_samples_us":samples.iter().map(|d| d.as_micros() as u64).collect::<Vec<_>>()})
    );
    assert!(
        samples[94] < Duration::from_millis(300),
        "native catalog storage p95: {:?}",
        samples[94]
    );
}
