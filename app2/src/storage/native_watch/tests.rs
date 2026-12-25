use super::*;
use crate::{
    music::library::{
        native_matching::{EditionEvidence, EditionSlot},
        native_watch::Availability,
    },
    storage::{native_inventory::NativeInventoryFile, native_metadata::NativeTrackMetadata},
};

const ARTIST: &str = "00000000-0000-4000-8000-000000000001";
const GROUP: &str = "00000000-0000-4000-8000-000000000002";
const EDITION: &str = "00000000-0000-4000-8000-000000000003";
const TRACK: &str = "00000000-0000-4000-8000-000000000004";
const RECORDING: &str = "00000000-0000-4000-8000-000000000005";

fn obs(id: &str, title: &str) -> Observation {
    Observation {
        kind: WatchKind::ReleaseGroup,
        id: id.into(),
        title: title.into(),
        date: Some("2099-12-25".into()),
    }
}

#[test]
fn leased_subscription_survives_restart_backoff_and_ignores_stale_completions() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let subscribe = || {
        store
            .set_native_watch(WatchKind::Artist, ARTIST, "Fixture artist", true)
            .unwrap()
    };
    subscribe();
    subscribe();
    let start = timestamp_ms() + 1_000;
    let first = store.claim_native_watch(start).unwrap().unwrap();
    assert!(store.claim_native_watch(start).unwrap().is_none());
    assert_eq!(store.native_watches().unwrap().len(), 1);
    let reopened = Store::open(tmp.path()).unwrap();
    let t = start + 130_000;
    let second = reopened.claim_native_watch(t).unwrap().unwrap();
    assert!(
        !store
            .finish_native_watch(&first, t, &[obs(GROUP, "stale")], None, true)
            .unwrap()
    );
    assert!(
        store
            .finish_native_watch(&second, t, &[obs(GROUP, "Original")], None, true)
            .unwrap()
    );
    let third_time = t + 24 * 3_600_000;
    let third = store.claim_native_watch(third_time).unwrap().unwrap();
    let additional = "00000000-0000-4000-8000-000000000006";
    assert!(
        store
            .finish_native_watch(
                &third,
                third_time,
                &[obs(additional, "Second")],
                Some(100),
                false
            )
            .unwrap()
    );
    assert_eq!(store.native_watch_releases().unwrap().len(), 2);
    let fourth = store
        .claim_native_watch(third_time + 1_100)
        .unwrap()
        .unwrap();
    assert!(
        store
            .retry_native_watch(&fourth, third_time + 1_100, 5 * 60_000)
            .unwrap()
    );
    store.native_watch_refresh_now().unwrap();
    assert!(
        store
            .claim_native_watch(third_time + 300_000)
            .unwrap()
            .is_none()
    );
    assert_eq!(store.native_watch_releases().unwrap().len(), 2);
    let fifth_time = third_time + 301_100;
    let fifth = store.claim_native_watch(fifth_time).unwrap().unwrap();
    assert!(
        store
            .finish_native_watch(
                &fifth,
                fifth_time,
                &[obs(additional, "Second edition")],
                None,
                true
            )
            .unwrap()
    );
    let rows = store.native_watch_releases().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Second edition");
    assert!(rows[0].is_new);
    store.native_watch_refresh_now().unwrap();
    let outgoing = store.claim_native_watch(fifth_time + 1).unwrap().unwrap();
    store
        .set_native_watch(WatchKind::Artist, ARTIST, "", false)
        .unwrap();
    subscribe();
    assert!(
        !store
            .finish_native_watch(
                &outgoing,
                fifth_time + 1,
                &[obs(GROUP, "Stale after re-subscribe")],
                None,
                true
            )
            .unwrap()
    );
    assert!(store.native_watch_releases().unwrap().is_empty());
    assert!(store.set_native_watch_interval_hours(0).is_err());
    store.set_native_watch_interval_hours(2).unwrap();
    assert_eq!(reopened.native_watch_interval_hours().unwrap(), 2);
    assert!(
        WatchKind::from_link(&WatchKind::Edition.link(EDITION).unwrap())
            == Some(WatchKind::Edition)
    );
}

fn tags(format: Option<&str>) -> NativeTrackMetadata {
    NativeTrackMetadata {
        release_mbid: Some(EDITION.into()),
        release_track_mbid: Some(TRACK.into()),
        recording_mbid: Some(RECORDING.into()),
        codec: format.map(str::to_owned),
        ..Default::default()
    }
}

fn edition() -> EditionEvidence {
    EditionEvidence {
        title: "Album".into(),
        artist: "Artist".into(),
        release_mbid: EDITION.into(),
        slots: vec![
            EditionSlot {
                title: "Track".into(),
                disc_number: 1,
                track_number: 1,
                release_track_mbid: Some(TRACK.into()),
                recording_mbid: Some(RECORDING.into()),
            },
            EditionSlot {
                title: "Track".into(),
                disc_number: 1,
                track_number: 2,
                release_track_mbid: None,
                recording_mbid: None,
            },
        ],
    }
}

#[test]
fn alternatives_count_once_and_offline_ambiguous_and_unknown_stay_distinct() {
    fn status(
        entries: &[(i64, bool, bool, NativeTrackMetadata)],
        quality: QualityProfile,
    ) -> (WatchRelease, Vec<PathBuf>) {
        let files = entries
            .iter()
            .map(|(id, avail, online, _)| NativeInventoryFile {
                file_id: *id,
                path: format!("tone-{id}").into(),
                available: *avail,
                root_online: *online,
            })
            .collect();
        let tags = entries
            .iter()
            .map(|(id, _, _, tag)| (format!("tone-{id}"), tag.clone()))
            .collect();
        let lib = LibraryEvidence::new(files, tags, !entries.is_empty(), false);
        let mut row = WatchRelease::unknown(
            WatchKind::Edition,
            EDITION.into(),
            "Test".into(),
            None,
            false,
        );
        let p = slots_available(&mut row, &edition(), &lib, quality);
        (row, p)
    }
    let flac = tags(Some("flac"));
    let mp3 = tags(Some("mp3"));
    let (row, paths) = status(
        &[(1, true, true, flac.clone()), (2, true, true, mp3.clone())],
        QualityProfile::Mp3,
    );
    assert_eq!(
        (
            row.present,
            row.total,
            row.quality_matches,
            row.availability
        ),
        (1, Some(2), 1, Availability::Partial)
    );
    assert_eq!(row.quality, "FLAC 1 · MP3 1");
    assert_eq!(paths, [PathBuf::from("tone-2")]);
    let (row, _) = status(&[(1, true, true, tags(None))], QualityProfile::Flac);
    assert_eq!(row.quality_matches, 0);
    assert_eq!(row.quality, "");
    assert_eq!(
        status(&[(1, false, false, flac.clone())], QualityProfile::Any)
            .0
            .availability,
        Availability::Offline
    );
    assert_eq!(
        status(&[(1, false, true, flac)], QualityProfile::Any)
            .0
            .availability,
        Availability::Missing
    );
    let uncertain = NativeTrackMetadata {
        recording_mbid: Some(RECORDING.into()),
        ..Default::default()
    };
    assert_eq!(
        status(&[(3, true, true, uncertain)], QualityProfile::Any)
            .0
            .availability,
        Availability::Ambiguous
    );
    assert_eq!(
        status(&[], QualityProfile::Any).0.availability,
        Availability::Unverified
    );
    assert_eq!(
        status(
            &[(4, true, true, NativeTrackMetadata::default())],
            QualityProfile::Any
        )
        .0
        .availability,
        Availability::Unverified
    );
}

#[test]
fn exact_edition_requires_current_local_inventory_and_cache_evidence() {
    use crate::{
        model::{ObjectKind, PublicLink},
        music::{identity::IdentityScheme, independent::CatalogHit},
        storage::native_catalog::NativePage,
    };
    let temp = tempfile::tempdir().unwrap();
    let db = Store::open(temp.path()).unwrap();
    assert!(db.native_edition_availability(EDITION).unwrap().is_none());
    let release = WatchKind::Edition.link(EDITION).unwrap();
    let mut slot = CatalogHit::new(
        PublicLink {
            platform: "musicbrainz".into(),
            kind: ObjectKind::Track,
            id: RECORDING.into(),
            url: format!("https://musicbrainz.org/recording/{RECORDING}"),
        },
        "Slot".into(),
    );
    slot.disc_track = Some((1, 1));
    slot.identities = vec![
        (IdentityScheme::ReleaseTrackMbid, TRACK.into()),
        (IdentityScheme::RecordingMbid, RECORDING.into()),
    ];
    let mut release_hit = CatalogHit::new(release.clone(), "Edition".into());
    release_hit.artists.push("Test artist".into());
    db.save_native_page(
        &release,
        db.native_catalog_cursor(&release).unwrap(),
        NativePage {
            item: release_hit,
            entries: vec![("slot", slot)],
            received: 1,
            total: 1,
        },
        123,
    )
    .unwrap();
    let row = db.native_edition_availability(EDITION).unwrap().unwrap();
    assert_eq!(row.total, Some(1));
    assert_eq!(row.present, 0);
    assert_eq!(row.availability, Availability::Unverified);
    assert!(db.native_watch_local_paths(EDITION).unwrap().is_empty());
    assert!(db.native_watches().unwrap().is_empty());
    db.set_native_watch(WatchKind::Edition, EDITION, "Edition", true)
        .unwrap();
    assert_eq!(
        db.native_watch_releases().unwrap()[0].availability,
        Availability::Unverified
    );
    db.set_native_watch(WatchKind::Edition, EDITION, "", false)
        .unwrap();
    assert!(db.native_watch_releases().unwrap().is_empty());
    assert!(db.native_edition_availability(EDITION).unwrap().is_some());

    let root = temp.path().canonicalize().unwrap().join("library");
    std::fs::create_dir(&root).unwrap();
    let local = root.join("local-fixture");
    let other = root.join("replacement-fixture");
    std::fs::write(&local, b"fixture one").unwrap();
    std::fs::write(&other, b"fixture two").unwrap();
    let key = local.to_str().unwrap();
    let (stamp, _) = crate::storage::native_inventory::stamp::path(&local).unwrap();
    let conn = db.connect().unwrap();
    conn.execute(
        "INSERT INTO local_playlist(id,name) VALUES(1001,'Fixture')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO local_playlist_folder(playlist_id,path) VALUES(1001,?1)",
        [root.to_str().unwrap()],
    )
    .unwrap();
    conn.execute("INSERT INTO local_playlist_track(playlist_id,ordinal,path,title,artist,added) VALUES(1001,0,?1,'Slot','Artist','2099-12-25')",[key]).unwrap();
    conn.execute("INSERT INTO native_inventory_root(playlist_id,generation,complete_generation,volume,online) VALUES(1001,1,1,'fixture',1)",[]).unwrap();
    conn.execute("INSERT INTO native_file(file_id,path,fingerprint,stamp,available) VALUES(1001,?1,'fixture',?2,1)",params![key,stamp]).unwrap();
    conn.execute(
        "INSERT INTO native_file_member(root_id,file_id,generation) VALUES(1001,1001,1)",
        [],
    )
    .unwrap();
    let metadata = serde_json::to_string(&tags(None)).unwrap();
    conn.execute(
        "INSERT INTO local_tag_cache(path,bytes,modified,native_metadata,native_stamp)
        VALUES(?1,11,'fixture',?2,printf('11:fixture:%s',?3))",
        params![key, metadata, stamp],
    )
    .unwrap();
    let r = db.native_edition_availability(EDITION).unwrap().unwrap();
    assert_eq!(
        (r.availability, r.present, r.total),
        (Availability::Available, 1, Some(1))
    );
    assert_eq!(
        db.native_watch_local_paths(EDITION).unwrap(),
        vec![local.clone()]
    );
    std::fs::remove_file(&local).unwrap();
    std::fs::rename(&other, &local).unwrap();
    assert!(db.native_watch_local_paths(EDITION).unwrap().is_empty());
    let (replacement_stamp, _) = crate::storage::native_inventory::stamp::path(&local).unwrap();
    conn.execute(
        "UPDATE native_file SET stamp=?1 WHERE file_id=1001",
        [replacement_stamp],
    )
    .unwrap();
    let row = db.native_edition_availability(EDITION).unwrap().unwrap();
    assert_eq!(row.availability, Availability::Unverified);
    assert_eq!(row.present, 0);
}

#[test]
fn pending_playback_does_not_open_a_replacement_at_the_same_path() {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let local = dir.join("owned-local-fixture");
    let other = dir.join("another-local-fixture");
    std::fs::write(&local, b"fixture one").unwrap();
    std::fs::write(&other, b"fixture two").unwrap();
    let (observed, _) = crate::storage::native_inventory::stamp::path(&local).unwrap();
    assert_eq!(
        verified_paths(vec![(local.clone(), observed.clone())]),
        vec![local.clone()]
    );
    std::fs::remove_file(&local).unwrap();
    std::fs::rename(&other, &local).unwrap();
    assert!(verified_paths(vec![(local.clone(), observed)]).is_empty());
}

#[test]
fn canceled_lease_can_resume_without_accepting_delayed_completion() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(dir.path()).unwrap();
    db.set_native_watch(WatchKind::Artist, ARTIST, "Fixture artist", true)
        .unwrap();
    let tick = 2_000_000_000_000;
    let first = db.claim_native_watch(tick).unwrap().unwrap();
    db.cancel_native_watch(&first, tick + 10).unwrap();
    let next = db.claim_native_watch(tick + 10).unwrap().unwrap();
    assert!(
        !db.finish_native_watch(&first, tick + 10, &[obs(GROUP, "Delayed")], None, true)
            .unwrap()
    );
    assert!(
        db.finish_native_watch(&next, tick + 20, &[obs(GROUP, "Current")], None, true)
            .unwrap()
    );
    assert_eq!(db.native_watch_releases().unwrap()[0].title, "Current");
}
