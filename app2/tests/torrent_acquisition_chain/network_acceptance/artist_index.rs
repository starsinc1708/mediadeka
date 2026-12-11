use std::{collections::BTreeMap, sync::mpsc::channel};

use super::*;
use crate::acquisition::sources::save_torznab_index;
use crate::acquisition::{install_catalog, preview, revoke_catalog};

const ARTIST: &str = "Северный Тон";
const INDEX: &str = "https://fixture.example/torznab/api";

fn install_releases(profile: &std::path::Path, body: &[u8]) -> (String, Vec<String>) {
    let source = tempfile::tempdir().unwrap();
    let pkg: Value = serde_json::from_slice(body).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&STANDARD.decode(pkg["manifest"].as_str().unwrap()).unwrap())
            .unwrap();
    let mut hashes = Vec::new();
    for (entry, album) in manifest["entries"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(["Первый свет", "Второй свет"])
    {
        entry["artist"] = json!(ARTIST);
        entry["album"] = json!(album);
        entry["title"] = json!(album);
        hashes.push(entry["info_hash"].as_str().unwrap().to_owned());
    }
    for (name, data) in pkg["metainfo"].as_object().unwrap() {
        fs::write(
            source.path().join(name),
            STANDARD.decode(data.as_str().unwrap()).unwrap(),
        )
        .unwrap();
    }
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let path = source.path().join("source.json");
    fs::write(&path, &bytes).unwrap();
    let pin = format!("{:x}", Sha256::digest(&bytes));
    assert_eq!(
        install_catalog(profile, &preview(&path).unwrap(), &pin)
            .unwrap()
            .pin,
        pin
    );
    (pin, hashes)
}

fn rss(hashes: &[String]) -> Vec<u8> {
    let mut rss = String::from(
        r#"<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>"#,
    );
    for hash in hashes
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("ffffffffffffffffffffffffffffffffffffffff"))
    {
        rss.push_str(&format!(r#"<item><title>Северный Тон — непроверенное описание трекера</title><torznab:attr name="infohash" value="{hash}"/><torznab:attr name="seeders" value="5"/></item>"#));
    }
    rss.push_str("</channel></rss>");
    rss.into_bytes()
}

#[test]
fn artist_search_sends_cyrillic_to_index_and_only_offers_currently_granted_releases() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let stand = ReleaseFixture::new();
    let (pin, hashes) = install_releases(path, &stand.body);
    let query = TorrentSearchQuery {
        artist: Some(ARTIST.to_owned()),
        ..Default::default()
    };
    let (tx, rx) = channel();
    let bytes = rss(&hashes);
    let server = CatalogServer::start_script(vec![Response::Rss {
        bytes,
        request_target: tx,
    }]);
    let endpoint = save_torznab_index(path, INDEX).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let stop = AtomicBool::new(false);
    let other_profile = tempfile::tempdir().unwrap();
    assert!(
        client
            .search_torznab(
                other_profile.path(),
                &query,
                std::slice::from_ref(&endpoint),
                &stop
            )
            .is_err()
    );
    assert_eq!(server.requests(), 0);
    let results = client
        .search_torznab(path, &query, std::slice::from_ref(&endpoint), &stop)
        .unwrap();
    server.finish();
    let target = rx.try_recv().unwrap();
    let url = url::Url::parse(&format!("https://fixture.example{target}")).unwrap();
    assert_eq!(url.path(), "/torznab/api");
    let params: BTreeMap<_, _> = url.query_pairs().collect();
    assert_eq!(params.len(), 4);
    assert_eq!(params["t"], "music");
    assert_eq!(params["cat"], "3000");
    assert_eq!(params["q"], ARTIST);
    assert_eq!(params["limit"], "64");
    assert!(results.failures.is_empty());
    assert_eq!(results.hits.len(), 2);
    let albums = results
        .hits
        .iter()
        .map(|hit| {
            assert_eq!(hit.endpoint, INDEX);
            assert!(hashes.contains(&hit.info_hash));
            assert_eq!(hit.seeders, Some(5));
            assert_eq!(hit.authorized.catalog_pin, pin);
            let release = release_picker(path, &hit.authorized).unwrap();
            assert_eq!(release.artist, ARTIST);
            assert!(accept_search_hit(path, &hit.authorized, &[0], false).is_err());
            release.album.unwrap()
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        albums,
        ["Первый свет", "Второй свет"].map(String::from).into()
    );
    revoke_catalog(path, &pin).unwrap();
    assert!(
        results
            .hits
            .iter()
            .all(|hit| release_picker(path, &hit.authorized).is_err())
    );
    assert!(!path.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();
}
