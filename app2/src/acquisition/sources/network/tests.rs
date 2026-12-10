use super::*;

#[test]
fn accepts_only_an_exact_public_https_endpoint_shape() {
    let good = NetworkCatalogEndpoint::parse("https://catalog.example/approved.json").unwrap();
    assert_eq!(good.as_str(), "https://catalog.example/approved.json");
    for url in [
        "http://catalog.example/approved.json",
        "https://person@catalog.example/",
        "https://person:token@catalog.example/",
        "https://catalog.example/?token=hidden",
        "https://catalog.example/#anchor",
        "https://catalog.example:444/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://192.168.0.1/",
        "https://localhost/",
        "https://test.internal/",
    ] {
        assert!(NetworkCatalogEndpoint::parse(url).is_err(), "{url}");
    }
}

#[test]
fn network_discovery_does_not_fetch_with_a_cancelled_or_empty_query() {
    let endpoint = NetworkCatalogEndpoint::parse("https://catalog.example/catalog.json").unwrap();
    let stopper = AtomicBool::new(true);
    let query = TorrentSearchQuery {
        track: Some("Approved track".into()),
        ..Default::default()
    };
    assert_eq!(
        search_with(
            &http::Client::new(),
            &query,
            std::slice::from_ref(&endpoint),
            &stopper
        ),
        Err(CANCELLED.into())
    );
    stopper.store(false, Ordering::Release);
    assert_eq!(
        search_with(
            &http::Client::new(),
            &TorrentSearchQuery::default(),
            &[endpoint],
            &stopper,
        ),
        Ok(NetworkSearchResults::default())
    );
}
