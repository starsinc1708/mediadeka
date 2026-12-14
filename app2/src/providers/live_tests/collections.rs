use super::*;
use crate::providers::collections::{Collection, CollectionKind, read};

#[cfg(windows)]
#[test]
#[ignore = "reads the selected existing account and compares collection position counts"]
fn live_saved_playlist_completeness() {
    use std::collections::HashSet;

    use crate::{providers::transfer::TransferProvider, storage::Store};

    let (provider, variable) = match std::env::var("MEDIADEKA_COLLECTION_AUDIT_PROVIDER").as_deref()
    {
        Ok("spotify") => (ProviderId::Spotify, "MEDIADEKA_SPOTIFY_TEST_PROFILE"),
        Ok("yandex") => (ProviderId::YandexMusic, "MEDIADEKA_YANDEX_TEST_PROFILE"),
        _ => panic!("Select spotify or yandex in MEDIADEKA_COLLECTION_AUDIT_PROVIDER"),
    };
    let start = std::env::var("MEDIADEKA_COLLECTION_AUDIT_START").map_or(0, |value| {
        value.parse::<usize>().expect("valid audit start")
    });
    let limit = std::env::var("MEDIADEKA_COLLECTION_AUDIT_LIMIT").map_or(20, |value| {
        value.parse::<usize>().expect("valid audit batch size")
    });
    assert!(limit > 0);

    let cancelled = AtomicBool::new(false);
    let profile = playlists::profile_snapshot(variable);
    let store = Store::open(profile.path()).expect("open isolated profile");
    let account = store
        .preferred_account(provider)
        .expect("read account")
        .expect("existing connection");
    let credentials = store
        .credentials(&account)
        .expect("read saved connection")
        .expect("existing credentials");
    let session = Session {
        provider,
        profile: account.profile,
        credentials,
        capabilities: Capabilities {
            home: false,
            profile_selection: false,
            device_code: false,
        },
    };
    let source = TransferProvider::new(&session).expect("account collection adapter");
    assert!(
        provider != ProviderId::Spotify || source.uses_native_playlists(),
        "Spotify needs an existing bound Soloist session (Expired)"
    );
    let Collection::Playlists(visible) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Playlists,
        &cancelled,
    )
    .expect("playlist cards") else {
        panic!("expected playlists");
    };
    let mut expected = source
        .playlists(&cancelled)
        .expect("source playlist inventory");
    expected.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    let visible_ids = visible
        .iter()
        .map(|item| playlist_id(provider, item).expect("routable playlist card"))
        .collect::<HashSet<_>>();
    let expected_ids = expected
        .iter()
        .map(|item| item.id.clone())
        .collect::<HashSet<_>>();
    let missing = expected_ids.difference(&visible_ids).count();
    let extra = visible_ids.difference(&expected_ids).count();
    let duplicate_cards = visible.len() - visible_ids.len();
    assert!(start <= expected.len());

    println!(
        "{} · cards at source: {}, in Mediadeka: {}, missing: {missing}, extra: {extra}, repeated cards: {duplicate_cards}",
        provider.display_name(),
        expected.len(),
        visible.len(),
    );
    println!(
        "| Площадка | Плейлист | Позиций у источника | Позиций в Mediadeka | Недоступно | Расхождение |"
    );
    println!("|---|---|---:|---:|---:|---:|");
    let mut differences = missing + extra + duplicate_cards;
    let mut order_differences = 0;
    let mut favorite_differences = 0;
    let mut repeated_positions = 0;
    let mut availability_evidence = 0;
    let mut unknown_availability = 0;
    if start == 0 {
        let expected = source.likes(&cancelled).expect("source favorites");
        let Collection::Liked(actual) = read(
            &session.credentials,
            &session.profile,
            CollectionKind::Liked,
            &cancelled,
        )
        .expect("collection favorites") else {
            panic!("expected favorite tracks");
        };
        differences += print_audit_row(provider, "Любимые треки", Some(expected.len()), &actual);
        favorite_differences = expected
            .iter()
            .zip(&actual)
            .filter(|(expected, actual)| match expected.id.as_deref() {
                Some(id) => {
                    actual.id != id
                        || (provider == ProviderId::YandexMusic && actual.media.is_none())
                        || (expected.title.is_empty() && actual.media.is_some())
                }
                None => actual.media.is_some(),
            })
            .count();
    }

    let mut next = start;
    for (index, item) in expected.iter().enumerate().skip(start).take(limit) {
        let label = format!("Плейлист {}", index + 1);
        let result = audit_playlist(&session, &item.id, &cancelled);
        match result {
            Ok(audit) => {
                let class = match audit.header.private {
                    Some(true) => "приватный",
                    _ if !audit.header.owned => "сохранённый",
                    _ => "свой",
                };
                differences += print_audit_row(
                    provider,
                    &format!("{label} ({class})"),
                    audit.header.track_count,
                    &audit.actual.tracks,
                );
                differences += usize::from(
                    audit
                        .header
                        .track_count
                        .is_some_and(|reported| reported != audit.order.len()),
                );
                let reported_availability = audit
                    .order
                    .iter()
                    .filter(|(_, available)| available.is_some())
                    .count();
                availability_evidence += reported_availability;
                unknown_availability += audit.order.len() - reported_availability;
                let mut seen = HashSet::new();
                repeated_positions += audit
                    .order
                    .iter()
                    .filter(|(id, _)| !seen.insert(id.as_str()))
                    .count();
                order_differences += audit
                    .order
                    .iter()
                    .zip(&audit.actual.tracks)
                    .filter(|((id, available), actual)| {
                        actual.id != *id
                            || available
                                .is_some_and(|available| available != actual.media.is_some())
                    })
                    .count();
            }
            Err(error) => {
                let expected = item
                    .track_count
                    .map_or_else(|| "—".into(), |count| count.to_string());
                println!(
                    "| {} | {label} | {expected} | — | — | {:?} |",
                    provider.display_name(),
                    error.kind
                );
                differences += 1;
                if matches!(
                    error.kind,
                    ErrorKind::Network | ErrorKind::RateLimited { .. } | ErrorKind::QuotaExceeded
                ) || error.needs_sign_in()
                {
                    break;
                }
            }
        }
        next += 1;
    }
    println!(
        "{} · next offset {next}/{} · mismatched playlist positions {order_differences} · mismatched favorites {favorite_differences} · repeated source positions {repeated_positions} · availability metadata known {availability_evidence}, unknown {unknown_availability}",
        provider.display_name(),
        expected.len()
    );
    assert_eq!(
        (differences, order_differences, favorite_differences),
        (0, 0, 0),
        "collection differences or incomplete audit rows",
    );
}

#[cfg(windows)]
struct PlaylistAudit {
    header: crate::providers::transfer::TransferPlaylist,
    order: Vec<(String, Option<bool>)>,
    actual: crate::model::Playlist,
}

#[cfg(windows)]
fn audit_playlist(
    session: &Session,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<PlaylistAudit, ProviderError> {
    let (header, revision, ordered) = if session.provider == ProviderId::Spotify {
        let adapter =
            spotify::PlaylistAdapter::new(&session.credentials, &session.profile, cancelled);
        let (header, ordered) = adapter.audit_members(id)?;
        (header.playlist, header.revision, ordered)
    } else {
        let (header, revision, tracks) =
            yandex::transfer::playlist_for_audit(session, id, cancelled)?;
        let ordered = tracks
            .iter()
            .enumerate()
            .map(|(position, row)| yandex_reported_position(row, position))
            .collect();
        (header, revision, ordered)
    };
    let actual = read_playlist(session.provider, Some(&session.credentials), id, cancelled)?;
    if revision != actual.source_revision {
        return Err(transport::invalid_response(session.provider));
    }
    Ok(PlaylistAudit {
        header,
        order: ordered,
        actual,
    })
}

#[cfg(windows)]
fn yandex_reported_position(row: &serde_json::Value, position: usize) -> (String, Option<bool>) {
    let track = row.get("track").unwrap_or(row);
    let track_id = yandex::numeric_id(&track["id"]).or_else(|| yandex::numeric_id(&row["id"]));
    let album_id = yandex::numeric_id(&row["albumId"])
        .or_else(|| yandex::numeric_id(&track["albums"][0]["id"]));
    let id = match (track_id, album_id) {
        (Some(track), Some(album)) => format!("{track}:{album}"),
        (Some(track), None) => track,
        (None, _) => format!("missing:{position}"),
    };
    let availability =
        if row.is_null() || track.is_null() || transport::field(track, "error").is_some() {
            Some(false)
        } else {
            track["available"].as_bool()
        };
    (id, availability)
}

#[cfg(windows)]
#[test]
fn yandex_audit_reads_availability_from_the_source_row() {
    let raw = serde_json::json!({
        "id": 7,
        "albumId": "8",
        "track": {"id": 7, "available": false, "albums": [{"id": 9}]}
    });
    assert_eq!(
        yandex_reported_position(&raw, 0),
        ("7:8".into(), Some(false))
    );
    let raw = serde_json::json!({"id": "7", "track": {"id": 7, "available": true}});
    assert_eq!(yandex_reported_position(&raw, 1), ("7".into(), Some(true)));
    let raw = serde_json::json!({"id": 7});
    assert_eq!(yandex_reported_position(&raw, 2), ("7".into(), None));
    assert_eq!(
        yandex_reported_position(&serde_json::Value::Null, 3),
        ("missing:3".into(), Some(false)),
    );
}

#[cfg(windows)]
fn print_audit_row(
    provider: ProviderId,
    title: &str,
    expected: Option<usize>,
    actual: &[crate::model::PlaylistTrack],
) -> usize {
    let unavailable = actual.iter().filter(|row| row.media.is_none()).count();
    let count = actual.len();
    let difference = expected.map_or_else(
        || "—".into(),
        |expected| (count as i128 - expected as i128).to_string(),
    );
    let source = expected.map_or_else(|| "—".into(), |expected| expected.to_string());
    println!(
        "| {} | {title} | {source} | {count} | {unavailable} | {difference} |",
        provider.display_name()
    );
    usize::from(expected != Some(count))
}

#[test]
#[ignore = "reads real favorites and playlists from an isolated Jellyfin test server"]
fn live_jellyfin_account_collections() {
    let cancelled = AtomicBool::new(false);
    let server = std::env::var("MEDIADEKA_TEST_JELLYFIN_URL").expect("fixture URL");
    let username = std::env::var("MEDIADEKA_TEST_JELLYFIN_USER").expect("fixture user");
    let password = std::env::var("MEDIADEKA_TEST_JELLYFIN_PASSWORD").expect("fixture password");
    let expected_playlist =
        std::env::var("MEDIADEKA_TEST_JELLYFIN_PLAYLIST").expect("fixture playlist");
    let session = sign_in(
        ProviderId::Jellyfin,
        LoginInput::JellyfinPassword {
            server,
            username,
            password,
        },
        &cancelled,
        |_| {},
    )
    .expect("Jellyfin sign-in");
    let Collection::Liked(tracks) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Liked,
        &cancelled,
    )
    .expect("Jellyfin favorite audio") else {
        panic!("expected liked tracks");
    };
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title, "Mediadeka Jellyfin Acceptance");
    assert!(tracks[0].media.is_some());
    let Collection::Playlists(playlists) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Playlists,
        &cancelled,
    )
    .expect("Jellyfin connected playlists") else {
        panic!("expected playlists");
    };
    let item = playlists
        .iter()
        .find(|item| playlist_id(session.provider, item).as_deref() == Some(&expected_playlist))
        .expect("fixture playlist card");
    let opened = read_playlist(
        session.provider,
        Some(&session.credentials),
        &expected_playlist,
        &cancelled,
    )
    .expect("open fixture playlist");
    assert_eq!(opened.name, item.title);
    assert_eq!(opened.tracks.len(), 3);
    let matches = crate::providers::catalog::search(
        session.provider,
        &session.credentials,
        &session.profile,
        crate::model::ObjectKind::Track,
        &tracks[0].title,
        &cancelled,
    )
    .expect("search the connected Jellyfin catalog");
    let found = matches
        .iter()
        .find(|page| page.reference.id == tracks[0].id)
        .expect("favorite recording in Jellyfin search results");
    let page =
        crate::providers::catalog::read(&found.reference, Some(&session.credentials), &cancelled)
            .expect("read the Jellyfin recording from search");
    assert_eq!(page.title, tracks[0].title);
    assert_eq!(page.artists, ["Mediadeka"]);
    assert_eq!(page.tracks[0].media, tracks[0].media);
    println!(
        "Jellyfin: one playable favorite, playlist with three additions, recording searched and opened"
    );
}

#[cfg(windows)]
#[test]
#[ignore = "reads the connected Yandex Music test account's favorites and playlists"]
fn live_yandex_account_collections() {
    assert_collections(&existing_yandex_session());
}

#[cfg(windows)]
#[test]
#[ignore = "reads favorites and playlists using the dedicated SoundCloud test profile"]
fn live_soundcloud_account_collections() {
    assert_collections(&saved_session(
        ProviderId::SoundCloud,
        "MEDIADEKA_SOUNDCLOUD_TEST_PROFILE",
    ));
}

#[cfg(windows)]
#[test]
#[ignore = "reads favorites and playlists using the selected Spotify test profile"]
fn live_spotify_account_collections() {
    assert_collections(&saved_session(
        ProviderId::Spotify,
        "MEDIADEKA_SPOTIFY_TEST_PROFILE",
    ));
}

#[cfg(windows)]
#[test]
#[ignore = "reads favorites and playlists using the selected YouTube Music test profile"]
fn live_youtube_account_collections() {
    assert_collections(&saved_session(
        ProviderId::YouTubeMusic,
        "MEDIADEKA_YOUTUBE_TEST_PROFILE",
    ));
}

#[cfg(windows)]
fn saved_session(provider: ProviderId, variable: &str) -> Session {
    use crate::storage::Store;
    let directory = std::env::var_os(variable).expect("test profile");
    let store = Store::open(directory).expect("open existing test profile");
    let account = store
        .preferred_account(provider)
        .unwrap()
        .expect("connected account");
    let mut credentials = store
        .credentials(&account)
        .unwrap()
        .expect("account access");
    restore(
        account.provider,
        &account.profile,
        &mut credentials,
        &AtomicBool::new(false),
    )
    .expect("restore profile")
}

#[cfg(windows)]
fn assert_collections(session: &Session) {
    let cancelled = AtomicBool::new(false);
    let Collection::Liked(tracks) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Liked,
        &cancelled,
    )
    .expect("liked tracks") else {
        panic!("expected liked tracks");
    };
    assert!(tracks.iter().any(|track| !track.artist.is_empty()));
    let Collection::Playlists(playlists) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Playlists,
        &cancelled,
    )
    .expect("saved playlists") else {
        panic!("expected saved playlists");
    };
    assert!(
        playlists
            .iter()
            .all(|item| playlist_id(session.provider, item).is_some())
    );
    let Collection::Albums(albums) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Albums,
        &cancelled,
    )
    .expect("saved albums") else {
        panic!("expected album collection");
    };
    let Collection::Artists(artists) = read(
        &session.credentials,
        &session.profile,
        CollectionKind::Artists,
        &cancelled,
    )
    .expect("followed artists") else {
        panic!("expected artist collection");
    };
    if session.provider == ProviderId::Spotify {
        assert!(
            albums.iter().any(|album| {
                album.item.artwork.is_some()
                    && album.added.is_some()
                    && !album.item.subtitle.is_empty()
                    && album.item.id.starts_with("spotify:album:")
            }),
            "the Spotify test profile must contain a saved album with metadata"
        );
        assert!(
            artists.iter().any(|artist| {
                !artist.item.title.is_empty() && artist.item.id.starts_with("spotify:artist:")
            }),
            "the Spotify test profile must follow an artist"
        );
    }
    println!(
        "{}: {} favorites, {} saved albums, {} followed artists, {} playlist cards",
        session.provider.display_name(),
        tracks.len(),
        albums.len(),
        artists.len(),
        playlists.len()
    );
}
