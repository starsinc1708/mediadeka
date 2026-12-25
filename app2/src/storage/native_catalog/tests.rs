use super::*;

fn mb(namespace: &str, number: usize) -> PublicLink {
    let id = format!("00000000-0000-4000-8000-{number:012x}");
    PublicLink {
        platform: "musicbrainz".into(),
        kind: match namespace {
            "artist" => ObjectKind::Artist,
            "recording" => ObjectKind::Track,
            _ => ObjectKind::Album,
        },
        url: format!("https://musicbrainz.org/{namespace}/{id}"),
        id,
    }
}

fn page(artist: &PublicLink, start: usize, count: usize, total: usize) -> NativePage {
    NativePage {
        item: CatalogHit::new(artist.clone(), "Artist".into()),
        entries: (start..start + count)
            .map(|id| {
                (
                    "credited_group",
                    CatalogHit::new(mb("release-group", id), format!("Group {id}")),
                )
            })
            .collect(),
        received: count,
        total,
    }
}

#[test]
fn cursor_survives_restart_and_a_failed_refresh_never_replaces_complete_discography() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let parent = mb("artist", 1);
    let cursor = store.native_catalog_cursor(&parent).unwrap();
    store
        .save_native_page(&parent, cursor, page(&parent, 0, 25, 30), 1)
        .unwrap();
    assert!(
        store
            .save_native_page(&parent, cursor, page(&parent, 0, 25, 30), 2)
            .is_err()
    );
    let partial = store.native_catalog_snapshot(&parent).unwrap().unwrap();
    assert_eq!(
        (
            partial.detail.related.len(),
            partial.next_offset,
            partial.detail.partial
        ),
        (25, Some(25), true)
    );
    drop(store);
    let store = Store::open(tmp.path()).unwrap();
    store
        .save_native_page(
            &parent,
            store.native_catalog_cursor(&parent).unwrap(),
            page(&parent, 25, 5, 30),
            3,
        )
        .unwrap();
    let again = store.native_catalog_cursor(&parent).unwrap();
    let mut attempt = page(&parent, 40, 25, 29);
    attempt.entries[0].0 = "appearance";
    attempt.entries[1].0 = "unverified_group";
    store.save_native_page(&parent, again, attempt, 8).unwrap();
    store
        .native_catalog_failed(&parent, store.native_catalog_cursor(&parent).unwrap())
        .unwrap();
    let cached = store.native_catalog_snapshot(&parent).unwrap().unwrap();
    assert_eq!(
        (
            cached.detail.related.len(),
            cached.detail.partial,
            cached.next_offset,
            cached.fetched_at_ms
        ),
        (30, false, Some(25), 3)
    );
    assert!(cached.refresh_incomplete);
    assert_eq!(cached.detail.related[0].title, "Group 0");
    store
        .save_native_page(
            &parent,
            store.native_catalog_cursor(&parent).unwrap(),
            page(&parent, 65, 4, 29),
            10,
        )
        .unwrap();
    let fresh = store.native_catalog_snapshot(&parent).unwrap().unwrap();
    assert_eq!(
        (
            fresh.detail.related.len(),
            fresh.appearances.len(),
            fresh.unverified_groups.len()
        ),
        (27, 1, 1)
    );
    assert!(!fresh.refresh_incomplete && !fresh.detail.partial);
    assert!(
        store
            .native_catalog_search(
                &SearchQuery::parse("group 57").unwrap(),
                ObjectKind::Album,
                10
            )
            .unwrap()
            .iter()
            .any(|r| r.title == "Group 57")
    );
}

#[test]
fn repeated_recording_keeps_both_positions_and_duplicate_slots_roll_back_atomically() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let release = mb("release", 60);
    let recording = mb("recording", 80);
    let edition = |duplicate: bool| {
        let mut tracks = Vec::new();
        for disc in [1, 2] {
            let mut slot = CatalogHit::new(recording.clone(), format!("Slot {disc}"));
            slot.disc_track = Some((if duplicate { 1 } else { disc }, 1));
            slot.identities = vec![
                (IdentityScheme::RecordingMbid, recording.id.clone()),
                (
                    IdentityScheme::ReleaseTrackMbid,
                    mb("recording", disc as usize).id,
                ),
            ];
            tracks.push(("slot", slot));
        }
        NativePage {
            item: CatalogHit::new(release.clone(), "Edition".into()),
            total: 2,
            received: 2,
            entries: tracks,
        }
    };
    store
        .save_native_page(
            &release,
            store.native_catalog_cursor(&release).unwrap(),
            edition(false),
            5,
        )
        .unwrap();
    let before = store.native_catalog_release(&release.id).unwrap().unwrap();
    assert_eq!(before.detail.item.tracklist, ["Slot 1", "Slot 2"]);
    assert!(
        store
            .save_native_page(
                &release,
                store.native_catalog_cursor(&release).unwrap(),
                edition(true),
                6
            )
            .is_err()
    );
    let after = store.native_catalog_release(&release.id).unwrap().unwrap();
    assert_eq!(before.detail, after.detail);
    assert!(
        store
            .native_catalog_editions(&release.id)
            .unwrap()
            .is_none()
    );
}

#[test]
fn more_than_twenty_five_pages_use_distinct_scopes_and_a_durable_cursor() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let artist = mb("artist", 90);
    for offset in 0..27 {
        let from = store.native_catalog_cursor(&artist).unwrap();
        assert_eq!(from.offset, offset);
        store
            .save_native_page(
                &artist,
                from,
                page(&artist, offset, 1, 27),
                offset as i64 + 1,
            )
            .unwrap();
    }
    let before = store.native_catalog_snapshot(&artist).unwrap().unwrap();
    assert_eq!(before.detail.related.len(), 27);
    let mut guest = page(&artist, 41, 1, 1);
    guest.entries[0] = (
        "appearance",
        CatalogHit::new(mb("release", 44), "Sampler".into()),
    );
    store
        .save_native_page(
            &artist,
            store.native_appearances_cursor(&artist).unwrap(),
            guest,
            220,
        )
        .unwrap();
    assert_eq!(
        store
            .native_catalog_snapshot(&artist)
            .unwrap()
            .unwrap()
            .detail,
        before.detail
    );
    let appearances = store.native_catalog_appearances(&artist).unwrap().unwrap();
    assert!(appearances.detail.related.is_empty());
    assert_eq!(appearances.appearances[0].link, mb("release", 44));
    assert!(
        hydrated_editions(&store.connect().unwrap())
            .unwrap()
            .is_empty()
    );
}
