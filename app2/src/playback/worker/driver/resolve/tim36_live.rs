use std::{
    env,
    process::Command,
    sync::{Mutex, OnceLock, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    model::{ContentVersion, MusicPage, ObjectKind, ObjectRef},
    music::{likes::LikeIdentity, sound},
    playback::{Playback, PlaybackPreferences, QueueEntry, SoundSource, SourcePriority, Status},
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{Credentials, ProviderId, catalog, live_tests::audio::stage5_profile},
    storage::{Account, Store},
};

use super::Candidate;

const YANDEX: ProviderId = ProviderId::YandexMusic;
const CHILD: &str = "MEDIADEKA_TIM36_PLAYBACK_CHILD";
const LIVE_TEST: &str =
    "playback::worker::driver::resolve::tim36_live::windows_tim36_confirmed_yandex_pair_starts";
const SEED: &str = "MEDIADEKA_TIM36_SEED_TRACK";
const CLEAN: &str = "MEDIADEKA_TIM36_CONFIRMED_CLEAN";
const EXPLICIT: &str = "MEDIADEKA_TIM36_CONFIRMED_EXPLICIT";
const START_REPORT: &str = "tim36_native_start";

static START: OnceLock<Mutex<Option<ObservedStart>>> = OnceLock::new();

#[derive(Debug)]
struct ObservedStart {
    generation: u64,
    recording: Option<(ProviderId, String)>,
    version: ContentVersion,
}

pub(in crate::playback::worker::driver) fn observe_start(
    generation: u64,
    candidate: &Candidate,
    version: ContentVersion,
) {
    let Some(sink) = START.get() else { return };
    let recording = match candidate {
        Candidate::Provider { provider, id, .. } => Some((*provider, id.clone())),
        Candidate::UncensoredYandex { id, .. } => Some((YANDEX, id.clone())),
        _ => None,
    };
    *sink.lock().unwrap() = Some(ObservedStart {
        generation,
        recording,
        version,
    });
}

#[test]
#[ignore = "reads one Yandex track and one search in a dedicated MEDIADEKA_SOUND_TEST_PROFILE"]
fn windows_tim36_discover_yandex_candidates() {
    let seed = reference_from_env(SEED);
    let isolated = stage5_profile();
    let store = Store::open(isolated.path()).expect("open copied metadata");
    let (account, credentials) = saved_yandex(&store);
    let cancelled = AtomicBool::new(false);
    let source = read(&seed, &credentials, &cancelled);
    let track = playable_row(&source).expect("available Yandex seed recording");
    let rating = source.content_version();
    if rating == ContentVersion::Unknown {
        println!(
            "{}",
            json!({"status":"seed_rating_unknown","seed":source.reference.url()})
        );
        return;
    }

    let query = format!("{} {}", source.title, track.artist);
    let rows = catalog::search(
        YANDEX,
        &credentials,
        &account.profile,
        ObjectKind::Track,
        &query,
        &cancelled,
    )
    .unwrap_or_else(|error| panic!("Yandex candidate search failed ({:?})", error.kind));
    let candidates: Vec<_> = rows
        .into_iter()
        .filter(|page| compatible_pair(&source, track, page))
        .filter_map(|page| page.reference.url())
        .take(5)
        .collect();
    println!(
        "{}",
        json!({
            "status": "candidates_require_confirmation",
            "seed": source.reference.url(),
            "seed_rating": rating,
            "candidates": candidates,
            "audio_opened": false,
        })
    );
}

#[test]
#[ignore = "requires a confirmed pair of available Yandex recordings and a dedicated MEDIADEKA_SOUND_TEST_PROFILE"]
fn windows_tim36_confirmed_yandex_pair_starts() {
    let clean = reference_from_env(CLEAN);
    let explicit = reference_from_env(EXPLICIT);
    assert_ne!(
        native_track(&clean.id),
        native_track(&explicit.id),
        "pair must contain two audio IDs"
    );
    let Some(child_root) = env::var_os(CHILD) else {
        let isolated = stage5_profile();
        let output = Command::new(env::current_exe().unwrap())
            .args([LIVE_TEST, "--exact", "--ignored", "--nocapture"])
            .env(CHILD, isolated.path())
            .env("MEDIADEKA_PROFILE_DIR", isolated.path())
            .env("MEDIADEKA_LOCALIZATION_CAPTURE", "1")
            .output()
            .expect("run the isolated native playback check");
        assert!(
            output.status.success(),
            "native playback check exited with {}",
            output.status
        );
        let report = native_start_report(&output.stdout)
            .expect("child emitted one confirmed native start report");
        println!("{report}");
        return;
    };
    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let root = std::path::PathBuf::from(child_root)
        .canonicalize()
        .expect("disposable profile");
    let scratch = env::temp_dir()
        .canonicalize()
        .expect("test scratch directory");
    assert_eq!(
        root.parent(),
        Some(scratch.as_path()),
        "the profile must be the temporary snapshot"
    );
    let configured = crate::profile::directory().unwrap().canonicalize().unwrap();
    assert_eq!(
        configured, root,
        "the native player must use the temporary snapshot"
    );
    let store = Store::open_default().expect("open copied metadata");
    let (account, credentials) = saved_yandex(&store);
    let cancelled = AtomicBool::new(false);
    let clean = read(&clean, &credentials, &cancelled);
    let explicit = read(&explicit, &credentials, &cancelled);
    let selected = playable_row(&clean).expect("available Clean recording");
    let alternate = playable_row(&explicit).expect("available Explicit recording");
    assert_eq!(clean.content_version(), ContentVersion::Clean);
    assert_eq!(explicit.content_version(), ContentVersion::Explicit);
    assert!(
        compatible_pair(&clean, selected, &explicit),
        "catalog data did not corroborate the confirmed pair"
    );

    let playlist = PlaylistKey::Source {
        provider: YANDEX,
        profile: Some(account.profile.id.clone()),
        id: crate::model::scoped_key(ObjectKind::Track, &selected.id),
    };
    let source = LikeIdentity::from_track(&playlist, selected).expect("exact Clean identity");
    let target = LikeIdentity::from_track(&playlist, alternate).expect("exact Explicit identity");
    store
        .remember_reviewed_track_confirmation(&source, &target, &account)
        .expect("stage the approved match in the disposable profile");
    for (row, page) in [(selected, &clean), (alternate, &explicit)] {
        assert!(
            store
                .save_music_snapshot(
                    YANDEX,
                    Some(&account),
                    &crate::model::region(),
                    &crate::model::scoped_key(ObjectKind::Track, &row.id),
                    page,
                )
                .expect("stage the verified catalog page")
        );
    }

    let first = QueueEntry {
        playlist,
        playlist_revision: None,
        recommendations: Vec::new(),
        index: 0,
        track: selected.clone(),
    };
    let second = QueueEntry {
        index: 1,
        ..first.clone()
    };
    START.set(Mutex::new(None)).expect("set the start observer");
    let mut player = Playback::new();
    player.set_playback_preferences(PlaybackPreferences {
        prefetch_count: 0,
        ..Default::default()
    });
    player.set_source_priority(
        SourcePriority::StrictProvider(YANDEX),
        Some(&account.profile.id),
    );
    player.set_prefer_uncensored(true);
    player.play(vec![first.clone(), second.clone()], 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let started = loop {
        player.poll();
        assert!(
            !matches!(player.status(), Status::Failed(_)),
            "the approved source failed to open"
        );
        if player.status() == &Status::Playing
            && player.position() > 0.02
            && let Some(started) = player.take_sound_started()
        {
            break started;
        }
        assert!(
            Instant::now() < deadline,
            "the native player did not start within 30 seconds"
        );
        thread::sleep(Duration::from_millis(10));
    };
    let observed = START
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .take()
        .expect("first decoder start");
    assert_eq!(observed.generation, started.generation);
    assert_eq!(observed.recording, Some((YANDEX, alternate.id.clone())));
    assert_eq!(observed.version, ContentVersion::Explicit);
    assert_eq!(started.source, SoundSource::Stream(YANDEX));
    assert!(started.entry == first && player.current() == Some(&first));
    assert!(player.queued(1).map(|(_, entry)| entry) == Some(&second));
    assert!(player.is_uncensored());
    assert_eq!(player.frame.output.as_deref(), Some("null"));
    let decoded = started
        .details
        .decoded_signal
        .expect("libmpv confirmed the decoded signal");
    let position = player.position();
    drop(player);

    println!(
        "{}",
        json!({
            "report": START_REPORT,
            "binding": "manually_confirmed_in_test_profile",
            "selected_recording": clean.reference.url(),
            "selected_version": ContentVersion::Clean,
            "started_recording": explicit.reference.url(),
            "started_version": observed.version,
            "source_provider": YANDEX.as_str(),
            "actual_source": started.source.label(),
            "decoded_sample_rate_hz": decoded.sample_rate_hz,
            "decoded_channels": decoded.channels,
            "position_seconds": position,
            "output":"null",
            "queue_preserved": true,
        })
    );
}

fn native_start_report(stdout: &[u8]) -> Option<Value> {
    let mut reports = stdout
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|value| value["report"] == START_REPORT);
    let report = reports.next()?;
    (reports.next().is_none()
        && report["started_version"] == "explicit"
        && report["source_provider"] == YANDEX.as_str()
        && report["output"] == "null"
        && report["queue_preserved"] == true
        && report["position_seconds"]
            .as_f64()
            .is_some_and(|position| position > 0.02))
    .then_some(report)
}

#[test]
fn tim36_requires_start_evidence_even_after_a_successful_child_exit() {
    let empty_run = b"running 0 tests\ntest result: ok. 0 passed\n";
    assert!(native_start_report(empty_run).is_none());
    let report = json!({
        "report": START_REPORT,
        "started_version": "explicit",
        "source_provider": YANDEX.as_str(),
        "output": "null",
        "queue_preserved": true,
        "position_seconds": 0.1,
    });
    let output = format!("running 1 test\n{report}\ntest result: ok. 1 passed\n");
    assert_eq!(native_start_report(output.as_bytes()), Some(report));
}

fn reference_from_env(variable: &str) -> ObjectRef {
    let id = env::var(variable)
        .unwrap_or_else(|_| panic!("set {variable} to the exact Yandex catalog ID"));
    ObjectRef::native(YANDEX, ObjectKind::Track, id)
        .unwrap_or_else(|| panic!("{variable} is not a Yandex track ID"))
}

fn saved_yandex(store: &Store) -> (Account, Credentials) {
    let account = store
        .preferred_account(YANDEX)
        .expect("read test account")
        .expect("saved Yandex account");
    let credentials = store
        .credentials(&account)
        .expect("read saved access")
        .expect("existing Yandex access");
    (account, credentials)
}

fn read(reference: &ObjectRef, credentials: &Credentials, cancelled: &AtomicBool) -> MusicPage {
    catalog::read(reference, Some(credentials), cancelled)
        .unwrap_or_else(|error| panic!("Yandex catalog read failed ({:?})", error.kind))
}

fn native_track(id: &str) -> &str {
    crate::model::reference::yandex_track_id(id)
}

fn playable_row(page: &MusicPage) -> Option<&PlaylistTrack> {
    page.tracks.first().filter(|row| {
        matches!(&row.media,
        Some(Media::Provider {provider: YANDEX, id}) if id == &row.id)
    })
}

fn compatible_pair(source: &MusicPage, row: &PlaylistTrack, alternate: &MusicPage) -> bool {
    if native_track(&source.reference.id) == native_track(&alternate.reference.id)
        || !matches!(
            (source.content_version(), alternate.content_version()),
            (ContentVersion::Clean, ContentVersion::Explicit)
                | (ContentVersion::Explicit, ContentVersion::Clean)
        )
        || !sound::compatible_version_row(row, source.content_version(), alternate)
    {
        return false;
    }
    let Some(other) = playable_row(alternate) else {
        return false;
    };
    row.artist_credits
        .iter()
        .filter_map(|credit| credit.reference.as_ref())
        .any(|reference| {
            other
                .artist_credits
                .iter()
                .any(|credit| credit.reference.as_ref() == Some(reference))
        })
}
