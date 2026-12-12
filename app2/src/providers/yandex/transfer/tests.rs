use super::*;

#[test]
fn append_diff_keeps_order_and_intentional_duplicates() {
    let ids = ["10:20".to_owned(), "11:21".to_owned(), "10:20".to_owned()];
    let diff: Value = serde_json::from_str(&append_diff(&ids, 17).unwrap()).unwrap();
    assert_eq!(
        diff,
        json!([{"op": "insert", "at": 17, "tracks": [{"id": "10", "albumId": "20"}, {"id": "11", "albumId": "21"}, {"id": "10", "albumId": "20"}]}])
    );
    assert_eq!(
        append_diff(&["10".into()], 0).unwrap_err().kind,
        ErrorKind::InvalidInput
    );
}

#[test]
fn track_metadata_keeps_edition_and_uses_the_playlist_album() {
    let row = json!({"id": "10", "albumId": "21"});
    let data = json!({"id": "10", "title": "Song", "version": "Live", "artists": [{"name": "Artist"}], "albums": [{"id": "20", "title": "One"}, {"id": 21, "title": "Two"}], "durationMs": 201_223, "isrc": "USAAA0000001", "contentWarning": "explicit"});
    let track = track_row(&row, &data);
    assert_eq!(track.id.as_deref(), Some("10:21"));
    assert_eq!(track.title, qualified_track_title("Song", Some("Live")));
    assert_eq!(track.album.as_deref(), Some("Two"));
    assert_eq!(track.artists, ["Artist"]);
    assert_eq!(track.duration_ms, Some(201_223));
    assert_eq!(track.isrc.as_deref(), Some("USAAA0000001"));
    assert_eq!(track.explicit, Some(true));
    assert_eq!(track_row(&row, &Value::Null).id, None);
    assert_eq!(
        track_row(&row, &json!({"title": "Song"})).explicit,
        Some(false)
    );
}

#[test]
fn ownership_excludes_system_and_foreign_playlists() {
    let row = |kind, uid| json!({"kind": kind, "uid": uid, "title": "A playlist"});
    assert!(playlist_row(&row(1000, 5), "5", None, None).unwrap().owned);
    assert!(
        !playlist_row(&row(1000, 6), "5", Some("5"), None)
            .unwrap()
            .owned
    );
    assert!(!playlist_row(&row(3, 5), "5", None, None).unwrap().owned);
}
