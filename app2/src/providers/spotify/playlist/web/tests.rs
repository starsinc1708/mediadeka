use super::super::{MAX_COVER_BYTES, cover_payload};
use super::*;
use std::io::Cursor;

#[test]
fn pages_preserve_duplicates_and_unavailable_positions() {
    let id = "1234567890123456789012";
    let path = "/v1/playlists/id/items";
    let track = json!({"item": {"type": "track", "id": id, "name": "Live track", "artists": [{"name": "Artist"}], "explicit": false, "duration_ms": 301_012, "external_ids": {"isrc": "USAAA0000001"}}});
    let mut requests = Vec::new();
    let tracks = collect_pages(
        path,
        |offset| {
            requests.push(offset);
            Ok(match offset {
                0 => json!({"offset": 0, "total": 3, "items": [track], "next": "https://api.spotify.com/v1/playlists/id/items?offset=1&limit=1"}),
                1 => json!({"offset": 1, "total": 3, "items": [{"item": null}], "next": "https://api.spotify.com/v1/playlists/id/items?offset=2&limit=1"}),
                2 => json!({"offset": 2, "total": 3, "items": [track], "next": null}),
                _ => panic!("unexpected offset {offset}"),
            })
        },
        |row| Ok(track_row(&row["item"], false)),
    ).unwrap();
    assert_eq!(requests, [0, 1, 2]);
    assert_eq!(tracks[0].id.as_deref(), Some(id));
    assert_eq!(tracks[0].duration_ms, Some(301_012));
    assert_eq!(tracks[0].explicit, Some(false));
    assert_eq!(tracks[0].isrc.as_deref(), Some("USAAA0000001"));
    assert_eq!(tracks[1].id, None);
    assert_eq!(tracks[0], tracks[2]);
}

#[test]
fn inconsistent_paging_is_never_returned_as_a_complete_snapshot() {
    let path = "/v1/me/tracks";
    for next in [
        Value::Null,
        json!("https://api.spotify.com/v1/me/tracks?offset=0"),
        json!("https://other.invalid/v1/me/playlists?offset=1"),
    ] {
        let result = collect_pages(
            path,
            |_| Ok(json!({"offset": 0, "total": 5, "items": [null], "next": next})),
            |_| Ok(()),
        );
        assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidResponse);
    }
}

#[test]
fn local_files_and_episodes_can_never_be_used_as_target_track_ids() {
    let id = "1234567890123456789012";
    let local = track_row(&json!({"id": id, "type": "track", "name": "Local"}), true);
    let episode = track_row(
        &json!({"id": id, "type": "episode", "name": "Episode"}),
        false,
    );
    assert_eq!(local.title, "Local");
    assert_eq!(local.id, None);
    assert_eq!(episode.id, None);
}

#[test]
fn converts_cover_to_base64_jpeg_within_upload_limit() {
    let source = image::DynamicImage::new_rgba8(20, 20);
    let mut encoded = Cursor::new(Vec::new());
    source
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let payload = STANDARD.encode(cover_payload(encoded.get_ref()).unwrap());
    assert!(payload.len() <= MAX_COVER_BYTES);
    let bytes = STANDARD.decode(payload).unwrap();
    assert_eq!(
        image::guess_format(&bytes).unwrap(),
        image::ImageFormat::Jpeg
    );
}

#[test]
fn playlist_cooldown_stops_on_cancellation_quota_unknown_write_and_long_delay() {
    use std::sync::atomic::Ordering;
    for kind in [
        ErrorKind::Network,
        ErrorKind::Rejected,
        ErrorKind::RateLimited {
            retry_at: Instant::now() + Duration::from_secs(600),
        },
    ] {
        let mut count = 0;
        let result = playlist_call(&AtomicBool::new(false), || {
            count += 1;
            Err::<(), _>(ProviderError::new(kind, "test"))
        });
        assert_eq!(result.unwrap_err().kind, kind);
        assert_eq!(count, 1);
    }
    let cancel = AtomicBool::new(false);
    let result = playlist_call(&cancel, || {
        cancel.store(true, Ordering::Release);
        Err::<(), _>(ProviderError::new(
            ErrorKind::RateLimited {
                retry_at: Instant::now() + Duration::from_secs(35),
            },
            "test",
        ))
    });
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
}
#[test]
fn repeated_playlist_limits_stop_after_two_retries() {
    let mut count = 0;
    let result = playlist_call(&AtomicBool::new(false), || {
        count += 1;
        Err::<(), _>(ProviderError::new(
            ErrorKind::RateLimited {
                retry_at: Instant::now(),
            },
            "test",
        ))
    });
    assert!(matches!(
        result.unwrap_err().kind,
        ErrorKind::RateLimited { .. }
    ));
    assert_eq!(count, 3);
}

#[test]
fn private_grants_are_profile_specific_and_missing_scope_is_legacy() {
    let mut credentials: crate::providers::Credentials = serde_json::from_value(
        json!({"provider":"spotify","client_id":"c","access_token":"a","refresh_token":"r"}),
    )
    .unwrap();
    assert!(super::super::super::playlist_write_scope(
        &credentials,
        Some(false)
    ));
    if let crate::providers::Credentials::Spotify { scope, .. } = &mut credentials {
        *scope = Some(super::super::super::playlist_grants(
            "playlist-modify-public playlist-read-private",
        ));
    }
    assert!(super::super::super::playlist_write_scope(
        &credentials,
        Some(true)
    ));
    assert!(!super::super::super::playlist_write_scope(
        &credentials,
        Some(false)
    ));
    assert!(!super::super::super::granted(&credentials, |s| s.upload_image));
}

#[test]
fn exhausted_quota_does_not_retry() {
    let mut calls = 0;
    let result = playlist_call(&AtomicBool::new(false), || {
        calls += 1;
        Err::<(), _>(ProviderError::new(ErrorKind::QuotaExceeded, "test"))
    });
    assert_eq!(calls, 1);
    assert_eq!(result.unwrap_err().kind, ErrorKind::QuotaExceeded);
}
