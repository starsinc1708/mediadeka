use std::{
    env, io,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use lofty::{
    config::WriteOptions,
    tag::{ItemKey, Tag, TagExt, TagType},
};
use serde_json::json;

use crate::{
    model::{ContentVersion, MusicPage, ObjectKind, ObjectRef},
    music::likes::LikeIdentity,
    playback::{Playback, QueueEntry, SoundSource, SourceKey, Status, available_sources},
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{Capabilities, Credentials, Profile, ProviderId, Session, yandex::test_server},
    storage::Store,
    ui::MainView,
};

const CHILD: &str = "MEDIADEKA_UNCENSORED_NATIVE_CHILD";
const TEST: &str = "playback::worker::driver::resolve::uncensored_native::windows_uncensored_playback_keeps_queue_and_requires_manual_clean";
const PROFILE: &str = "74371";
const ORIGINAL: &str = "149360077";
const ALTERNATE: &str = "149665384";
const NEXT: &str = "149360078";
const SPOTIFY_CLEAN: &str = "0000000000000000000001";

#[test]
#[ignore = "requires libmpv and isolated loopback audio fixtures"]
fn windows_uncensored_playback_keeps_queue_and_requires_manual_clean() {
    let Ok(scenario) = env::var(CHILD) else {
        for scenario in [
            "disabled",
            "replacement",
            "unavailable",
            "ordered",
            "original",
            "cross-provider",
            "same-title-unreviewed",
            "local-first",
            "local-clean-to-explicit",
            "badge",
        ] {
            let profile = tempfile::tempdir().unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .args([TEST, "--exact", "--ignored", "--nocapture"])
                .env(CHILD, scenario)
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .env("MEDIADEKA_LOCALIZATION_CAPTURE", "1")
                .status()
                .unwrap();
            assert!(status.success(), "{scenario}: {status}");
        }
        return;
    };

    let store = Store::open_default().unwrap();
    let account = ScopedAccount::seed(store);
    let fixture = Server::start(scenario == "unavailable");
    let first = match scenario.as_str() {
        "cross-provider" | "same-title-unreviewed" => {
            cross_provider_entry(&account.0, scenario == "cross-provider")
        }
        "local-first" => local_first_entry(&account.0),
        "local-clean-to-explicit" => {
            let local = local_entry(&account.0, "2", "Fixture edition (Clean)");
            review_yandex_alternative(&account.0, &local, true);
            local
        }
        _ => entry(0, ORIGINAL),
    };
    if scenario == "unavailable" {
        let provider = ProviderId::YandexMusic;
        let account_binding = account.0.account(provider, PROFILE).unwrap().unwrap();
        let reference = ObjectRef::native(provider, ObjectKind::Track, ORIGINAL.into()).unwrap();
        let old_page = MusicPage::new(reference, first.track.title.clone());
        assert!(
            account
                .0
                .save_music_snapshot(
                    provider,
                    Some(&account_binding),
                    &crate::model::region(),
                    &format!("track:{ORIGINAL}"),
                    &old_page,
                )
                .unwrap()
        );
    }
    if scenario == "badge" {
        MainView::verify_uncensored_badge_for_capture([entry(0, ORIGINAL), entry(1, NEXT)]);
        let requests = fixture.events.lock().unwrap();
        assert!(requests.contains(&Event::Media(ALTERNATE.into())));
        assert!(requests.contains(&Event::Media(NEXT.into())));
        assert!(!requests.contains(&Event::Media(ORIGINAL.into())));
        return;
    }

    let mut player = Playback::new();
    if scenario == "ordered" {
        player.set_source_priority(crate::playback::SourcePriority::Ordered, None);
    } else if scenario == "original" {
        player.set_source_priority(crate::playback::SourcePriority::Original, None);
    }
    player.set_prefer_uncensored(scenario != "disabled");
    let mut next = entry(1, NEXT);
    let next_source = if scenario == "cross-provider" {
        let path = account.0.directory().join("unmarked-next.wav");
        std::fs::write(&path, silent_wave(8_000)).unwrap();
        next.playlist = PlaylistKey::Local(0);
        next.track.media = Some(Media::File(path));
        SoundSource::LocalFile
    } else {
        SoundSource::Stream(ProviderId::YandexMusic)
    };
    player.play(vec![first.clone(), next], 0);
    if scenario == "same-title-unreviewed" {
        poll_until(&mut player, &fixture, |player| {
            matches!(player.status(), Status::Failed(error)
                if error.contains(crate::tr!("playback.uncensored-version-unavailable")))
        });
        assert!(fixture.events.lock().unwrap().is_empty());
        assert_eq!(player.current().unwrap().track.id, first.track.id);
        assert!(player.take_sound_started().is_none());
        return;
    }
    if scenario == "unavailable" {
        poll_until(&mut player, &fixture, |player| {
            matches!(
                player.status(),
                Status::Failed(error) if error.contains(crate::tr!("playback.uncensored-version-unavailable"))
            )
        });
        assert!(player.take_sound_started().is_none());
        assert!(
            !fixture
                .events
                .lock()
                .unwrap()
                .contains(&Event::Media(ORIGINAL.into()))
        );
        let option = available_sources(player.current().unwrap())
            .into_iter()
            .find(|option| {
                matches!(&option.key,
                    SourceKey::Provider { provider: ProviderId::YandexMusic, profile, id, .. }
                    if profile == PROFILE && id == ORIGINAL)
            })
            .expect("exact Clean source");
        assert!(
            option
                .label()
                .contains(crate::tr!("playback.version-clean"))
        );
        player.select_audio_option(option);
    }
    poll_until(&mut player, &fixture, |player| {
        player.status() == &Status::Playing && player.position() > 0.02
    });

    let alternate = matches!(
        scenario.as_str(),
        "replacement" | "ordered" | "original" | "cross-provider" | "local-clean-to-explicit"
    );
    let explicit = alternate || scenario == "local-first";
    let expected_source = if scenario == "local-first" {
        SoundSource::LocalFile
    } else {
        SoundSource::Stream(ProviderId::YandexMusic)
    };
    assert_eq!(player.is_uncensored(), explicit);
    assert_eq!(player.current().unwrap().track.id, first.track.id);
    assert_eq!(
        player.current().unwrap().track.title,
        "Original queue title"
    );
    assert_eq!(player.queued(1).unwrap().1.track.id, NEXT);
    let started = player.take_sound_started().unwrap();
    assert_eq!(player.generation(), started.generation);
    assert_eq!(started.entry.track.id, first.track.id);
    assert_eq!(started.source, expected_source);
    let sample_rate = if explicit { 16_000 } else { 8_000 };
    assert_eq!(
        started.details.quality.as_ref().unwrap().sample_rate_hz,
        sample_rate
    );
    let decoded = started.details.decoded_signal.as_ref().unwrap();
    assert_eq!((decoded.sample_rate_hz, decoded.channels), (sample_rate, 1));
    assert!(started.details.output_signal.is_some());
    let requests = fixture.events.lock().unwrap().clone();
    assert_eq!(
        requests.contains(&Event::Media(ALTERNATE.into())),
        alternate || scenario == "unavailable"
    );
    assert_eq!(
        requests.contains(&Event::Media(ORIGINAL.into())),
        matches!(scenario.as_str(), "disabled" | "unavailable")
    );
    if scenario == "unavailable" {
        let first = requests
            .iter()
            .position(|event| *event == Event::Media(ALTERNATE.into()));
        let fallback = requests
            .iter()
            .position(|event| *event == Event::Media(ORIGINAL.into()));
        assert!(first.unwrap() < fallback.unwrap());
    }
    assert_eq!(player.sound_source(), Some(&expected_source));
    let revision = player.queue_revision();
    if scenario == "disabled" {
        player.toggle_pause();
        poll_until(&mut player, &fixture, |player| {
            player.status() == &Status::Paused
        });
        let position = player.position();
        let option = available_sources(player.current().unwrap())
            .into_iter()
            .find(|option| {
                matches!(&option.key,
                    SourceKey::Provider { provider: ProviderId::YandexMusic, profile, id, .. }
                    if profile == PROFILE && id == ORIGINAL)
            })
            .expect("exact Yandex source");
        player.select_audio_option(option);
        poll_until(&mut player, &fixture, |player| {
            player.status() == &Status::Paused && player.loaded_sound_source().is_some()
        });
        assert!((player.position() - position).abs() < 0.25);
        assert_eq!(player.queue_revision(), revision);
        assert!(player.take_sound_started().is_none());
        player.toggle_pause();
        poll_until(&mut player, &fixture, |player| {
            player.status() == &Status::Playing
        });
        assert_eq!(
            player.take_sound_started().unwrap().source,
            SoundSource::Stream(ProviderId::YandexMusic)
        );
    }
    player.next();
    poll_until(&mut player, &fixture, |player| {
        player.current().is_some_and(|entry| entry.track.id == NEXT)
            && player.status() == &Status::Playing
            && player.position() > 0.02
    });
    assert!(!player.is_uncensored());
    assert_eq!(player.sound_source(), Some(&next_source));
    assert_eq!(player.queued(0).unwrap().1.track.id, first.track.id);
    println!(
        "{}",
        json!({
            "scenario": scenario,
            "original_queue_entry": first.track.id,
            "next_queue_entry": NEXT,
            "explicit_started": explicit,
            "first_source": expected_source.label(),
            "next_source": next_source.label(),
            "played_after_next": player.position(),
            "old_queue_revision": revision,
            "audio_requests": requests.iter().filter_map(|event| match event {
                Event::Media(id) => Some(id.as_str()),
                Event::Catalog(_) => None,
            }).collect::<Vec<_>>(),
        })
    );

    drop(player);
    drop(fixture);
    drop(account);
}

fn cross_provider_entry(store: &Store, reviewed: bool) -> QueueEntry {
    let mut entry = entry(0, SPOTIFY_CLEAN);
    let provider = ProviderId::Spotify;
    entry.playlist = PlaylistKey::Source {
        provider,
        profile: None,
        id: "fixture".into(),
    };
    entry.track.media = Some(Media::Provider {
        provider,
        id: SPOTIFY_CLEAN.into(),
    });
    entry.track.album = Some("Fixture edition (Clean)".into());
    entry.track.album_ref =
        ObjectRef::native(provider, ObjectKind::Album, "0000000000000000000002".into());
    let reference = ObjectRef::native(provider, ObjectKind::Track, SPOTIFY_CLEAN.into()).unwrap();
    let mut page = MusicPage::new(reference, entry.track.title.clone());
    page.content_version = Some(ContentVersion::Clean);
    page.tracks.push(entry.track.clone());
    assert!(
        store
            .save_music_snapshot(
                provider,
                None,
                &crate::model::region(),
                &format!("track:{SPOTIFY_CLEAN}"),
                &page,
            )
            .unwrap()
    );
    review_yandex_alternative(store, &entry, reviewed);
    entry
}

fn review_yandex_alternative(store: &Store, entry: &QueueEntry, reviewed: bool) {
    let source = LikeIdentity::from_track(&entry.playlist, &entry.track).unwrap();
    let target = LikeIdentity {
        provider: Some(ProviderId::YandexMusic),
        profile: Some(PROFILE.into()),
        id: format!("{ALTERNATE}:73"),
    };
    let account = store
        .account(ProviderId::YandexMusic, PROFILE)
        .unwrap()
        .unwrap();
    store
        .remember_track_confirmation(&source, &target, &account)
        .unwrap();
    assert!(store.reviewed_track_pairs_for(&source).unwrap().is_empty());
    if reviewed {
        store
            .remember_reviewed_track_confirmation(&source, &target, &account)
            .unwrap();
        store
            .remember_track_confirmation(&source, &target, &account)
            .unwrap();
        assert_eq!(
            store.reviewed_track_pairs_for(&source).unwrap(),
            [(source, target)]
        );
    }
}

fn local_first_entry(store: &Store) -> QueueEntry {
    let mut entry = entry(0, ORIGINAL);
    entry.track.album = Some("Fixture edition".into());
    let local = local_entry(store, "1", "Fixture edition");
    let source = LikeIdentity::from_track(&local.playlist, &local.track).unwrap();
    let target = LikeIdentity::from_track(&entry.playlist, &entry.track).unwrap();
    let account = store
        .account(ProviderId::YandexMusic, PROFILE)
        .unwrap()
        .unwrap();
    store
        .remember_reviewed_track_confirmation(&source, &target, &account)
        .unwrap();
    entry
}

fn local_entry(store: &Store, rating: &str, album: &str) -> QueueEntry {
    let folder = store.directory().join("owned");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("explicit.wav");
    std::fs::write(&path, silent_wave(16_000)).unwrap();
    let mut tag = Tag::new(TagType::Id3v2);
    tag.insert_text(ItemKey::TrackTitle, "Original queue title".into());
    tag.insert_text(ItemKey::TrackArtist, "Synthetic artist".into());
    tag.insert_text(ItemKey::AlbumTitle, album.into());
    tag.insert_text(ItemKey::ParentalAdvisory, rating.into());
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    let cancelled = AtomicBool::new(false);
    let (playlist, _) = store
        .connect_local_folder(&folder, &cancelled, |_| {})
        .unwrap();
    let file = store
        .local_playlist(playlist)
        .unwrap()
        .unwrap()
        .tracks
        .remove(0);
    QueueEntry {
        playlist: PlaylistKey::Local(playlist),
        track: file,
        ..entry(0, ORIGINAL)
    }
}

fn entry(index: usize, id: &str) -> QueueEntry {
    QueueEntry {
        playlist: PlaylistKey::Source {
            provider: ProviderId::YandexMusic,
            id: format!("{PROFILE}:880"),
            profile: Some(PROFILE.into()),
        },
        playlist_revision: None,
        recommendations: Vec::new(),
        index,
        track: PlaylistTrack {
            id: id.into(),
            title: "Original queue title".into(),
            artist: "Synthetic artist".into(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album: None,
            album_ref: None,
            artwork: None,
            added: None,
            duration: Some(5),
            media: Some(Media::Provider {
                provider: ProviderId::YandexMusic,
                id: id.into(),
            }),
        },
    }
}

fn poll_until(player: &mut Playback, fixture: &Server, ready: impl Fn(&Playback) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(14);
    loop {
        player.poll();
        if ready(player) {
            return;
        }
        assert!(
            Instant::now() < deadline && !matches!(player.status(), Status::Failed(_)),
            "status={:?}, position={:.3}, reason={:?}, fixture requests={:?}",
            player.status(),
            player.position(),
            player.sound_details().reason,
            fixture.events.lock().unwrap().as_slice(),
        );
        thread::sleep(Duration::from_millis(15));
    }
}

struct ScopedAccount(Store);

impl ScopedAccount {
    fn seed(store: Store) -> Self {
        store
            .connect_account(
                &Session {
                    provider: ProviderId::YandexMusic,
                    profile: Profile {
                        id: PROFILE.into(),
                        name: "Synthetic version fixture".into(),
                    },
                    credentials: Credentials::YandexMusic {
                        access_token: "fixture-yandex-uncensored".into(),
                        refresh_token: None,
                        access_expires_at: None,
                    },
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: true,
                    },
                },
                || Some(()),
                || {},
            )
            .unwrap()
            .unwrap();
        Self(store)
    }
}

impl Drop for ScopedAccount {
    fn drop(&mut self) {
        let _ = self
            .0
            .disconnect_account(ProviderId::YandexMusic, PROFILE, || Some(()));
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    Catalog(String),
    Media(String),
}

struct Server {
    events: Arc<Mutex<Vec<Event>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn start(reject_replacement: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        test_server::use_loopback(address);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let wave = silent_wave(8_000);
        let explicit_wave = silent_wave(16_000);
        let worker = thread::spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((socket, _)) => answer(
                        socket,
                        address,
                        &seen,
                        &wave,
                        &explicit_wave,
                        reject_replacement,
                    ),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(4))
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        });
        Self {
            events,
            stop,
            worker: Some(worker),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let joined = self.worker.take().unwrap().join();
        if !thread::panicking() {
            joined.unwrap();
        }
    }
}

fn answer(
    mut socket: TcpStream,
    server: SocketAddr,
    events: &Mutex<Vec<Event>>,
    wave: &[u8],
    explicit_wave: &[u8],
    reject_replacement: bool,
) {
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(&socket);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or_default() == 0 {
        return;
    }
    let Some(path) = line.split_whitespace().nth(1) else {
        return;
    };
    let url = url::Url::parse(&format!("http://{server}{path}")).unwrap();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or_default() == 0 || line.trim().is_empty() {
            break;
        }
    }
    if let Some(id) = url
        .path()
        .strip_prefix("/media/")
        .and_then(|path| path.strip_suffix(".wav"))
    {
        events.lock().unwrap().push(Event::Media(id.into()));
        if id == ALTERNATE && reject_replacement {
            reply(
                &mut socket,
                "404 Not Found",
                "text/plain",
                b"fixture unavailable",
            );
        } else {
            reply(
                &mut socket,
                "200 OK",
                "audio/wav",
                if id == ALTERNATE { explicit_wave } else { wave },
            );
        }
        return;
    }

    let body = match url.path() {
        "/account/status" => json!({"result":{"account":{"uid":74371},"plus":{"hasPlus":true}}}),
        "/tracks/149360077" => {
            json!({"result":[{"id":149360077,"title":"Original queue title","explicit":false}]})
        }
        "/tracks/149665384:73" => json!({"result":[{
            "id":149665384, "title":"Original queue title", "explicit":true, "durationMs":5000,
            "artists":[{"name":"Synthetic artist"}],
            "albums":[{"id":73,"title":"Fixture edition (Explicit)"}]
        }]}),
        "/get-file-info" => {
            let id = url
                .query_pairs()
                .find(|(key, _)| key == "trackId")
                .unwrap()
                .1;
            events.lock().unwrap().push(Event::Catalog(id.to_string()));
            json!({"result":{"downloadInfo":{"codec":"mp3","transport":"raw","preview":false,
                  "url":format!("http://{server}/media/{id}.wav")}}})
        }
        _ => {
            reply(
                &mut socket,
                "404 Not Found",
                "text/plain",
                b"fixture route absent",
            );
            return;
        }
    };
    reply(
        &mut socket,
        "200 OK",
        "application/json",
        body.to_string().as_bytes(),
    );
}

fn reply(socket: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let _ = write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len(),
    )
    .and_then(|_| socket.write_all(body));
}

fn silent_wave(rate: u32) -> Vec<u8> {
    let data = rate * 2 * 5;
    let mut wave = Vec::new();
    wave.extend_from_slice(b"RIFF");
    wave.extend_from_slice(&(36 + data).to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16u32.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&rate.to_le_bytes());
    wave.extend_from_slice(&(rate * 2).to_le_bytes());
    wave.extend_from_slice(&2u16.to_le_bytes());
    wave.extend_from_slice(&16u16.to_le_bytes());
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&data.to_le_bytes());
    wave.resize(44 + data as usize, 0);
    wave
}
