use super::*;
use serde_json::json;

#[test]
fn separate_namespaces_and_reject_mismatched_target() {
    let mut release = Entity::Release.link(2);
    assert_ne!(release, Entity::Master.link(2));
    assert!(matches!(
        Entity::identify(&release),
        Some((Entity::Release, 2))
    ));
    release.url = String::from("https://www.discogs.com/master/2");
    assert!(Entity::identify(&release).is_none());
    assert!(Entity::identify(&Entity::Artist.link(0)).is_none());
}

#[test]
fn typed_editions_preserve_names_and_use_only_valid_barcodes() {
    let mut row = json!({"id":29,"type":"release","title":"Echo (2) - A - B","format":["Vinyl","12\""],"country":"FR","year":"1993","barcode":["012345678905"],"cover_image":"https://images.invalid/restricted","resource_url":"https://not-discogs.invalid"});
    let hit = rows::search(&row, Entity::Release).unwrap();
    assert_eq!(hit.title, "A - B");
    assert_eq!(hit.artists, ["Echo (2)"]);
    assert_eq!(hit.year, Some(1993));
    assert_eq!(hit.edition.as_deref(), Some("FR · Vinyl · 12\""));
    assert_eq!(hit.release_kind, None);
    row["format"] = json!(["EP", "Vinyl"]);
    assert_eq!(
        rows::search(&row, Entity::Release).unwrap().release_kind,
        Some(crate::model::ReleaseKind::Ep)
    );
    row["formats"] = json!([{"name":"CD","descriptions":["Album"]}]);
    assert_eq!(
        rows::search(&row, Entity::Release).unwrap().release_kind,
        None
    );
    assert_eq!(hit.identities.len(), 1);
    assert_eq!(hit.link, Entity::Release.link(29));
    assert!(hit.artwork.is_none());
    assert!(rows::search(&row, Entity::Artist).is_none());
    row["barcode"] = json!(["012345678905", "4006381333931"]);
    assert!(
        rows::search(&row, Entity::Release)
            .unwrap()
            .identities
            .is_empty()
    );
    row["barcode"] = json!(["012345678906"]);
    assert!(
        rows::search(&row, Entity::Release)
            .unwrap()
            .identities
            .is_empty()
    );
}

#[test]
fn album_detail_parses_actual_tracks_without_recording_ids() {
    let row = json!({"id":99,"title":"Trial","year":1981,"formats":[{"name":"Vinyl","descriptions":["LP","Album"]}],"tracklist":[{"type_":"heading","title":"Side A"},{"type_":"track","position":"A1","title":"First"},{"type_":"index","title":"Suite","sub_tracks":[{"type_":"track","position":"B1","title":"Part I"}]}]});
    let hit = rows::detail(&row, Entity::Release, 99).unwrap();
    assert_eq!(hit.tracklist, ["A1  First", "B1  Part I"]);
    assert_eq!(hit.release_kind, Some(crate::model::ReleaseKind::Album));
    assert_eq!(hit.edition.as_deref(), Some("Vinyl · LP · Album"));
    assert!(rows::detail(&row, Entity::Release, 1).is_none());
    assert!(
        rows::relation(
            &json!({"id":3,"type":"artist","title":"Wrong entity"}),
            Entity::Artist
        )
        .is_none()
    );
    let version = rows::relation(
        &json!({"id":99,"title":"Trial","format":"CD","released":"2004-10-10"}),
        Entity::Master,
    )
    .unwrap();
    assert_eq!(version.year, Some(2004));
    assert_eq!(version.link, Entity::Release.link(99));
    assert!(
        search(ObjectKind::Track, "Trial", "US", &AtomicBool::new(false))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn no_network_for_wrong_origin_unsupported_queries_or_cancelled_search() {
    let foreign = Url::parse("https://discogs.com.invalid/database/search").unwrap();
    let stop = AtomicBool::new(false);
    assert!(matches!(
        client::json(&foreign, "fixture", &stop),
        Err(CatalogError::Unavailable)
    ));
    let userinfo = Url::parse("https://wrong@api.discogs.com/database/search").unwrap();
    assert!(matches!(
        client::json(&userinfo, "fixture", &stop),
        Err(CatalogError::Unavailable)
    ));
    assert!(
        search(ObjectKind::Album, "", "US", &stop)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        search(ObjectKind::Artist, "Artist", "US", &AtomicBool::new(true)),
        Err(CatalogError::Cancelled)
    ));
}

#[test]
fn discogs_detail_requires_a_credential_before_any_request() {
    let stop = AtomicBool::new(false);
    for entity in [Entity::Artist, Entity::Master, Entity::Release] {
        let link = entity.link(7);
        let got = detail_with(
            &link,
            &stop,
            || Err(CatalogError::CredentialRequired),
            |_, _, _| panic!("anonymous detail reached transport"),
        );
        assert!(matches!(got, Err(CatalogError::CredentialRequired)));
        assert!(link.url.starts_with("https://www.discogs.com/"));
    }

    let cancelled = AtomicBool::new(true);
    assert!(matches!(
        detail_with(
            &Entity::Artist.link(7),
            &cancelled,
            || panic!("cancelled detail read credential"),
            |_, _, _| panic!("cancelled detail reached transport"),
        ),
        Err(CatalogError::Cancelled)
    ));

    assert!(matches!(
        client::json(
            &Url::parse("https://api.discogs.com/artists/7").unwrap(),
            "",
            &stop,
        ),
        Err(CatalogError::CredentialRequired)
    ));
}

#[test]
fn discogs_artist_detail_uses_the_same_credential_for_followup_pages() {
    let stop = AtomicBool::new(false);
    let mut calls = Vec::new();
    let result = detail_with(
        &Entity::Artist.link(7),
        &stop,
        || Ok("fixture-test-token".into()),
        |url, token, request_stop| {
            assert!(std::ptr::eq(request_stop, &stop));
            assert_eq!(token, "fixture-test-token");
            calls.push(url.path().to_owned());
            match calls.len() {
                1 => {
                    assert_eq!(url.path(), "/artists/7");
                    Ok(json!({"id":7,"name":"Fixture Artist"}))
                }
                2 => {
                    assert_eq!(url.path(), "/artists/7/releases");
                    Ok(
                        json!({"pagination":{"page":1,"pages":1,"items":1},"releases":[
                            {"id":22,"type":"release","title":"Fixture Release"}
                        ]}),
                    )
                }
                _ => panic!("unexpected Discogs request"),
            }
        },
    )
    .unwrap();
    assert_eq!(calls, ["/artists/7", "/artists/7/releases"]);
    assert_eq!(result.related.len(), 1);
    assert_eq!(result.related[0].link, Entity::Release.link(22));
}
