use serde_json::json;

use super::*;

fn release_uri(index: usize) -> String {
    format!("spotify:album:{index:022}")
}

fn page_with_preview() -> MusicPage {
    let artist = ObjectRef::native(PROVIDER, ObjectKind::Artist, "A".repeat(22)).unwrap();
    let mut page = MusicPage::new(artist, "Artist".into());
    page.releases.push(HomeItem {
        id: release_uri(99),
        title: "Retained preview".into(),
        subtitle: String::new(),
        url: None,
        artwork: None,
    });
    page
}

fn response(offset: usize, total: usize) -> Value {
    let edition = |index| {
        json!({
            "uri": release_uri(index), "name": "Release", "type": "ALBUM"
        })
    };
    let items: Vec<_> = (offset..total.min(offset + pathfinder::ARTIST_DISCOGRAPHY_PAGE_SIZE))
        .map(|index| {
            let mut releases = vec![edition(index)];
            if index == 4 {
                releases.push(edition(100));
            }
            json!({"releases": {"totalCount": releases.len(), "items": releases}})
        })
        .collect();
    json!({"artistUnion": {"__typename": "Artist", "id": "A".repeat(22), "discography": {
        "all": {"totalCount": total, "offset": offset, "items": items}
    }}})
}

#[tokio::test]
async fn spotify_discography_retains_partial_then_reaches_exact_terminal_set() {
    let mut page = page_with_preview();
    let before = page.clone();
    let mut requests = Vec::new();
    let rate_limited = ProviderError::new(
        ErrorKind::RateLimited {
            retry_at: std::time::Instant::now() + Duration::from_secs(30),
        },
        "fixture cooldown",
    );
    let result = extend_with(&mut page, 81, async |offset| {
        requests.push(offset);
        if offset == 20 {
            return Err(rate_limited.clone());
        }
        Ok(response(offset, 81))
    })
    .await;
    assert_eq!(result, Err(rate_limited));
    assert_eq!(requests, [0, 20]);
    assert_eq!(page.releases.len(), 22);
    assert!(!page.artist_details.as_ref().unwrap().releases_extended);
    assert!(!can_continue_artist_releases(&before, &page));

    let interrupted = serde_json::to_string(&page).unwrap();
    page = serde_json::from_str(&interrupted).unwrap();
    let before = page.clone();
    extend_with(&mut page, 81, async |offset| {
        requests.push(offset);
        Ok(response(offset, 81))
    })
    .await
    .unwrap();
    assert_eq!(requests, [0, 20, 20, 40, 60]);
    assert!(can_continue_artist_releases(&before, &page));
    assert_eq!(page.releases.len(), 82);

    extend_with(&mut page, 81, async |offset| {
        requests.push(offset);
        Ok(response(offset, 81))
    })
    .await
    .unwrap();
    assert_eq!(requests, [0, 20, 20, 40, 60, 80]);
    assert!(page.artist_details.as_ref().unwrap().releases_extended);
    assert!(!can_continue_artist_releases(&before, &page));
    let expected: BTreeSet<_> = (0..81).chain([100]).map(release_uri).collect();
    let loaded: BTreeSet<_> = page.releases.iter().map(|card| card.id.clone()).collect();
    assert_eq!(page.releases.len(), expected.len());
    assert_eq!(loaded, expected);
}

#[tokio::test]
async fn spotify_discography_rejects_overlaps_and_retries_only_the_incomplete_page() {
    let mut page = page_with_preview();
    let mut first = response(0, 41);
    first["artistUnion"]["discography"]["all"]["items"][0]["releases"]["totalCount"] = json!(2);
    let overview_total = overview_total(&page.reference, &first).unwrap();
    first["artistUnion"]["discography"]["all"]
        .as_object_mut()
        .unwrap()
        .remove("totalCount");
    apply_page(&mut page, overview_total, 0, &first).unwrap();
    let previous = page.clone();
    let mut repeated = first.clone();
    repeated["artistUnion"]["discography"]["all"]["offset"] = json!(20);
    assert!(apply_page(&mut page, overview_total, 20, &repeated).is_err());
    let mut overlapping = response(20, 41);
    overlapping["artistUnion"]["discography"]["all"]["items"][0]["releases"] = json!({
        "items": [
            {"uri": release_uri(20), "name": "Release"},
            {"uri": release_uri(100), "name": "Already in another group"}
        ]
    });
    assert!(apply_page(&mut page, overview_total, 20, &overlapping).is_err());
    let mut malformed = response(20, 41);
    malformed["artistUnion"]["discography"]["all"]["items"][0]["releases"]["items"][0]["uri"] =
        json!("invalid");
    assert!(apply_page(&mut page, overview_total, 20, &malformed).is_err());
    assert!(apply_page(&mut page, overview_total, 20, &response(20, 42)).is_err());
    assert_eq!(page, previous);
    apply_page(&mut page, overview_total, 20, &response(20, 41)).unwrap();
    apply_page(&mut page, overview_total, 40, &response(40, 41)).unwrap();
    assert!(!page.artist_details.as_ref().unwrap().releases_extended);
    assert!(page.releases.iter().any(|card| card.id == release_uri(99)));
    let mut calls = Vec::new();
    extend_with(&mut page, overview_total, async |offset| {
        calls.push(offset);
        Ok(first.clone())
    })
    .await
    .unwrap();
    assert_eq!(calls, [0]);
    assert!(!page.artist_details.as_ref().unwrap().releases_extended);
    for total in [None, Some(1)] {
        let mut incomplete = response(0, 41);
        let editions = &mut incomplete["artistUnion"]["discography"]["all"]["items"][0]["releases"];
        if let Some(total) = total {
            editions["totalCount"] = json!(total);
        } else {
            editions.as_object_mut().unwrap().remove("totalCount");
        }
        extend_with(&mut page, overview_total, async |offset| {
            calls.push(offset);
            Ok(incomplete.clone())
        })
        .await
        .unwrap();
        assert!(!page.artist_details.as_ref().unwrap().releases_extended);
        assert!(page.releases.iter().any(|card| card.id == release_uri(99)));
    }
    let mut recovered = response(0, 41);
    recovered["artistUnion"]["discography"]["all"]["items"][0]["releases"] = json!({
        "totalCount": 2,
        "items": [
            {"uri": release_uri(0), "name": "Release"},
            {"uri": release_uri(101), "name": "Recovered edition"}
        ]
    });
    extend_with(&mut page, overview_total, async |offset| {
        calls.push(offset);
        Ok(recovered.clone())
    })
    .await
    .unwrap();
    assert_eq!(calls, [0, 0, 0, 0]);
    assert!(page.artist_details.as_ref().unwrap().releases_extended);
    assert!(!page.releases.iter().any(|card| card.id == release_uri(99)));
    assert!(page.releases.iter().any(|card| card.id == release_uri(101)));
}
