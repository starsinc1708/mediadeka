use std::{
    env, fs,
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, InputEvent, KeyUpEvent, Keystroke, WindowHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_GETOBJECT};

use crate::{
    music::{
        CatalogBinding, CatalogId, ConfirmedLink, MusicPage, ObjectKind, ObjectRef, now, region,
        same_object,
    },
    playback::{SoundSource, Status},
    playlist::PlaylistTrack,
    providers::{Capabilities, Credentials, Profile, ProviderId, Session},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{Account, Store},
    telemetry,
    ui::{
        CaptureLayout, MainView, application, open_capture_window,
        workspace::{MusicTarget, Route},
    },
};

const TEST: &str = "ui::music::alternate_snapshot_native::confirmed_alternate_snapshot_preserves_native_navigation_and_playback";
const CHILD: &str = "MEDIADEKA_ALTERNATE_SNAPSHOT_CHILD";
const EVIDENCE: &str = "MEDIADEKA_ALTERNATE_SNAPSHOT_EVIDENCE";
const SOURCE: &str = "2a1b2c3d4e5f6g7h8i9jkl";
const ALTERNATE: &str = "86182741";
const CURRENT_PROFILE: &str = "69283141";
const HIDDEN_PROFILE: &str = "69283142";
const SPOTIFY_PROFILE: &str = "alternate-album-fixture";
const TITLE: &str = "Один подтверждённый релиз";
const HIDDEN_TITLE: &str = "Приватная карточка другого профиля";
const LATE_TITLE: &str = "Исходная карточка после отзыва";

#[test]
#[ignore = "uses a Windows GPUI window, libmpv, WASAPI, and a real local audio fixture"]
fn confirmed_alternate_snapshot_preserves_native_navigation_and_playback() {
    if env::var_os(CHILD).is_none() {
        let profile = tempfile::tempdir().unwrap();
        assert!(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", TEST, "--ignored", "--nocapture"])
                .env(CHILD, "1")
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .env("MEDIADEKA_GUI", "3")
                .env("MEDIADEKA_MUSIC_REGION", "RU")
                .env("HTTP_PROXY", "http://127.0.0.1:1")
                .env("HTTPS_PROXY", "http://127.0.0.1:1")
                .env("NO_PROXY", "127.0.0.1")
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let audio = PathBuf::from(env::var_os("MEDIADEKA_AUDIO_FIXTURE").expect("audio fixture"));
    let evidence = PathBuf::from(env::var_os(EVIDENCE).expect("acceptance output"));
    fs::create_dir_all(&evidence).unwrap();
    let store = Store::open_default().unwrap();
    let playlist = store
        .create_local_playlist("Offline alternative playback", &[audio])
        .unwrap();
    let (source, alternate) = seed(&store).unwrap();
    let result = Arc::new(Mutex::new(None));
    let outcome = result.clone();
    let fixture = store.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            let finished = async {
                let window = cx.update(|cx| {
                    open_capture_window(
                        cx,
                        CaptureLayout {
                            width: 1152.,
                            height: 736.,
                            reduced_motion: true,
                        },
                    )
                })?;
                check(
                    window, cx, &evidence, &fixture, playlist, &source, &alternate,
                )
                .await
            }
            .await;
            *outcome.lock().unwrap() = Some(finished);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    store
        .disconnect_account(ProviderId::YandexMusic, CURRENT_PROFILE, || Some(()))
        .unwrap();
    store
        .disconnect_account(ProviderId::Spotify, SPOTIFY_PROFILE, || Some(()))
        .unwrap();
    result.lock().unwrap().take().unwrap().unwrap();
}

fn album(provider: ProviderId, id: &str) -> MusicPage {
    let mut page = MusicPage::new(
        ObjectRef::native(provider, ObjectKind::Album, id.into()).unwrap(),
        TITLE.into(),
    );
    page.artists = vec!["Исполнитель стенда".into()];
    page.barcode = Some("012345678905".into());
    page.tracks.push(PlaylistTrack {
        id: "fixture-track".into(),
        title: "Запись стенда".into(),
        artist: page.artists[0].clone(),
        artists: Vec::new(),
        artist_credits: Vec::new(),
        album: Some(TITLE.into()),
        album_ref: Some(page.reference.clone()),
        artwork: None,
        added: None,
        duration: Some(30),
        media: None,
    });
    page
}

fn seed(store: &Store) -> gpui::Result<(MusicPage, MusicPage)> {
    let source = album(ProviderId::Spotify, SOURCE);
    let alternate = album(ProviderId::YandexMusic, ALTERNATE);
    let reason = same_object(&source, &alternate).unwrap();
    assert_eq!(reason, "UPC/EAN и треклист");
    let references = [source.reference.clone(), alternate.reference.clone()];
    let timestamp = now();
    let links = references.each_ref().map(|object| ConfirmedLink {
        platform: object.provider.as_str().into(),
        id: object.id.clone(),
        url: object.url().unwrap(),
        evidence: reason.into(),
        checked_at: timestamp,
    });
    let region = region();
    let lease = timestamp + 60;
    assert!(store.claim_music_match(&region, &source.reference, timestamp, lease)?);
    store.save_music_match(
        &region,
        &references,
        lease,
        i64::MAX as u64,
        &json!({"links":links}),
    )?;
    store.remember_music_aliases(&region, &source.reference, &links)?;
    assert!(store.save_music_snapshot(
        ProviderId::YandexMusic,
        None,
        &region,
        &format!("album:{ALTERNATE}"),
        &alternate
    )?);
    Ok((source, alternate))
}

async fn check(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    evidence: &Path,
    store: &Store,
    playlist: i64,
    source: &MusicPage,
    alternate: &MusicPage,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(main);
    raw.update(cx, |_, window, _| -> gpui::Result<()> {
        let handle = window.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("expected Win32").into());
        };
        unsafe { SendMessageW(handle.hwnd.get() as _, WM_GETOBJECT, 0, -25) };
        Ok(())
    })??;
    main.update(cx, |view, window, cx| {
        let startup = view.state.begin(Intent::Startup);
        assert!(view.state.finish(
            &startup,
            Screen::Home(HomeView {
                session: ActiveSession::Guest,
                content: HomeContent::Loading,
                accounts: Vec::new(),
                switch_issue: None,
            })
        ));
        view.open_local_playlist_for_capture(playlist, window, cx);
    })?;
    wait(cx, |cx| {
        Ok(main.update(cx, |view, _, _| view.playlist_status_for_capture())? == Some(Ok(1)))
    })
    .await?;
    press(raw, cx, "playlist-play", |node| {
        named(node, "playlist-play")
    })?;
    main.update(cx, |view, _, cx| {
        view.player.update(cx, |player, cx| {
            player.command(cx, |playback| playback.cycle_repeat())
        });
    })?;
    let before = loop_audio(main, cx, 0.05).await?;
    let network_before = telemetry::received().api_requests;
    let volume_before = volume(&frame(raw, cx, None)?);
    assert!(volume_before.is_number());

    for object in [&source.reference, &alternate.reference] {
        assert!(store.get_catalog_binding(&binding(object, None))?.is_none());
    }
    open_alias(main, cx, source)?;
    wait_page(main, cx, &alternate.reference, None).await?;
    let canonical = catalog_id(main, cx).await?;
    let visible = capture(raw, cx, evidence, "legacy-spotify-alias-public-yandex")?;
    assert!(
        nodes(&visible)
            .any(|node| named(node, "music-object-title") && node["aria"]["label"] == TITLE)
    );
    for object in [&source.reference, &alternate.reference] {
        assert_eq!(
            store.get_catalog_binding(&binding(object, None))?,
            Some(canonical.clone())
        );
    }
    assert_eq!(telemetry::received().api_requests - network_before, 0);

    open_alias(main, cx, alternate)?;
    wait_page(main, cx, &alternate.reference, None).await?;
    assert_eq!(catalog_id(main, cx).await?, canonical);
    capture(raw, cx, evidence, "native-yandex-alias-same-catalogue-id")?;
    history(raw, cx, "workspace-back")?;
    wait_playlist(main, cx).await?;
    capture(raw, cx, evidence, "back-skips-alias-duplicate")?;
    history(raw, cx, "workspace-forward")?;
    wait_page(main, cx, &alternate.reference, None).await?;
    assert_eq!(catalog_id(main, cx).await?, canonical);

    let session = Session {
        provider: ProviderId::YandexMusic,
        profile: Profile {
            id: CURRENT_PROFILE.into(),
            name: "Active fixture".into(),
        },
        credentials: Credentials::YandexMusic {
            access_token: "synthetic-cache-profile".into(),
            refresh_token: None,
            access_expires_at: None,
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: true,
        },
    };
    store.connect_account(&session, || Some(()), || {})?;
    let scope = store.preferred_account(ProviderId::YandexMusic)?.unwrap();
    let slot = format!("album:{ALTERNATE}");

    history(raw, cx, "workspace-back")?;
    wait_playlist(main, cx).await?;
    store.clear_catalog_snapshots()?;
    seed_hidden(store, alternate)?;
    history(raw, cx, "workspace-forward")?;
    wait_finished(main, cx).await?;
    assert_eq!(catalog_id(main, cx).await?, canonical);
    assert!(main.update(cx, |view, _, _| {
        view.music
            .object
            .as_ref()
            .is_some_and(|detail| detail.error.is_some() && detail.data.is_none())
    })?);
    assert_private_absent(&capture(raw, cx, evidence, "unselected-profile-not-shown")?);

    history(raw, cx, "workspace-back")?;
    wait_playlist(main, cx).await?;
    assert!(store.save_music_snapshot(
        ProviderId::YandexMusic,
        None,
        &region(),
        &slot,
        alternate
    )?);
    history(raw, cx, "workspace-forward")?;
    wait_page(main, cx, &alternate.reference, None).await?;
    assert_eq!(catalog_id(main, cx).await?, canonical);
    assert_private_absent(&capture(
        raw,
        cx,
        evidence,
        "public-alternate-with-active-profile",
    )?);

    history(raw, cx, "workspace-back")?;
    wait_playlist(main, cx).await?;
    assert!(store.save_music_snapshot(
        ProviderId::YandexMusic,
        Some(&scope),
        &region(),
        &slot,
        alternate
    )?);
    history(raw, cx, "workspace-forward")?;
    wait_page(main, cx, &alternate.reference, Some(CURRENT_PROFILE)).await?;
    wait_finished(main, cx).await?;
    assert_eq!(catalog_id(main, cx).await?, canonical);
    let scoped = capture(raw, cx, evidence, "confirmed-active-profile")?;
    assert_private_absent(&scoped);
    assert_eq!(volume_before, volume(&scoped));
    check_revoked_source(
        main,
        cx,
        evidence,
        store,
        (source, alternate),
        &scope,
        &canonical,
    )
    .await?;

    let after = loop_audio(main, cx, before.2 + 0.20).await?;
    assert_eq!((before.0, before.1), (after.0, after.1));
    fs::write(
        evidence.join("offline-alternate.json"),
        serde_json::to_vec_pretty(&json!({
            "requested": source.reference, "alternate": alternate.reference,
            "canonical_id": canonical,
            "legacy_proof": "UPC/EAN и треклист",
            "cache_only_old_alias_open": true, "back_skips_alias_duplicate": true,
            "local_audio_before_seconds": before.2, "local_audio_after_seconds": after.2,
            "queue_revision": after.0, "queue_length": after.1, "volume": volume_before,
            "unselected_profile_hidden": true, "active_snapshot_profile": CURRENT_PROFILE,
            "public_alternate_allowed_with_active_profile": true,
            "late_revoked_response_hidden": true,
            "revoked_native_alias_opens_cached_alternate": true
        }))?,
    )?;
    Ok(())
}

fn binding(object: &ObjectRef, profile: Option<&str>) -> CatalogBinding {
    CatalogBinding::new(object.clone(), profile.map(str::to_owned), object.url()).unwrap()
}

fn open_alias(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    page: &MusicPage,
) -> gpui::Result<()> {
    main.update(cx, |view, window, cx| {
        view.submit_music_url_for_capture(page.url.as_deref().unwrap(), window, cx)
    })
}

async fn catalog_id(main: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<CatalogId> {
    wait(cx, |cx| {
        main.update(cx, |view, _, _| {
            view.workspace.routes.current().catalog_id().is_some()
        })
    })
    .await?;
    main.update(cx, |view, _, _| {
        view.workspace
            .routes
            .current()
            .catalog_id()
            .unwrap()
            .clone()
    })
}

async fn wait_playlist(main: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    wait(cx, |cx| {
        main.update(cx, |view, _, _| {
            matches!(view.workspace.routes.current(), Route::Playlist(_))
                && view.playlist_status_for_capture() == Some(Ok(1))
        })
    })
    .await
}

async fn wait_finished(main: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    wait(cx, |cx| {
        main.update(cx, |view, _, _| {
            view.music.object.is_some() && view.music.request.is_none()
        })
    })
    .await
}

async fn wait_page(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    metadata: &ObjectRef,
    profile: Option<&str>,
) -> gpui::Result<()> {
    wait(cx, |cx| {
        main.update(cx, |view, _, _| {
            view.workspace.routes.current().catalog_id().is_some()
                && view
                    .music
                    .object
                    .as_ref()
                    .and_then(|detail| detail.data.as_ref())
                    .is_some_and(|page| {
                        &page.page.reference == metadata
                            && page.profile.as_deref() == profile
                            && page.page.title == TITLE
                    })
        })
    })
    .await
}

fn seed_hidden(store: &Store, alternate: &MusicPage) -> gpui::Result<()> {
    let mut hidden = alternate.clone();
    hidden.title = HIDDEN_TITLE.into();
    let payload = serde_json::to_string(&hidden)?;
    // Model a snapshot of a previous, unselected profile in the same database.
    Connection::open(store.directory().join("mediadeka.sqlite3"))?.execute(
        "INSERT INTO music_snapshot(provider,profile_id,region,slot,payload,saved_at_ms,encoded_bytes)
         VALUES ('yandex-music',?1,?2,?3,?4,unixepoch()*1000,length(CAST(?4 AS BLOB)))",
        params![HIDDEN_PROFILE, region(), format!("album:{ALTERNATE}"), payload],
    )?;
    Ok(())
}

fn assert_private_absent(tree: &Value) {
    let tree = tree.to_string();
    assert!(!tree.contains(HIDDEN_TITLE));
    assert!(!tree.contains(LATE_TITLE));
}

async fn check_revoked_source(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    evidence: &Path,
    store: &Store,
    (spotify, yandex): (&MusicPage, &MusicPage),
    yandex_scope: &Account,
    canonical: &CatalogId,
) -> gpui::Result<()> {
    let session = Session {
        provider: ProviderId::Spotify,
        profile: Profile {
            id: SPOTIFY_PROFILE.into(),
            name: "Confirmed alternate fixture".into(),
        },
        credentials: Credentials::Spotify {
            client_id: "offline-fixture".into(),
            access_token: "synthetic-cache-profile".into(),
            refresh_token: "synthetic-cache-profile".into(),
            access_expires_at: None,
            librespot: None,
        },
        capabilities: Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        },
    };
    assert!(
        store
            .connect_account(&session, || Some(()), || {})?
            .is_some()
    );

    let raw = AnyWindowHandle::from(main);
    history(raw, cx, "workspace-back")?;
    wait_playlist(main, cx).await?;
    store.clear_catalog_snapshots()?;
    seed_hidden(store, yandex)?;
    let scope = store.preferred_account(ProviderId::Spotify)?.unwrap();
    assert!(store.save_music_snapshot(
        ProviderId::Spotify,
        Some(&scope),
        &region(),
        &format!("album:{SOURCE}"),
        spotify,
    )?);
    assert!(!store.account_revoked(yandex_scope)?);
    let (arrived, release, server) = hold_yandex_response()?;
    let target = MusicTarget {
        object: yandex.reference.clone(),
        profile: Some(CURRENT_PROFILE.into()),
        title: "Исходная карточка".into(),
        artwork: None,
    };
    assert!(store.set_catalog_preference(
        canonical,
        &binding(&yandex.reference, Some(CURRENT_PROFILE)),
    )?);
    main.update(cx, |view, window, cx| {
        view.open_music_target(target.clone(), window, cx)
    })?;
    wait(cx, |_| Ok(arrived.try_recv().is_ok())).await?;
    wait_page(main, cx, &spotify.reference, Some(SPOTIFY_PROFILE)).await?;
    assert_eq!(catalog_id(main, cx).await?, *canonical);
    assert_private_absent(&capture(
        raw,
        cx,
        evidence,
        "alternate-before-source-revoked",
    )?);

    assert!(store.forget_music_account(yandex_scope)?);
    release.send(())?;
    server.join().unwrap()?;
    wait_finished(main, cx).await?;
    wait_page(main, cx, &spotify.reference, Some(SPOTIFY_PROFILE)).await?;
    assert_eq!(catalog_id(main, cx).await?, *canonical);
    let after = capture(raw, cx, evidence, "alternate-remains-after-source-revoked")?;
    assert!(
        nodes(&after)
            .any(|node| named(node, "music-object-title") && node["aria"]["label"] == TITLE)
    );
    assert_private_absent(&after);
    let connection = Connection::open(store.directory().join("mediadeka.sqlite3"))?;
    for (profile, expected) in [(CURRENT_PROFILE, 0), (HIDDEN_PROFILE, 1)] {
        let snapshots = connection.query_row(
            "SELECT count(*) FROM music_snapshot
             WHERE provider = 'yandex-music' AND profile_id = ?1 AND slot = ?2",
            params![profile, format!("album:{ALTERNATE}")],
            |row| row.get::<_, i64>(0),
        )?;
        assert_eq!(snapshots, expected);
    }

    history(raw, cx, "workspace-back")?;
    wait_playlist(main, cx).await?;
    main.update(cx, |view, window, cx| {
        view.open_music_target(target, window, cx)
    })?;
    wait_page(main, cx, &spotify.reference, Some(SPOTIFY_PROFILE)).await?;
    assert_eq!(catalog_id(main, cx).await?, *canonical);
    let reopened = capture(
        raw,
        cx,
        evidence,
        "revoked-native-alias-uses-cached-spotify",
    )?;
    assert_private_absent(&reopened);
    Ok(())
}
type ResponseGate = (
    mpsc::Receiver<()>,
    mpsc::SyncSender<()>,
    thread::JoinHandle<io::Result<()>>,
);

fn hold_yandex_response() -> io::Result<ResponseGate> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    crate::providers::yandex::test_server::use_loopback(listener.local_addr()?);
    let (arrived, request) = mpsc::sync_channel(1);
    let (release, permission) = mpsc::sync_channel(1);
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(25));
                }
                Err(error) => return Err(error),
            }
        };
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut reader = BufReader::new(&mut stream);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if !line.starts_with(&format!("GET /albums/{ALTERNATE}/with-tracks ")) {
            return Err(io::Error::other("unexpected Yandex catalog request"));
        }
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                break;
            }
        }
        arrived.send(()).map_err(io::Error::other)?;
        permission
            .recv_timeout(Duration::from_secs(10))
            .map_err(io::Error::other)?;
        let body = json!({"result":{"id":ALTERNATE,"title":LATE_TITLE}});
        let body = body.to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
        )
    });
    Ok((request, release, server))
}

async fn loop_audio(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    threshold: f64,
) -> gpui::Result<(u64, usize, f64)> {
    let mut state = None;
    wait(cx, |cx| {
        main.update(cx, |view, _, cx| {
            let player = view.player.read(cx);
            let snapshot = player.snapshot();
            let position = player.position();
            if snapshot.status == Status::Playing
                && snapshot.sound_source == Some(SoundSource::LocalFile)
                && position > threshold
            {
                state = Some((snapshot.queue_revision, snapshot.queue_len, position));
            }
            state.is_some()
        })
    })
    .await?;
    Ok(state.unwrap())
}

fn nodes(tree: &Value) -> impl Iterator<Item = &Value> {
    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|nodes| nodes.values())
}

fn named(node: &Value, id: &str) -> bool {
    node["element_id"] == format!("Name({id:?})")
}

fn volume(tree: &Value) -> Value {
    nodes(tree)
        .find(|node| named(node, "player-volume"))
        .map_or(Value::Null, |node| node["aria"]["numeric_value"].clone())
}

async fn wait(
    cx: &mut AsyncApp,
    mut condition: impl FnMut(&mut AsyncApp) -> gpui::Result<bool>,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition(cx)? {
        if Instant::now() >= deadline {
            return Err(
                io::Error::other("expected offline alternate route or playback state").into(),
            );
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    Ok(())
}

fn press(
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    description: &str,
    selected: impl Fn(&Value) -> bool,
) -> gpui::Result<()> {
    for _ in 0..66 {
        let tree = frame(raw, cx, None)?;
        let focus = tree["gpui_focus"].as_str().unwrap_or_default();
        let key = if selected(&tree["nodes"][focus]) {
            "enter"
        } else {
            "tab"
        };
        raw.update(cx, |_, window, cx| {
            let stroke = Keystroke::parse(key).unwrap();
            window.dispatch_keystroke(stroke.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke: stroke }.to_platform_input(), cx);
        })?;
        if key == "enter" {
            return Ok(());
        }
    }
    Err(io::Error::other(format!("keyboard could not focus {description}")).into())
}

fn history(raw: AnyWindowHandle, cx: &mut AsyncApp, name: &str) -> gpui::Result<()> {
    press(raw, cx, name, |node| named(node, name))
}

fn capture(
    raw: AnyWindowHandle,
    cx: &mut AsyncApp,
    evidence: &Path,
    name: &str,
) -> gpui::Result<Value> {
    frame(raw, cx, Some(&evidence.join(format!("{name}.png"))))
}

fn frame(raw: AnyWindowHandle, cx: &mut AsyncApp, output: Option<&Path>) -> gpui::Result<Value> {
    raw.update(cx, |_, window, cx| -> gpui::Result<Value> {
        window.draw(cx).clear(cx);
        let tree = window
            .debug_a11y_tree_json()
            .ok_or_else(|| io::Error::other("missing accessibility tree"))?;
        if let Some(path) = output {
            window.render_to_image()?.save(path)?;
            fs::write(path.with_extension("json"), &tree)?;
        }
        Ok(serde_json::from_str(&tree)?)
    })?
}
