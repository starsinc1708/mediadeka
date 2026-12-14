use super::*;

#[cfg(windows)]
mod live;

#[test]
fn spotify_track_search_exposes_a_playable_row() {
    let entry = serde_json::json!({"item": {"data": {
        "uri": "spotify:track:0000000000000000000001",
        "name": "Song",
        "artists": {"items": [
            {"profile": {"name": "Artist"}, "uri": "spotify:artist:0000000000000000000002"}
        ]},
        "albumOfTrack": {
            "name": "Album",
            "uri": "spotify:album:0000000000000000000003",
            "coverArt": {"sources": []}
        },
        "duration": {"totalMilliseconds": 123000},
        "contentRating": {"label": "EXPLICIT"}
    }}});
    let page = search_entry(&entry, ObjectKind::Track).expect("track search page");
    assert_eq!(
        page.content_version,
        Some(crate::model::ContentVersion::Explicit)
    );
    assert_eq!(page.tracks.len(), 1);
    let track = &page.tracks[0];
    assert_eq!(track.id, "0000000000000000000001");
    assert_eq!(track.title, "Song");
    assert_eq!(track.artists, ["Artist"]);
    assert_eq!(track.duration, Some(123));
    assert!(matches!(
        &track.media,
        Some(Media::Provider { provider: PROVIDER, id })
            if id == "0000000000000000000001"
    ));
}

#[test]
fn spotify_metadata_miss_keeps_the_known_recording_id() {
    let id = catalog_gid(&[1; 16]).unwrap();
    let row = playlist::unavailable_recording(&format!("spotify:track:{id}"));
    assert_eq!(row.id, id);
    assert!(row.media.is_none());
}

#[test]
fn spotify_pathfinder_counters_follow_exact_track_ids_and_keep_zero() {
    const FIRST: &str = "0000000000000000000001";
    const SECOND: &str = "0000000000000000000002";
    const MISSING: &str = "0000000000000000000003";
    const MALFORMED: &str = "0000000000000000000004";
    const OTHER: &str = "0000000000000000000005";
    let row = |id: &str| format!("spotify:track:{id}");
    let items = serde_json::json!([
        {"track":{"uri":row(FIRST), "playcount":"0"}},
        {"track":{"uri":row(SECOND), "playcount":"2800000000"}},
        {"track":{"uri":row(MISSING), "popularity":98}},
        {"track":{"uri":row(MALFORMED), "playcount":"unknown"}},
        {"track":{"uri":row(OTHER), "playcount":400}},
        {"track":{"uri":"spotify:album:0000000000000000000003", "playcount":8}}
    ]);
    let release = ObjectRef::native(PROVIDER, ObjectKind::Album, FIRST.to_owned()).unwrap();
    let mut page = MusicPage::new(release, "Release".into());
    page.tracks = [FIRST, SECOND, MISSING, MALFORMED]
        .into_iter()
        .map(|id| playlist::unavailable_recording(&row(id)))
        .collect();
    set_track_play_counts(&mut page, track_play_counts(&items));
    assert_eq!(
        page.track_play_counts,
        BTreeMap::from([(FIRST.to_owned(), 0), (SECOND.to_owned(), 2_800_000_000)])
    );
}

#[test]
fn spotify_embedded_discography_preserves_ep_edition_and_exact_barcode() {
    let mut artist = Artist::new();
    let mut group = librespot_protocol::metadata::AlbumGroup::new();
    let mut album = Album::new();
    album.set_gid(vec![1; 16]);
    album.set_name("Release (Deluxe)".into());
    album.set_type(album::Type::EP);
    album.set_version_title("Deluxe".into());
    let mut barcode = ExternalId::new();
    barcode.set_type("upc".into());
    barcode.set_id("123456789012".into());
    album.external_id.push(barcode);
    group.album.push(album);
    artist.single_group.push(group);
    let mut details = ArtistDetails::default();
    let releases = embedded_artist_releases(&artist, "Artist", &mut details);
    assert_eq!(releases[0].title, "Release (Deluxe)");
    let metadata = &details.release_metadata[&releases[0].id];
    assert_eq!(metadata.kind, Some(ReleaseKind::Ep));
    assert_eq!(metadata.barcode.as_deref(), Some("123456789012"));
    assert_eq!(metadata.version.as_deref(), Some("Deluxe"));
    assert!(embedded_artist_releases(&artist, "Artist", &mut details).is_empty());
}

#[test]
fn spotify_album_details_preserve_explicit_ep_label_date_and_release_id() {
    use librespot_protocol::metadata::{Date, Disc};

    let mut album = Album::new();
    album.set_type(album::Type::EP);
    album.set_label("Release label".into());
    let mut date = Date::new();
    date.set_year(2026);
    date.set_month(9);
    album.date = protobuf::MessageField::some(date);
    let mut disc = Disc::new();
    disc.track = vec![Track::new(), Track::new()];
    album.disc.push(disc);
    let mut release = ExternalId::new();
    release.set_type("musicbrainz_release".into());
    let release_id = "513258a4-5e90-49d8-8c75-744e6385745a";
    release.set_id(release_id.into());
    album.external_id.push(release);

    let details = album_release_details(&album);
    assert_eq!(details.kind, Some(ReleaseKind::Ep));
    assert_eq!(details.label.as_deref(), Some("Release label"));
    assert_eq!(details.date.as_deref(), Some("2026-09"));
    assert_eq!(details.track_count, Some(2));
    assert_eq!(details.musicbrainz_release_id.as_deref(), Some(release_id));
    assert_eq!(album_release_details(&Album::new()).kind, None);
}

#[test]
fn spotify_track_metadata_retains_album_and_individual_artist_ids() {
    let raw_id = |n| vec![n; 16];
    let mut lead = Artist::new();
    lead.set_name("Lead & Band".into());
    lead.set_gid(raw_id(1));
    let mut guest = Artist::new();
    guest.set_name("Unlinked guest".into());
    guest.set_gid(raw_id(0));
    let mut second = Artist::new();
    second.set_name("Second guest".into());
    second.set_gid(raw_id(2));
    let mut album = Album::new();
    album.set_name("Chosen release".into());
    album.set_gid(raw_id(3));
    let mut track = Track::new();
    track.set_name("Recording".into());
    track.artist = vec![lead, guest, second];
    track.album = protobuf::MessageField::some(album);
    let id = catalog_gid(&raw_id(4)).unwrap();
    let reference = ObjectRef::native(PROVIDER, ObjectKind::Track, id).unwrap();
    let uri = SpotifyUri::from_uri(&super::uri(&reference)).unwrap();
    let page = decode_track_metadata(&reference, &uri, &track.write_to_bytes().unwrap()).unwrap();
    assert_eq!(
        page.content_version,
        Some(crate::model::ContentVersion::Unknown)
    );
    track.set_explicit(false);
    let unmarked =
        decode_track_metadata(&reference, &uri, &track.write_to_bytes().unwrap()).unwrap();
    assert_eq!(
        unmarked.content_version,
        Some(crate::model::ContentVersion::Unknown)
    );

    assert_eq!(
        page.artists,
        ["Lead & Band", "Unlinked guest", "Second guest"]
    );
    assert_eq!(
        page.artist_credits[0].reference.as_ref().unwrap().id,
        catalog_gid(&raw_id(1)).unwrap()
    );
    assert_eq!(page.artist_credits[1].reference, None);
    assert_eq!(
        page.artist_credits[2].reference.as_ref().unwrap().id,
        catalog_gid(&raw_id(2)).unwrap()
    );
    assert_eq!(
        page.album_ref.as_ref().unwrap().id,
        catalog_gid(&raw_id(3)).unwrap()
    );
    assert_eq!(page.artist_credits, page.tracks[0].artist_credits);
    assert_eq!(page.album_ref, page.tracks[0].album_ref);
}

#[test]
fn spotify_artist_overview_only_enriches_the_bound_artist() {
    use serde_json::json;

    const ID: &str = "0000000000000000000001";
    const URI: &str = "spotify:artist:0000000000000000000001";
    let reference = ObjectRef::native(PROVIDER, ObjectKind::Artist, ID.to_owned()).unwrap();
    let fixture = |address: Value| {
        let mut artist = json!({
            "profile": {
                "biography": {"text": "Optional biography"},
                "genres": ["Rock"],
                "externalLinks": {"items": [
                    {"url": "https://musicbrainz.org/artist/12345678-1234-1234-1234-123456789abc"}
                ]}
            },
            "stats": {"monthlyListeners": 0}
        });
        artist
            .as_object_mut()
            .unwrap()
            .extend(address.as_object().unwrap().clone());
        json!({"artistUnion": artist})
    };
    for (address, bound) in [
        (json!({}), false),
        (json!({"id": null, "uri": null}), false),
        (json!({"id": ID}), true),
        (json!({"id": ID, "uri": null}), true),
        (json!({"id": null, "uri": URI}), true),
        (json!({"id": ID, "uri": URI}), true),
        (json!({"id": 1, "uri": URI}), false),
        (json!({"id": ID, "uri": {}}), false),
        (json!({"id": "", "uri": URI}), false),
        (json!({"id": "0000000000000000000002", "uri": URI}), false),
        (
            json!({"id": ID, "uri": "spotify:album:0000000000000000000001"}),
            false,
        ),
    ] {
        let mut page = MusicPage::new(reference.clone(), "Protobuf name".into());
        page.artwork = Some("https://i.scdn.co/image/protobuf".into());
        let original_page = page.clone();
        let original_details = ArtistDetails {
            biography: Some("Protobuf biography".into()),
            ..Default::default()
        };
        let mut details = original_details.clone();

        apply_artist_overview(&mut page, &mut details, &fixture(address));

        assert_eq!(page, original_page);
        if bound {
            assert_eq!(details.biography.as_deref(), Some("Optional biography"));
            assert_eq!(details.genres, ["Rock"]);
            assert_eq!(details.monthly_listeners, Some(0));
            assert_eq!(
                details.identity_ids,
                ["12345678-1234-1234-1234-123456789abc"]
            );
        } else {
            assert_eq!(details, original_details);
        }
    }
}
