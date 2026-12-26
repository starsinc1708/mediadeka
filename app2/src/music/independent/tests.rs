use super::*;
use crate::{model::public_link, music::identity::IdentityScheme};

fn artist(id: &str, title: &str) -> CatalogHit {
    CatalogHit::new(
        public_link(&format!("https://music.apple.com/us/artist/{id}")).unwrap(),
        title.to_owned(),
    )
}

#[test]
fn matching_names_do_not_merge_without_evidence() {
    let a = artist("1", "Иван");
    let mut b = artist("2", "Иван");
    assert_eq!(
        rank::aggregate(
            vec![(0, a.clone()), (0, b.clone())],
            &SearchQuery::parse("Иван").unwrap()
        )
        .len(),
        2
    );
    b.sources.push(a.link.clone());
    let result = rank::aggregate(vec![(0, a), (0, b)], &SearchQuery::parse("Иван").unwrap());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].sources.len(), 1);
}

#[test]
fn namespace_and_id_must_match_public_route() {
    let id = "6044f3d9-11b7-460c-b68d-5e37746fa2ab";
    let mut link = PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Album,
        id: id.to_owned(),
        url: format!("https://musicbrainz.org/release-group/{id}"),
    };
    assert_eq!(
        CatalogSource::from_link(&link),
        Some(CatalogSource::MusicBrainz)
    );
    let group = CatalogHit::new(link.clone(), "Album".into());
    link.url = format!("https://musicbrainz.org/release/{id}");
    let release = CatalogHit::new(link.clone(), "Album".into());
    assert_eq!(
        rank::aggregate(
            vec![(0, group), (0, release)],
            &SearchQuery::parse("album").unwrap()
        )
        .len(),
        2
    );
    link.url = format!("https://musicbrainz.org.example/release/{id}");
    assert_eq!(CatalogSource::from_link(&link), None);
    let mut apple = artist("1", "X").link;
    apple.url.push_str("?tracking=oops");
    assert_eq!(CatalogSource::from_link(&apple), None);
}

#[test]
fn conflicting_evidence_blocks_alias_even_when_titles_and_aliases_match() {
    let mut a = artist("1", "Emma");
    let mut b = artist("2", "Emma");
    a.identities.push((
        IdentityScheme::ArtistMbid,
        "6044f3d9-11b7-460c-b68d-5e37746fa2ab".into(),
    ));
    b.identities.push((
        IdentityScheme::ArtistMbid,
        "6044f3d9-11b7-460c-b68d-5e37746fa2ac".into(),
    ));
    b.sources.push(a.link.clone());
    assert_eq!(
        rank::aggregate(vec![(0, a), (0, b)], &SearchQuery::parse("Emma").unwrap()).len(),
        2
    );
}

#[test]
fn public_free_text_does_not_export_pasted_paths_trackers_or_credentials() {
    for private in [
        r"C:\Users\Me\Music\song.flac",
        "/home/user/private.flac",
        "~/Music/x",
        r"\\server\share",
        "artist magnet:?xt=urn:btih:deadbeef",
        "spotify:artist:abcd",
        "file:/private/file",
        "data:audio/wav;base64,xxx",
        "private https://tracker.invalid/a",
        "tracker?passkey=private",
        "share access_token=private",
    ] {
        assert!(!public_query(private), "{private}");
    }
    for music in ["AC/DC", "Songs: Ohia", "Иван Дорн", "Björk – Jóga"] {
        assert!(public_query(music), "{music}");
    }
}

mod progressive;

#[test]
fn shared_group_does_not_collapse_original_and_remaster_across_catalogs() {
    let group = "644e4490-9751-4ad0-88ce-569b836a00b5";
    let release = |url: &str, mbid: &str, edition: &str| {
        let mut hit = CatalogHit::new(public_link(url).unwrap(), "Test release".into());
        hit.identities.extend([
            (IdentityScheme::ReleaseGroupMbid, group.into()),
            (IdentityScheme::ReleaseMbid, mbid.into()),
        ]);
        hit.edition = Some(edition.into());
        hit
    };
    let original = release(
        "https://music.apple.com/us/album/499",
        "644e4490-9751-4ad0-88ce-569b836a00b6",
        "Original",
    );
    let mut remaster = release(
        "https://www.deezer.com/album/500",
        "644e4490-9751-4ad0-88ce-569b836a00b7",
        "Remaster",
    );
    remaster.sources.push(original.link.clone());
    let found = rank::aggregate(
        vec![(0, original), (0, remaster)],
        &SearchQuery::parse("Test release").unwrap(),
    );
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .any(|a| a.edition.as_deref() == Some("Original"))
    );
    assert!(
        found
            .iter()
            .any(|a| a.edition.as_deref() == Some("Remaster"))
    );
}

#[test]
fn matching_release_ids_merge_across_catalogue_display_labels() {
    let mbid = "644e4490-9751-4ad0-88ce-569b836a00b6";
    let release = |link: PublicLink, description: &str| {
        let mut hit = CatalogHit::new(link, "Test release".into());
        hit.identities
            .push((IdentityScheme::ReleaseMbid, mbid.into()));
        hit.edition = Some(description.into());
        hit
    };
    let rows = rank::aggregate(
        vec![
            (
                0,
                release(
                    crate::model::musicbrainz_query(
                        ObjectKind::Album,
                        &format!("mbid:release:{mbid}"),
                    )
                    .unwrap()
                    .unwrap(),
                    "2001 · US · CD",
                ),
            ),
            (
                1,
                release(
                    public_link("https://www.deezer.com/album/499").unwrap(),
                    "album",
                ),
            ),
        ],
        &SearchQuery::parse("test release").unwrap(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sources.len(), 1);
}

#[test]
fn shared_recording_id_preserves_conflicting_public_versions() {
    let source = |id, edition: Option<&str>| {
        let mut hit = CatalogHit::new(
            public_link(&format!("https://music.apple.com/us/album/499?i={id}")).unwrap(),
            "Test track".into(),
        );
        hit.identities.push((
            IdentityScheme::RecordingMbid,
            "644e4490-9751-4ad0-88ce-569b836a00b6".into(),
        ));
        hit.edition = edition.map(str::to_owned);
        hit
    };
    let rows = rank::aggregate(
        vec![
            (0, source(500, Some("Explicit"))),
            (1, source(501, Some("Explicit"))),
            (2, source(502, Some("Clean"))),
            (3, source(503, Some("Live"))),
            (4, source(504, None)),
        ],
        &SearchQuery::parse("test track").unwrap(),
    );
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].sources.len(), 1);
    assert_eq!(rows[0].edition.as_deref(), Some("Explicit"));
}

#[test]
#[ignore = "opt-in: live public iTunes search and lookup requests"]
fn guest_live_itunes_adapter_finds_artists_and_opens_details_without_accounts() {
    let stop = AtomicBool::new(false);
    let source = CatalogSource::ITunes;
    for (query, expected) in [("Овсянкин", "1156448700"), ("Songs: Ohia", "5307592")] {
        assert!(public_query(query));
        let hits = cache::search(source, ObjectKind::Artist, query, "US", &stop).unwrap();
        let hit = hits
            .iter()
            .find(|hit| {
                hit.link.kind == ObjectKind::Artist
                    && hit.link.id == expected
                    && CatalogSource::from_link(&hit.link) == Some(source)
            })
            .unwrap_or_else(|| panic!("no known artist ID {expected} for {query}"));
        if expected == "5307592" {
            let artist = cache::detail(source, &hit.link, "US", &stop).unwrap();
            assert_eq!(artist.item.link.id, expected);
            let release = artist
                .related
                .iter()
                .find(|item| item.link.kind == ObjectKind::Album)
                .expect("artist lookup should include an album");
            let album = cache::detail(source, &release.link, "US", &stop).unwrap();
            assert_eq!(album.item.link.id, release.link.id);
            assert!(album.related.iter().any(|track| {
                track.link.kind == ObjectKind::Track && track.disc_track.is_some()
            }));
        }
    }
}

#[test]
fn artist_relations_resolve_late_owner_and_keep_unlinked_namesakes() {
    let apple = artist("148662", "LINKIN PARK");
    let mut deezer = CatalogHit::new(
        public_link("https://www.deezer.com/artist/92").unwrap(),
        "Linkin Park".into(),
    );
    deezer.artwork = Some("https://cdn-images.dzcdn.net/images/artist/portrait.jpg".into());
    let owner = |id: &str, description: &str| {
        let mut hit = CatalogHit::new(
            PublicLink {
                platform: "musicbrainz".into(),
                kind: ObjectKind::Artist,
                id: id.into(),
                url: format!("https://musicbrainz.org/artist/{id}"),
            },
            "Linkin Park".into(),
        );
        hit.identities.push((IdentityScheme::ArtistMbid, id.into()));
        hit.edition = Some(description.into());
        hit
    };
    let mut band = owner("f59c5520-5f46-4d2c-b2c4-822eabf53419", "American rock band");
    let mut parody = owner("644e4490-9751-4ad0-88ce-569b836a00b6", "parody");
    band.sources = vec![apple.link.clone(), deezer.link.clone()];
    let terms = SearchQuery::parse("Linkin Park").unwrap();
    let rows = rank::aggregate(
        vec![
            (0, apple.clone()),
            (0, deezer.clone()),
            (1, band.clone()),
            (2, parody.clone()),
            (3, artist("99", "Linkin Park")),
            (4, artist("100", "Linkin Park Cover Ribeirão")),
        ],
        &terms,
    );
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].link, band.link);
    assert_eq!(rows[0].artwork, deezer.artwork);
    assert_eq!(rows[0].sources.len(), 2);
    assert_eq!(rows[1].edition.as_deref(), Some("parody"));
    let reversed = rank::aggregate(
        vec![
            (0, parody.clone()),
            (1, band.clone()),
            (0, apple.clone()),
            (0, deezer),
        ],
        &terms,
    );
    assert_eq!(reversed.len(), 2);
    assert_eq!(reversed[0].link, band.link);
    parody.sources.push(apple.link.clone());
    assert_eq!(
        rank::aggregate(vec![(0, apple), (1, band), (2, parody)], &terms).len(),
        3
    );
}

#[test]
fn isrc_needs_matching_release_context_and_version() {
    let track = |id, album: &str, edition: Option<&str>| {
        let mut hit = CatalogHit::new(
            public_link(&format!("https://www.deezer.com/track/{id}")).unwrap(),
            "Song".into(),
        );
        hit.artists.push("Band".into());
        hit.identities
            .push((IdentityScheme::Isrc, "GBUM70701042".into()));
        hit.album = Some(album.into());
        hit.edition = edition.map(str::to_owned);
        hit
    };
    let rows = rank::aggregate(
        vec![
            (0, track(1, "Album", None)),
            (1, track(2, "ALBUM", None)),
            (2, track(3, "Other", None)),
            (3, track(4, "Album", Some("Remaster"))),
            (4, track(5, "Album", Some("Clean"))),
            (5, track(6, "Album", Some("Explicit"))),
            (6, track(7, "Album", Some("Live"))),
        ],
        &SearchQuery::parse("Song").unwrap(),
    );
    assert_eq!(rows.len(), 6);
}
