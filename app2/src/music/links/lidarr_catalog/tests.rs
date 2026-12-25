use super::*;
use serde_json::json;

const FIRST: &str = "11111111-2222-4333-8444-555555555555";
const SECOND: &str = "00000000-2222-4333-8444-555555555555";

#[test]
fn lookup_ids_distinguish_namesakes_but_not_repeated_copies() {
    let artists: Vec<Artist> = serde_json::from_value(json!([
        {"id": 0, "artistName": "Twin", "foreignArtistId": FIRST},
        {"id": 32, "artistName": "Twin", "foreignArtistId": FIRST},
        {"id": 0, "artistName": "Twin", "foreignArtistId": SECOND},
        {"id": 1, "artistName": "Twin", "foreignArtistId": "1"}
    ]))
    .unwrap();
    let rows = collect(artists, artist_hit);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].link.url,
        format!("https://musicbrainz.org/artist/{FIRST}")
    );
    assert_eq!(rows[1].link.id, SECOND);
    assert!(
        rows.iter()
            .all(|row| row.via_lidarr && row.canonical.is_none())
    );
}

#[test]
fn lookup_album_is_never_an_edition_and_mismatched_artist_is_not_credited() {
    let album: Album = serde_json::from_value(json!({
        "id": 0, "artistId": 81, "foreignAlbumId": FIRST, "title": "Fixture",
        "artist": {"id": 18, "artistName": "Other", "foreignArtistId": SECOND},
        "releaseDate": "2025-03-08T00:00:00Z",
        "releases": [{"foreignReleaseId": SECOND}],
        "tracks": [{"title": "Not a group-level track list"}],
        "path": "/private/fixture"
    }))
    .unwrap();
    let row = album_hit(album).unwrap();
    assert_eq!(
        row.link.url,
        format!("https://musicbrainz.org/release-group/{FIRST}")
    );
    assert_eq!(
        row.identities,
        [(IdentityScheme::ReleaseGroupMbid, FIRST.to_owned())]
    );
    assert_eq!(row.year, Some(2025));
    assert!(row.artists.is_empty());
    assert!(row.tracklist.is_empty());
    assert!(!serde_json::to_string(&row).unwrap().contains("/private"));
}

fn lookup_error(kind: ErrorKind) -> ProviderError {
    ProviderError {
        kind,
        message: "fixture".into(),
    }
}

#[test]
fn managed_library_fallback_is_bounded_relevant_and_explicit() {
    let artists: Vec<Artist> = (1..=64)
        .map(|n| {
            serde_json::from_value(json!({
                "id": n, "artistName": "Fixture other",
                "foreignArtistId": format!("00000000-2222-4333-8444-{n:012x}")
            }))
            .unwrap()
        })
        .chain(
            serde_json::from_value::<Vec<Artist>>(json!([
                {"id": 80, "artistName": "Fixture", "foreignArtistId": FIRST},
                {"id": 80, "artistName": "Fixture", "foreignArtistId": FIRST},
                {"id": 81, "artistName": "Unrelated", "foreignArtistId": SECOND}
            ]))
            .unwrap(),
        )
        .collect();
    let hits = lookup_or_managed(
        || Err(lookup_error(ErrorKind::Network)),
        || Ok(artists),
        artist_hit,
        "Fixture",
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(hits.len(), 50);
    assert_eq!(hits[0].link.id, FIRST);
    assert!(
        hits.iter()
            .all(|hit| hit.via_lidarr && hit.lidarr_managed && hit.link.id != SECOND)
    );
    assert_eq!(
        hits.iter()
            .map(|hit| &hit.link.id)
            .collect::<HashSet<_>>()
            .len(),
        50
    );

    let albums: Vec<Album> = serde_json::from_value(json!([{
        "id": 92, "artistId": 81, "foreignAlbumId": FIRST, "title": "Аннотация",
        "artist": {"id": 81, "artistName": "Овсянкин", "foreignArtistId": SECOND}
    }]))
    .unwrap();
    let albums = lookup_or_managed(
        || Err(lookup_error(ErrorKind::Network)),
        || Ok(albums),
        album_hit,
        "Ovsyankin",
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(
        albums[0].link.url,
        format!("https://musicbrainz.org/release-group/{FIRST}")
    );
    assert!(albums[0].lidarr_managed && albums[0].tracklist.is_empty());

    let empty = lookup_or_managed(
        || Err(lookup_error(ErrorKind::Unavailable)),
        || Ok(Vec::new()),
        artist_hit,
        "Fixture",
        &AtomicBool::new(false),
    );
    assert_eq!(empty, Err(CatalogError::Unavailable));
}

#[test]
fn no_fallback_on_success_auth_failure_rate_limit_invalid_or_cancelled() {
    let stop = AtomicBool::new(false);
    assert_eq!(
        lookup_or_managed(
            || Ok(Vec::new()),
            || unreachable!(),
            artist_hit,
            "Fixture",
            &stop
        )
        .unwrap(),
        Vec::new()
    );
    for kind in [
        ErrorKind::Rejected,
        ErrorKind::Revoked,
        ErrorKind::InvalidInput,
        ErrorKind::InvalidResponse,
        ErrorKind::RateLimited {
            retry_at: Instant::now() + Duration::from_secs(60),
        },
        ErrorKind::Cancelled,
    ] {
        assert!(
            lookup_or_managed(
                || Err(lookup_error(kind)),
                || unreachable!(),
                artist_hit,
                "Fixture",
                &stop
            )
            .is_err()
        );
    }
    assert_eq!(
        lookup_or_managed(
            || {
                stop.store(true, Ordering::Release);
                Err(lookup_error(ErrorKind::Network))
            },
            || unreachable!(),
            artist_hit,
            "Fixture",
            &stop
        ),
        Err(CatalogError::Cancelled)
    );
}
