use std::{fs, io::ErrorKind, net::TcpListener, path::Path, sync::atomic::AtomicBool};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::{
    acquisition::{
        confirm_collection_offline, install_catalog, plan_collection_offline,
        preferences::QualityPreference, preview, revoke_catalog,
    },
    model::{ObjectKind, ObjectRef, ProviderId},
    playlist::{Media, PlaylistTrack},
    storage::Store,
};

use super::{FIRST, PIECE, SECOND};

fn spotify_track(number: u32) -> PlaylistTrack {
    let id = format!("{number:022}");
    PlaylistTrack {
        id: id.clone(),
        title: "Одинаковое название".into(),
        artist: "Синтетический артист".into(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: Some("Синтетический альбом".into()),
        album_ref: None,
        artwork: None,
        added: None,
        duration: None,
        media: Some(Media::Provider {
            provider: ProviderId::Spotify,
            id,
        }),
    }
}

fn witness() -> TcpListener {
    let peer = TcpListener::bind("127.0.0.1:0").unwrap();
    peer.set_nonblocking(true).unwrap();
    peer
}

fn assert_idle(peer: &TcpListener) {
    assert_eq!(peer.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn assert_no_queue(profile: &Path) {
    assert!(!profile.join("torrent-acquisition/journal.sqlite3").exists());
}

struct Offer<'a> {
    key: &'a str,
    track: &'a PlaylistTrack,
    audio: &'a [u8],
}

impl Offer<'_> {
    fn install_entry(&self, dir: &Path, peer: &TcpListener) -> Value {
        let path = format!("{}.flac", self.key);
        let info = format!(
            "d6:lengthi{}e4:name{}:{path}12:piece lengthi{PIECE}e6:pieces{}:",
            self.audio.len(),
            path.len(),
            self.audio.len().div_ceil(PIECE) * 20,
        );
        let mut info = info.into_bytes();
        for piece in self.audio.chunks(PIECE) {
            info.extend_from_slice(&Sha1::digest(piece));
        }
        info.extend_from_slice(b"7:privatei1ee");
        let hash = format!("{:x}", Sha1::digest(&info));
        let raw = [b"d4:info", info.as_slice(), b"e"].concat();
        let file = format!("{}.torrent", self.key);
        fs::write(dir.join(&file), &raw).unwrap();
        let recording = ObjectRef::native(
            ProviderId::Spotify,
            ObjectKind::Track,
            self.track.id.clone(),
        )
        .unwrap();
        json!({
            "source_id": self.key,
            "title": self.track.title,
            "artist": self.track.artist,
            "album": self.track.album,
            "info_hash": hash,
            "metainfo_sha256": format!("{:x}", Sha256::digest(&raw)),
            "metainfo_file": file,
            "peer": peer.local_addr().unwrap(),
            "rights": {"holder":"Fixture author","reference":"owner:generated-sine-fixtures",
                "download":true,"redistribution":true,"whole_torrent":true},
            "files": [{
                "index":0, "title":self.track.title, "bytes":self.audio.len(),
                "sha256":format!("{:x}", Sha256::digest(self.audio)), "version":"unknown",
                "audio_format":"flac", "provider_recording":recording,
            }],
        })
    }
}

fn install(profile: &Path, label: &str, peer: &TcpListener, offers: &[Offer<'_>]) -> String {
    let source = tempfile::tempdir().unwrap();
    let mut entries: Vec<_> = offers
        .iter()
        .map(|offer| offer.install_entry(source.path(), peer))
        .collect();
    for entry in &mut entries {
        let version = match entry["source_id"].as_str().unwrap() {
            "fixture-clean" => "clean",
            "fixture-explicit" => "explicit",
            _ => continue,
        };
        entry["files"][0]["version"] = json!(version);
    }
    let manifest = serde_json::to_vec(&json!({
        "schema": 1, "catalog_id": label, "entries": entries,
    }))
    .unwrap();
    let path = source.path().join("catalog.json");
    fs::write(&path, &manifest).unwrap();
    let pin = format!("{:x}", Sha256::digest(&manifest));
    assert_eq!(
        install_catalog(profile, &preview(&path).unwrap(), &pin)
            .unwrap()
            .pin,
        pin
    );
    pin
}

fn replace_metainfo(profile: &Path, pin: &str, source: &str) {
    let file = profile.join("torrent-source-catalogs/catalogs.sqlite3");
    let db = Connection::open(file).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE metainfo SET bytes = ?1 WHERE pin = ?2 AND source_id = ?3",
            params![b"invalid owned fixture".as_slice(), pin, source],
        )
        .unwrap(),
        1,
    );
}

#[test]
fn bulk_plan_counts_only_checked_offers_and_exact_recording_identity() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let peer = witness();
    let selected = spotify_track(1);
    let same_title_other_id = spotify_track(2);
    let mut same_track_id_other_provider = selected.clone();
    same_track_id_other_provider.media = Some(Media::Provider {
        provider: ProviderId::OpenSubsonic,
        id: selected.id.clone(),
    });
    let candidates: Vec<String> = (1..=9).map(|id| format!("candidate-{id:02}")).collect();
    let mut offers: Vec<_> = candidates[..8]
        .iter()
        .map(|candidate| Offer {
            key: candidate,
            track: &selected,
            audio: SECOND,
        })
        .collect();
    offers.push(Offer {
        key: &candidates[8],
        track: &selected,
        audio: FIRST,
    });
    let pin = install(path, "nine-candidate-fixture", &peer, &offers);
    assert!(FIRST.len() < SECOND.len());
    replace_metainfo(path, &pin, &candidates[8]);
    let requested = [
        selected.clone(),
        selected,
        same_title_other_id,
        same_track_id_other_provider,
    ];
    let plan = plan_collection_offline(
        path,
        &requested,
        QualityPreference::SpaceSaver,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(plan.ready, 1);
    assert_eq!(plan.local, 0);
    assert_eq!(plan.unavailable, 2);
    assert_eq!(plan.estimated_bytes, SECOND.len() as u64);
    assert!(confirm_collection_offline(path, &plan, false).is_err());
    let other = tempfile::tempdir().unwrap();
    assert!(confirm_collection_offline(other.path(), &plan, true).is_err());
    assert_no_queue(other.path());
    assert_no_queue(path);
    assert_idle(&peer);

    for candidate in &candidates[..8] {
        replace_metainfo(path, &pin, candidate);
    }
    let empty = plan_collection_offline(
        path,
        &requested,
        QualityPreference::SpaceSaver,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!((empty.local, empty.ready, empty.unavailable), (0, 0, 3));
    assert_eq!(empty.estimated_bytes, 0);
    assert_no_queue(path);
    assert_idle(&peer);
}

#[test]
fn bulk_plan_does_not_choose_between_conflicting_version_claims() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let peer = witness();
    let track = spotify_track(31);
    install(
        path,
        "conflicting-version-fixture",
        &peer,
        &[
            Offer {
                key: "fixture-clean",
                track: &track,
                audio: FIRST,
            },
            Offer {
                key: "fixture-explicit",
                track: &track,
                audio: SECOND,
            },
        ],
    );
    for policy in [QualityPreference::Maximum, QualityPreference::SpaceSaver] {
        let plan = plan_collection_offline(
            path,
            std::slice::from_ref(&track),
            policy,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!((plan.local, plan.ready, plan.unavailable), (0, 0, 1));
        assert_eq!(plan.estimated_bytes, 0);
    }
    assert_idle(&peer);
    assert_no_queue(path);
}

#[test]
fn bulk_plan_treats_only_live_indexed_local_files_as_available() {
    let profile = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let folder = media.path().join("library");
    fs::create_dir(&folder).unwrap();
    let live = folder.join("live.flac");
    let removed = folder.join("removed.flac");
    fs::write(&live, FIRST).unwrap();
    fs::write(&removed, SECOND).unwrap();
    let stop = AtomicBool::new(false);
    let store = Store::open(profile.path()).unwrap();
    let (playlist, _) = store.connect_local_folder(&folder, &stop, |_| {}).unwrap();
    let mut tracks = store.local_playlist(playlist).unwrap().unwrap().tracks;
    assert_eq!(tracks.len(), 2);
    tracks.push(tracks[0].clone());
    fs::remove_file(removed).unwrap();
    let plan = plan_collection_offline(profile.path(), &tracks, QualityPreference::Maximum, &stop)
        .unwrap();
    assert_eq!(plan.local, 1);
    assert_eq!(plan.ready, 0);
    assert_eq!(plan.unavailable, 1);
    assert_eq!(plan.estimated_bytes, 0);
    assert_no_queue(profile.path());
}

#[test]
fn bulk_confirmation_revalidates_each_grant_and_does_not_duplicate_jobs() {
    use crate::acquisition::{Action, JobState, command, snapshot};

    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let peer = witness();
    let revoked_peer = witness();
    let retained = spotify_track(11);
    let revoked = spotify_track(12);
    install(
        path,
        "retained-collection-source",
        &peer,
        &[Offer {
            key: "retained",
            track: &retained,
            audio: FIRST,
        }],
    );
    let pin = install(
        path,
        "revoked-collection-source",
        &revoked_peer,
        &[Offer {
            key: "revoked",
            track: &revoked,
            audio: SECOND,
        }],
    );
    let plan = plan_collection_offline(
        path,
        &[retained, revoked],
        QualityPreference::Maximum,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!((plan.local, plan.ready, plan.unavailable), (0, 2, 0));
    assert_eq!(plan.estimated_bytes, (FIRST.len() + SECOND.len()) as u64);
    assert!(confirm_collection_offline(path, &plan, false).is_err());
    assert_idle(&peer);
    assert_idle(&revoked_peer);
    assert_no_queue(path);

    revoke_catalog(path, &pin).unwrap();
    let result = confirm_collection_offline(path, &plan, true).unwrap();
    let [id] = result.queued.as_slice() else {
        panic!("one grant remains valid after confirmation");
    };
    assert_eq!(result.skipped, 1);
    assert_eq!(result.existing, 0);
    assert!(!result.needs_attention);
    command(path, *id, Action::Pause).unwrap();
    let repeated = confirm_collection_offline(path, &plan, true).unwrap();
    assert!(repeated.queued.is_empty());
    assert_eq!((repeated.existing, repeated.skipped), (1, 1));
    assert!(!repeated.needs_attention);
    let jobs = snapshot(path).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].id, *id);
    assert_eq!(jobs[0].bytes, FIRST.len() as u64);
    assert_eq!(jobs[0].state, JobState::Paused);
    assert_idle(&revoked_peer);
    command(path, *id, Action::Cancel).unwrap();
}

#[cfg(not(any(
    all(target_os = "linux", feature = "bundled-torrent-worker"),
    all(
        target_os = "windows",
        target_arch = "x86_64",
        feature = "windows-torrent-worker"
    )
)))]
#[test]
#[ignore = "requires bundled libmpv for the authored FLAC; use isolated native audio stand"]
fn bulk_replan_reuses_an_exact_verified_original_until_the_file_disappears() {
    use super::{connection, serve, thread, wait};
    use crate::acquisition::{JobState, playable, snapshot};

    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let peer = witness();
    let recording = spotify_track(21);
    let pin = install(
        path,
        "recently-imported",
        &peer,
        &[Offer {
            key: "offline",
            track: &recording,
            audio: FIRST,
        }],
    );
    let plan_for = |quality| {
        plan_collection_offline(
            path,
            std::slice::from_ref(&recording),
            quality,
            &AtomicBool::new(false),
        )
        .unwrap()
    };
    let pending = plan_for(QualityPreference::Maximum);
    assert_eq!(
        (pending.local, pending.ready, pending.unavailable),
        (0, 1, 0)
    );
    assert_no_queue(path);
    let (catalog, _) = crate::acquisition::sources::load_catalog(path, &pin).unwrap();
    let hash = catalog.entries()[0].info_hash.clone();
    let seed = thread::spawn(move || {
        serve(connection(&peer), FIRST, &hash, false, |_, _| true).unwrap();
    });
    let accepted = confirm_collection_offline(path, &pending, true).unwrap();
    let [id] = accepted.queued.as_slice() else {
        panic!("one checked source should reach the existing queue");
    };
    wait(path, *id, JobState::Imported);
    seed.join().unwrap();

    let local = playable(path, *id).unwrap();
    let file = std::path::PathBuf::from(local.library_file().unwrap());
    assert_eq!(fs::read(&file).unwrap(), FIRST);
    for mode in [QualityPreference::Ask, QualityPreference::Maximum] {
        let plan = plan_for(mode);
        assert_eq!((plan.local, plan.ready, plan.unavailable), (1, 0, 0));
        assert_eq!(plan.estimated_bytes, 0);
    }
    let repeated = confirm_collection_offline(path, &pending, true).unwrap();
    assert!(repeated.queued.is_empty());
    assert_eq!((repeated.existing, repeated.skipped), (0, 1));
    assert_eq!(snapshot(path).unwrap().len(), 1);
    fs::remove_file(file).unwrap();
    let missing = plan_for(QualityPreference::Maximum);
    assert_eq!(
        (missing.local, missing.ready, missing.unavailable),
        (0, 1, 0)
    );
    assert_eq!(missing.estimated_bytes, FIRST.len() as u64);
}
