use std::path::Path;

use crate::{
    music::likes::LikeIdentity,
    playback::{
        QueueEntry, QueueResume, QueueResumePlan, Repeat, SourcePriority,
        queue_resume::{QueueResumeProgress, ResumeEntry},
    },
};

use super::{
    Capabilities, Credentials, Fixture, Media, Playback, PlaylistKey, Profile, ProviderId, Request,
    Session, SoundSource, Status, Store, env, fixture_account, fs, json, poll_until, stream_entry,
};

const ORIGINAL: usize = 201;
const ALTERNATE: usize = 103;
const POSITION_MS: u64 = 1235;

#[test]
#[ignore = "requires isolated loopback fixtures, a disposable profile and libmpv null output"]
fn strict_refusal_then_explicit_fallback_preserves_queue_and_history() {
    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let profile = env::var_os("MEDIADEKA_PROFILE_DIR").expect("disposable profile");
    let profile = Path::new(&profile);
    assert!(profile.read_dir().unwrap().next().is_none());
    let audio = fs::read(env::var_os("MEDIADEKA_PREFETCH_STREAM_FIXTURE").unwrap()).unwrap();
    let fixture = Fixture::start(audio);
    let yandex = fixture_account();
    let store = &yandex.0;
    let jellyfin = JellyfinAccount::connect(store, fixture.address);
    let transport = store
        .account(ProviderId::YandexMusic, super::PROFILE)
        .unwrap()
        .unwrap();

    let mut item = stream_entry(7);
    item.track.id = format!("{ORIGINAL:032}");
    item.track.title = "Synthetic original catalog title".into();
    item.track.duration = Some(12);
    item.track.media = Some(Media::Provider {
        provider: ProviderId::Jellyfin,
        id: item.track.id.clone(),
    });
    item.playlist = PlaylistKey::Source {
        provider: ProviderId::Jellyfin,
        profile: Some(jellyfin.id.clone()),
        id: "fixture-playlist".into(),
    };
    item.playlist_revision = Some(17);
    let origin = LikeIdentity::from_track(&item.playlist, &item.track).unwrap();
    let alternate = LikeIdentity {
        provider: Some(ProviderId::YandexMusic),
        profile: Some(transport.profile.id.clone()),
        id: ALTERNATE.to_string(),
    };
    store
        .remember_track_confirmation(&origin, &alternate, &transport)
        .unwrap();

    let entries = [3, 7, 9].map(|index| ResumeEntry {
        entry: QueueEntry {
            index,
            ..item.clone()
        },
        autoplay: false,
    });
    let resume = QueueResume {
        plan: QueueResumePlan::new(Vec::from(entries), vec![0, 1, 2], false, 0, 0),
        progress: QueueResumeProgress {
            current: Some(1),
            position_ms: POSITION_MS,
            repeat: Repeat::Off,
        },
    };
    let position = POSITION_MS as f64 / 1000.;
    let mut player = Playback::new();
    player.set_source_priority(
        SourcePriority::StrictProvider(ProviderId::Jellyfin),
        Some(&jellyfin.id),
    );
    player.restore_queue(resume);
    let queue = queue_items(&player);
    let revision = player.queue_revision();
    let replacement = player.queue_replacement_revision();
    let assert_original_queue = |p: &Playback| {
        assert_eq!(queue_items(p), queue);
        assert_eq!(p.queue_revision(), revision);
        assert_eq!(p.queue_replacement_revision(), replacement);
        assert_eq!(p.current_index(), Some(1));
        assert!(p.current() == Some(&item));
    };

    player.toggle_pause();
    poll_until(&mut player, "strict Jellyfin refusal", strict_failed);
    assert_original_queue(&player);
    assert_eq!(player.position(), position);
    let Status::Failed(refusal) = player.status().clone() else {
        panic!("strict failure reason");
    };
    assert!(refusal.contains(ProviderId::Jellyfin.display_name()));
    assert!(player.sound_source().is_none());
    assert!(player.take_sound_started().is_none());
    assert!(player.take_listening_checkpoints().is_empty());
    assert!(store.listening_history().unwrap().is_empty());
    let strict_requests = fixture.requests.lock().unwrap().clone();
    assert!(!strict_requests.is_empty());
    assert!(
        strict_requests
            .iter()
            .all(|request| *request == Request::UnavailableJellyfin(ORIGINAL))
    );

    player.retry_audio_automatically_once();
    poll_until(&mut player, "explicit automatic retry", |p| {
        p.status() == &Status::Playing && p.position() >= position
    });
    let resumed = player.position();
    assert!((resumed - position).abs() < 0.3);
    assert_original_queue(&player);
    assert_eq!(player.observed_audio_output(), Some("null"));
    assert_eq!(
        player.sound_source(),
        Some(&SoundSource::Stream(ProviderId::YandexMusic))
    );
    let started = player.take_sound_started().expect("actual Yandex sound");
    assert!(started.entry == item);
    assert_eq!(started.source, SoundSource::Stream(ProviderId::YandexMusic));
    assert!(started.details.decoded_signal.is_some());
    assert!(player.take_sound_started().is_none());
    store.record_sound(&started).unwrap();

    poll_until(&mut player, "measure advancing audio", |p| {
        p.position() > position + 0.8
    });
    let stopped = player.checkpoint_listening().expect("active worker");
    assert!(matches!(stopped.recv_blocking(), Ok(Ok(()))));
    let checkpoints = player.take_listening_checkpoints();
    assert!(!checkpoints.is_empty());
    assert!(checkpoints.iter().all(|row| {
        row.playlist == item.playlist
            && row.track == item.track
            && row.account.as_ref() == Some(&transport)
            && row.metadata_account.as_ref().is_some_and(|account| {
                account.provider == ProviderId::Jellyfin && account.profile.id == jellyfin.id
            })
    }));
    store.write_listening_stats(&checkpoints).unwrap();
    let reopened = Store::open(profile).unwrap();
    let history = reopened.listening_history().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].key, item.playlist);
    assert_eq!(history[0].track, item.track);
    assert_eq!(history[0].source, started.source);
    let mut persisted = started.details.clone();
    assert!(persisted.audio_profile.take().is_some());
    assert_eq!(history[0].details, persisted);
    let db = rusqlite::Connection::open(profile.join("mediadeka.sqlite3")).unwrap();
    let (audio_provider, audio_account, metadata_provider, metadata_account, measured_ms): (String, String, String, String, i64) = db.query_row(
        "SELECT transport_provider, transport_profile, metadata_provider, metadata_profile, listened_ms
         FROM listening_stats_play JOIN listening_stats_day USING (play_id)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
    ).unwrap();
    assert_eq!(
        (audio_provider.as_str(), audio_account.as_str()),
        (
            ProviderId::YandexMusic.as_str(),
            transport.profile.id.as_str()
        )
    );
    assert_eq!(
        (metadata_provider.as_str(), metadata_account.as_str()),
        (ProviderId::Jellyfin.as_str(), jellyfin.id.as_str())
    );
    assert!(measured_ms > 0);

    let fallback_requests = fixture.requests.lock().unwrap().clone();
    assert!(
        fallback_requests[strict_requests.len()..]
            .ends_with(&[Request::Source(ALTERNATE), Request::Media(ALTERNATE)])
    );
    player.release_listening_checkpoint();
    player.play_queued(2);
    poll_until(&mut player, "next occurrence still strict", strict_failed);
    assert_eq!(player.current().unwrap().index, 9);
    assert!(player.take_sound_started().is_none());
    let final_requests = fixture.requests.lock().unwrap().clone();
    assert!(!final_requests[fallback_requests.len()..].is_empty());
    assert!(
        final_requests[fallback_requests.len()..]
            .iter()
            .all(|request| *request == Request::UnavailableJellyfin(ORIGINAL))
    );
    println!(
        "{}",
        json!({
            "strict_failure": refusal,
            "strict_requests": format!("{strict_requests:?}"),
            "all_requests": format!("{final_requests:?}"),
            "queue_revision": revision,
            "queue": queue,
            "position_seconds": {"strict": position, "explicit_retry": resumed},
            "output": "null",
            "history_rows": history.len(),
            "playlist_id": "fixture-playlist",
            "recording_id": history[0].track.id,
            "actual_audio_id": ALTERNATE,
            "actual_audio": [audio_provider, audio_account],
            "metadata": [metadata_provider, metadata_account],
            "measured_ms": measured_ms,
            "next_strict_occurrence": player.current().unwrap().index,
        })
    );
}

fn strict_failed(player: &Playback) -> bool {
    player.failed_strict_source() == Some(ProviderId::Jellyfin)
}

fn queue_items(player: &Playback) -> Vec<(String, usize, String)> {
    player
        .entries()
        .enumerate()
        .map(|(position, _)| {
            let (id, entry) = player.queued(position).unwrap();
            (format!("{id:?}"), entry.index, entry.track.id.clone())
        })
        .collect()
}

struct JellyfinAccount<'a> {
    store: &'a Store,
    id: String,
}

impl<'a> JellyfinAccount<'a> {
    fn connect(store: &'a Store, address: std::net::SocketAddr) -> Self {
        let server = format!("http://{address}");
        let id = format!("{server}/#fixture-metadata");
        store
            .connect_account(
                &Session {
                    provider: ProviderId::Jellyfin,
                    profile: Profile {
                        id: id.clone(),
                        name: "Fixture metadata profile".into(),
                    },
                    credentials: Credentials::Jellyfin {
                        server,
                        device: "strict-audio-fixture".into(),
                        access_token: "fixture-jellyfin-strict".into(),
                    },
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: false,
                    },
                },
                || Some(()),
                || {},
            )
            .unwrap()
            .unwrap();
        Self { store, id }
    }
}

impl Drop for JellyfinAccount<'_> {
    fn drop(&mut self) {
        let _ = self
            .store
            .disconnect_account(ProviderId::Jellyfin, &self.id, || Some(()));
    }
}
