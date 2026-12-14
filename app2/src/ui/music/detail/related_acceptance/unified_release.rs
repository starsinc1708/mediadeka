use std::{
    env, fs, io,
    path::Path,
    path::PathBuf,
    process::{Command, ExitStatus},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AsyncApp, Keystroke, Pixels, WindowHandle, px};
use serde_json::{Value, json};

use crate::{
    music::{CatalogBinding, ObjectKind, ReleaseKind},
    playback::Status,
    providers::{Home, ProviderId},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{Snapshot, Store},
    ui::{
        CaptureLayout, MainView, application,
        components::scrollbar::set_handle_offset,
        open_capture_window,
        workspace::{MusicTarget, Page, Route},
    },
};

use super::{
    draw, enable_accessibility, key,
    unified_artist::{
        SCENES, Scene, assert_persisted_alias, canonical_id, capture, card_scenes,
        fixture::{age_snapshot, profile_id, reference},
        focus_control, focused_control, named, node, nodes, press, sample_audio_output,
        scroll_position, snapshot, wait_control,
    },
    wait_for,
};

pub(super) mod fixture;
use fixture::{
    ARTIST, DELUXE_TITLE, EP_TITLE, SINGLE_TITLE, SPOTIFY, SPOTIFY_ALBUM, SPOTIFY_ARTIST,
    SPOTIFY_DELUXE, SPOTIFY_EP, SPOTIFY_GENRE, SPOTIFY_LABEL, SPOTIFY_SINGLE, STANDARD, YANDEX,
    YANDEX_ALBUM, YANDEX_ARTIST, YANDEX_EP, YANDEX_GENRE, YANDEX_LABEL, YANDEX_SINGLE,
    expected_tracks, track_id,
};

const CHILD: &str = "MEDIADEKA_NATIVE_UNIFIED_RELEASE_MODE";
const REOPEN: &str = "MEDIADEKA_NATIVE_UNIFIED_RELEASE_REOPEN";
const EVIDENCE: &str = "MEDIADEKA_UNIFIED_RELEASE_EVIDENCE";
const TEST: &str =
    "ui::music::detail::related_acceptance::unified_release::native_unified_release_profile";
const SPOTIFY_METADATA: &str = "release-source-metadata-spotify";
const YANDEX_METADATA: &str = "release-source-metadata-yandex-music";
const ARTIST_LINK: &str = "music-object-artist-0";

#[test]
#[ignore = "runs isolated release fixtures through native GPUI/D3D11 and libmpv"]
fn native_unified_release_profile() {
    let Ok(mode) = env::var(CHILD) else {
        let evidence = env::var_os(EVIDENCE)
            .or_else(|| env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/acceptance/unified-release")
            });
        let mut failed = Vec::new();
        for scene in card_scenes() {
            let profile = tempfile::tempdir().unwrap();
            fixture::seed(profile.path()).unwrap();
            let status = run_child(scene, profile.path(), &evidence, "").unwrap();
            if !status.success() {
                failed.push(format!("{}: {status}", scene.name));
                continue;
            }
            if scene.name == "wide" {
                age_snapshot(
                    profile.path(),
                    YANDEX,
                    &format!("album:{YANDEX_ALBUM}"),
                    4 * 24 * 60 * 60 * 1000,
                )
                .unwrap();
                let restarted = run_child(scene, profile.path(), &evidence, "restart").unwrap();
                if !restarted.success() {
                    failed.push(format!("restart: {restarted}"));
                }
                let store = Store::open(profile.path()).unwrap();
                let spotify = reference(SPOTIFY, ObjectKind::Album, SPOTIFY_ALBUM);
                let scoped =
                    CatalogBinding::new(spotify.clone(), Some(profile_id(SPOTIFY)), None).unwrap();
                let canonical = store.get_catalog_binding(&scoped).unwrap().unwrap();
                let public = CatalogBinding::new(spotify, None, None).unwrap();
                assert_eq!(store.resolve_catalog_binding(&public).unwrap(), canonical);
                assert!(
                    store
                        .disconnect_account(SPOTIFY, &profile_id(SPOTIFY), || Some(()))
                        .unwrap()
                        .is_some()
                );
                assert!(
                    store
                        .account(SPOTIFY, &profile_id(SPOTIFY))
                        .unwrap()
                        .is_none()
                );
                let disconnected =
                    run_child(scene, profile.path(), &evidence, "disconnected").unwrap();
                if !disconnected.success() {
                    failed.push(format!("disconnected: {disconnected}"));
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join(", "));
        return;
    };
    let scene = SCENES.into_iter().find(|scene| scene.name == mode).unwrap();
    let result = Arc::new(Mutex::new(None));
    let completion = result.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            *completion.lock().unwrap() = Some(verify(scene, cx).await);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    result.lock().unwrap().take().unwrap().unwrap();
}

fn run_child(
    scene: Scene,
    profile: &Path,
    evidence: &Path,
    reopen: &str,
) -> io::Result<ExitStatus> {
    Command::new(env::current_exe()?)
        .args(["--exact", TEST, "--ignored", "--nocapture"])
        .env(CHILD, scene.name)
        .env(REOPEN, reopen)
        .env("MEDIADEKA_PROFILE_DIR", profile)
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("MEDIADEKA_NATIVE_RELATED_EVIDENCE", evidence)
        .status()
}

async fn verify(scene: Scene, cx: &mut AsyncApp) -> gpui::Result<()> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: scene.width as f32,
                height: scene.height as f32,
                reduced_motion: scene.reduced_motion,
            },
        )
    })?;
    enable_accessibility(window, scene.scaled, cx)?;
    let result = match env::var(REOPEN).as_deref() {
        Ok("restart") => verify_reopen(window, scene, false, cx).await,
        Ok("disconnected") => verify_reopen(window, scene, true, cx).await,
        _ => verify_window(window, scene, cx).await,
    };
    if result.is_err() {
        let _ = draw(window, scene.name, "failure", cx);
    }
    result
}

async fn verify_reopen(
    window: WindowHandle<MainView>,
    scene: Scene,
    disconnected: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let folder =
        PathBuf::from(env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE").unwrap()).join(scene.name);
    let previous_result = folder.join("result.json");
    let (prior, accounts) = crate::runtime::database()
        .spawn(move || -> gpui::Result<_> {
            let prior: Value = serde_json::from_slice(&fs::read(previous_result)?)?;
            let store = Store::open_default()?;
            let canonical = prior["standard_catalog_id"].as_str().unwrap();
            if disconnected {
                let spotify = reference(SPOTIFY, ObjectKind::Album, SPOTIFY_ALBUM);
                let entity = store
                    .catalog_by_address(&spotify.url().unwrap(), None)?
                    .unwrap();
                assert_eq!(entity.id.as_str(), canonical);
                assert!(
                    entity
                        .bindings
                        .iter()
                        .any(|binding| { binding.object == spotify && binding.profile.is_none() })
                );
                let profile = profile_id(SPOTIFY);
                assert!(!entity.bindings.iter().any(|binding| {
                    binding.object.provider == SPOTIFY
                        && binding.profile.as_deref() == Some(profile.as_str())
                }));
            } else {
                assert_persisted_alias(
                    &store,
                    ObjectKind::Album,
                    SPOTIFY,
                    SPOTIFY_ALBUM,
                    canonical,
                )?;
            }
            assert_persisted_alias(&store, ObjectKind::Album, YANDEX, YANDEX_ALBUM, canonical)?;
            Ok((prior, store.accounts()?))
        })
        .await?;
    assert_eq!(
        accounts.iter().any(|account| account.provider == SPOTIFY),
        !disconnected
    );
    assert!(accounts.iter().any(|account| account.provider == YANDEX));
    window.update(cx, |view, _, _| {
        let request = view.state.begin(Intent::Startup);
        view.state.finish(
            &request,
            Screen::Home(HomeView {
                session: ActiveSession::Guest,
                content: HomeContent::Fresh(Snapshot::received(Home {
                    title: String::new(),
                    items: Vec::new(),
                    sections: Vec::new(),
                })),
                accounts,
                switch_issue: None,
            }),
        );
    })?;
    let (provider, native_album) = if disconnected {
        (YANDEX, YANDEX_ALBUM)
    } else {
        (SPOTIFY, SPOTIFY_ALBUM)
    };
    open_address(window, SPOTIFY, ObjectKind::Album, SPOTIFY_ALBUM, cx)?;
    wait_edition(
        window,
        provider,
        native_album,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    let reopened = canonical_id(window, cx).await?;
    assert_eq!(prior["standard_catalog_id"], reopened);
    let file = if disconnected {
        "old-alias-after-disconnect"
    } else {
        "old-alias-after-restart"
    };
    wait_source(window, YANDEX_METADATA, cx).await?;
    if !disconnected {
        wait_source(window, SPOTIFY_METADATA, cx).await?;
    }
    let tree = capture(window, scene, file, cx)?;
    assert_single_tracklist(&tree);
    assert_eq!(node(&tree, SPOTIFY_METADATA).is_some(), !disconnected);
    let internal = format!("mediadeka://album/{reopened}");
    window.update(cx, |view, native, cx| {
        view.show_music_page(Page::Albums, native, cx);
        view.submit_catalog(ObjectKind::Album, internal.clone(), native, cx);
    })?;
    wait_edition(
        window,
        provider,
        native_album,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    assert_eq!(canonical_id(window, cx).await?, reopened);
    capture(window, scene, &format!("internal-address-{file}"), cx)?;
    fs::write(
        folder.join(format!("{file}.json")),
        serde_json::to_vec_pretty(&json!({
            "catalog_id": reopened, "alias_native_id": SPOTIFY_ALBUM,
            "displayed_native_id": native_album,
            "alias_provider_disconnected": disconnected,
            "stale_yandex_metadata_available_from_cache": true,
            "internal_address": internal,
        }))?,
    )?;
    Ok(())
}
async fn verify_window(
    window: WindowHandle<MainView>,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    window.update(cx, |view, native, cx| {
        view.show_combined_home_for_capture(cx);
        view.set_fluid_high_contrast_for_capture(scene.contrast, cx);
        assert_eq!(view.fluid_high_contrast(cx), scene.contrast);
        assert_eq!(view.reduced_motion, scene.reduced_motion);
        view.submit_catalog(ObjectKind::Album, STANDARD.into(), native, cx);
    })?;
    let search = wait_control(
        window,
        "standard Spotify album in saved search",
        cx,
        |tree| saved_row(tree, "music-search-saved", STANDARD),
    )
    .await?;
    press(window, &search, cx)?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_source(window, YANDEX_METADATA, cx).await?;
    let standard_catalog_id = canonical_id(window, cx).await?;
    let from_search = capture(window, scene, "from-search", cx)?;
    assert_single_tracklist(&from_search);
    assert!(node(&from_search, "music-track-number-play-0").is_some());
    assert!(node(&from_search, "music-track-cover-play-0").is_none());
    assert!(node(&from_search, "music-track-artist-0-0").is_none());
    assert_metadata(&from_search);
    scroll(window, f32::MAX, cx)?;
    capture(window, scene, "attributed-metadata", cx)?;
    scroll(window, 0., cx)?;

    let wasapi_output = if scene.name == "wide" {
        press(window, "music-object-play", cx)?;
        let candidates = [(SPOTIFY, SPOTIFY_ALBUM), (YANDEX, YANDEX_ALBUM)];
        wait_for(
            window,
            cx,
            "audio from a verified native source starts and advances",
            |view, cx| {
                let player = view.player.read(cx);
                matches!(view.player_snapshot.status, Status::Playing)
                    && player.position() > 0.05
                    && player.current().is_some_and(|item| {
                        candidates.into_iter().any(|(provider, id)| {
                            item.track.id == track_id(provider, id, 1)
                                && item.track.album_ref.as_ref()
                                    == Some(&reference(provider, ObjectKind::Album, id))
                        })
                    })
            },
        )
        .await?;
        let output = sample_audio_output(window, cx).await?;
        capture(window, scene, "playing-automatic-source", cx)?;
        Some(output)
    } else {
        None
    };

    // Native credits and track actions use the displayed Spotify tracklist.
    focus_control(window, ARTIST_LINK, cx)?;
    let offset = scroll(window, 70., cx)?;
    let before_back = capture(window, scene, "before-artist", cx)?;
    assert_eq!(
        focused_control(&before_back),
        Some(named(ARTIST_LINK).as_str())
    );
    assert!(offset > px(0.));
    key(window, &Keystroke::parse("enter")?, cx)?;
    wait_for(
        window,
        cx,
        "exact displayed Spotify artist credit",
        |view, _| {
            is_route(view, SPOTIFY, ObjectKind::Artist, SPOTIFY_ARTIST)
                && view.music_semantics_for_capture()["details"]["title"] == ARTIST
        },
    )
    .await?;
    capture(window, scene, "selected-edition-credit", cx)?;
    press(window, "workspace-back", cx)?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_restored(window, &named(ARTIST_LINK), offset, cx).await?;
    wait_source(window, YANDEX_METADATA, cx).await?;
    let restored = capture(window, scene, "restored-from-artist", cx)?;
    assert_single_tracklist(&restored);

    let track_link = "music-track-title-3";
    let track = track_id(SPOTIFY, SPOTIFY_ALBUM, 4);
    focus_control(window, track_link, cx)?;
    let track_offset = scroll(window, 155., cx)?;
    key(window, &Keystroke::parse("enter")?, cx)?;
    wait_for(
        window,
        cx,
        "recording from the displayed edition",
        |view, _| {
            is_route(view, SPOTIFY, ObjectKind::Track, &track)
                && view.selected_release_index() == Some(3)
                && view.workspace.routes.current().catalog_id().is_none()
        },
    )
    .await?;
    capture(window, scene, "selected-edition-recording", cx)?;
    press(window, "workspace-back", cx)?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_restored(window, &named(track_link), track_offset, cx).await?;
    wait_source(window, YANDEX_METADATA, cx).await?;
    assert_single_tracklist(&capture(window, scene, "restored-from-recording", cx)?);
    if scene.name == "wide" {
        verify_alias_restores_release(window, track_link, track_offset, cx).await?;
        capture(window, scene, "restored-from-alias", cx)?;
    }

    window.update(cx, |view, native, cx| {
        view.show_music_page(Page::Albums, native, cx)
    })?;
    let library = wait_control(window, "standard Spotify album in library", cx, |tree| {
        saved_row(tree, "library-album-", STANDARD)
    })
    .await?;
    press(window, &library, cx)?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_source(window, YANDEX_METADATA, cx).await?;
    let library = capture(window, scene, "from-library", cx)?;
    assert_single_tracklist(&library);
    assert_eq!(canonical_id(window, cx).await?, standard_catalog_id);

    open_address(window, YANDEX, ObjectKind::Artist, YANDEX_ARTIST, cx)?;
    super::unified_artist::open_releases(window, cx).await?;
    let release_card = format!("artist-release-open-yandex-music-{YANDEX_ALBUM}");
    wait_source(window, &release_card, cx).await?;
    press(window, &release_card, cx)?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_source(window, YANDEX_METADATA, cx).await?;
    assert_single_tracklist(&capture(window, scene, "from-discography", cx)?);
    assert_eq!(canonical_id(window, cx).await?, standard_catalog_id);

    window.update(cx, |view, native, cx| {
        let current = view.workspace.routes.current().music_target().unwrap();
        let (provider, id) = if current.object.provider == SPOTIFY {
            (YANDEX, YANDEX_ALBUM)
        } else {
            (SPOTIFY, SPOTIFY_ALBUM)
        };
        let selection = view.workspace.routes.selection();
        view.open_music_target(
            MusicTarget {
                object: reference(provider, ObjectKind::Album, id),
                profile: Some(profile_id(provider)),
                title: STANDARD.into(),
                artwork: None,
            },
            native,
            cx,
        );
        assert_eq!(view.workspace.routes.selection(), selection);
        assert_eq!(
            view.workspace
                .routes
                .current()
                .catalog_id()
                .map(|id| id.as_str()),
            Some(standard_catalog_id.as_str())
        );
        view.open_music_target(
            MusicTarget {
                object: reference(SPOTIFY, ObjectKind::Album, SPOTIFY_DELUXE),
                profile: Some(profile_id(SPOTIFY)),
                title: DELUXE_TITLE.into(),
                artwork: None,
            },
            native,
            cx,
        );
        assert_ne!(view.workspace.routes.selection(), selection);
    })?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_DELUXE,
        DELUXE_TITLE,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    let deluxe_catalog_id = canonical_id(window, cx).await?;
    assert_ne!(deluxe_catalog_id, standard_catalog_id);
    let deluxe = capture(window, scene, "independent-deluxe", cx)?;
    assert_single_tracklist(&deluxe);
    assert!(node(&deluxe, YANDEX_METADATA).is_none());
    assert!(
        node(&deluxe, SPOTIFY_METADATA)
            .and_then(|entry| entry["aria"]["label"].as_str())
            .is_some_and(|label| label.contains("Deluxe"))
    );

    let mut other_catalog_ids = Vec::new();
    for (title, spotify, yandex, kind, frame) in [
        (
            EP_TITLE,
            SPOTIFY_EP,
            YANDEX_EP,
            ReleaseKind::Ep,
            "linked-ep",
        ),
        (
            SINGLE_TITLE,
            SPOTIFY_SINGLE,
            YANDEX_SINGLE,
            ReleaseKind::Single,
            "linked-single",
        ),
    ] {
        open_address(window, SPOTIFY, ObjectKind::Album, spotify, cx)?;
        wait_edition(window, SPOTIFY, spotify, title, kind, cx).await?;
        wait_source(window, YANDEX_METADATA, cx).await?;
        let catalog_id = canonical_id(window, cx).await?;
        assert_ne!(catalog_id, standard_catalog_id);
        assert_ne!(catalog_id, deluxe_catalog_id);
        assert!(!other_catalog_ids.contains(&catalog_id));
        assert_single_tracklist(&capture(window, scene, frame, cx)?);
        window.update(cx, |view, native, cx| {
            view.show_music_page(Page::Albums, native, cx)
        })?;
        open_address(window, YANDEX, ObjectKind::Album, yandex, cx)?;
        wait_edition(window, SPOTIFY, spotify, title, kind, cx).await?;
        assert_eq!(canonical_id(window, cx).await?, catalog_id);
        other_catalog_ids.push(catalog_id);
    }

    if let Some(folder) = env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE") {
        fs::write(
            PathBuf::from(folder).join(scene.name).join("result.json"),
            serde_json::to_vec_pretty(&json!({
                "window_dip": [scene.width, scene.height], "scale": if scene.scaled { 1.5 } else { 1.0 },
                "high_contrast": scene.contrast, "reduced_motion": scene.reduced_motion,
                "search_library_and_artist_discography": true, "restored_artist_and_recording_link_focus_and_scroll": true,
                "displayed_credit_artist": SPOTIFY_ARTIST,
                "displayed_recording": track,
                "independent_deluxe": SPOTIFY_DELUXE, "linked_ep": [SPOTIFY_EP, YANDEX_EP],
                "linked_single": [SPOTIFY_SINGLE, YANDEX_SINGLE],
                "standard_catalog_id": standard_catalog_id, "independent_deluxe_catalog_id": deluxe_catalog_id,
                "ep_catalog_id": &other_catalog_ids[0], "single_catalog_id": &other_catalog_ids[1],
                "standard_editions": { "spotify": SPOTIFY_ALBUM, "yandex_music": YANDEX_ALBUM },
                "standard_ordered_tracks": { "spotify": expected_tracks(SPOTIFY, STANDARD), "yandex_music": expected_tracks(YANDEX, STANDARD) },
                "yandex_edition_available_from_cache": true,
                "wasapi_output": wasapi_output,
            }))?,
        )?;
    }
    println!(
        "{}: standard, independent Deluxe, linked EP and single, exact tracklist, single tracklist and Back",
        scene.name
    );
    Ok(())
}

async fn verify_alias_restores_release(
    window: WindowHandle<MainView>,
    focus: &str,
    offset: Pixels,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let (canonical, selection) = window.update(cx, |view, native, cx| {
        let canonical = view
            .workspace
            .routes
            .current()
            .catalog_id()
            .unwrap()
            .clone();
        let alias = MusicTarget {
            object: reference(YANDEX, ObjectKind::Album, YANDEX_ALBUM),
            profile: Some(profile_id(YANDEX)),
            title: STANDARD.into(),
            artwork: None,
        };
        view.navigate(Route::Object(alias), native, cx);
        view.navigate(Route::History, native, cx);
        view.step_workspace_route(false, native, cx);
        (canonical, view.workspace.routes.selection())
    })?;
    wait_for(
        window,
        cx,
        "Back resolves the adjacent release alias",
        |view, _| {
            view.workspace.routes.current().catalog_id() == Some(&canonical)
                && is_route(view, YANDEX, ObjectKind::Album, YANDEX_ALBUM)
        },
    )
    .await?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_restored(window, &named(focus), offset, cx).await?;
    window.update(cx, |view, native, cx| {
        assert_eq!(view.workspace.routes.selection(), selection);
        view.step_workspace_route(false, native, cx);
        assert!(view.music_page() == Page::Search);
        view.step_workspace_route(true, native, cx);
    })?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_restored(window, &named(focus), offset, cx).await?;
    window.update(cx, |view, native, cx| {
        view.step_workspace_route(true, native, cx);
        assert!(view.music_page() == Page::History);
        view.step_workspace_route(false, native, cx);
    })?;
    wait_edition(
        window,
        SPOTIFY,
        SPOTIFY_ALBUM,
        STANDARD,
        ReleaseKind::Album,
        cx,
    )
    .await?;
    wait_restored(window, &named(focus), offset, cx).await
}

async fn wait_edition(
    window: WindowHandle<MainView>,
    provider: ProviderId,
    id: &str,
    title: &str,
    kind: ReleaseKind,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let object = reference(provider, ObjectKind::Album, id);
    let profile = profile_id(provider);
    let expected = expected_tracks(provider, title);
    let displayed_kind = match kind {
        ReleaseKind::Album => "album",
        ReleaseKind::Ep => "ep",
        ReleaseKind::Single => "single",
    };
    wait_for(window, cx, id, |view, _| {
        view.displayed_music_object()
            .and_then(|detail| detail.data.as_ref())
            .is_some_and(|source| {
                source.page.reference == object
                    && source.profile.as_deref() == Some(profile.as_str())
                    && source.page.title == title
                    && source
                        .page
                        .release_details
                        .as_ref()
                        .and_then(|meta| meta.kind)
                        == Some(kind)
                    && source
                        .page
                        .tracks
                        .iter()
                        .map(|track| track.id.as_str())
                        .eq(expected.iter().map(String::as_str))
            })
            && view.music_semantics_for_capture()["details"]["release_kind"] == displayed_kind
    })
    .await
}

async fn wait_source(
    window: WindowHandle<MainView>,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    wait_control(window, id, cx, |tree| node(tree, id).map(|_| id.into()))
        .await
        .map(|_| ())
}

fn is_route(view: &MainView, provider: ProviderId, kind: ObjectKind, id: &str) -> bool {
    let object = reference(provider, kind, id);
    let profile = profile_id(provider);
    view.workspace
        .routes
        .current()
        .music_target()
        .is_some_and(|target| {
            target.object == object && target.profile.as_deref() == Some(profile.as_str())
        })
}

fn scroll(window: WindowHandle<MainView>, value: f32, cx: &mut AsyncApp) -> gpui::Result<Pixels> {
    window.update(cx, |view, native, _| {
        if set_handle_offset(&view.scroll, px(value)) {
            native.refresh();
        }
        scroll_position(view)
    })
}

async fn wait_restored(
    window: WindowHandle<MainView>,
    focus: &str,
    offset: Pixels,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let tree = snapshot(window, cx)?;
        let scroll = window.update(cx, |view, _, _| scroll_position(view))?;
        if focused_control(&tree) == Some(focus) && (scroll - offset).abs() < px(2.) {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "Back expected focus {focus} and scroll {offset:?}, got {:?} and {scroll:?}",
                focused_control(&tree)
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

fn assert_single_tracklist(tree: &Value) {
    for removed in [
        "release-profile-sources",
        "release-source-spotify",
        "release-source-yandex-music",
    ] {
        assert!(
            node(tree, removed).is_none(),
            "removed selection control: {removed}"
        );
    }
}
fn assert_metadata(tree: &Value) {
    for (provider, label, genre) in [
        (SPOTIFY, SPOTIFY_LABEL, SPOTIFY_GENRE),
        (YANDEX, YANDEX_LABEL, YANDEX_GENRE),
    ] {
        let id = format!("release-source-metadata-{}", provider.as_str());
        let caption = node(tree, &id)
            .and_then(|entry| entry["aria"]["label"].as_str())
            .unwrap();
        assert!(
            caption.contains(provider.display_name())
                && caption.contains(label)
                && caption.contains(genre)
                && caption.contains("12 июля 2024"),
            "{caption}"
        );
    }
}

fn saved_row(tree: &Value, prefix: &str, title: &str) -> Option<String> {
    nodes(tree).find_map(|entry| {
        let id = entry["element_id"].as_str()?;
        let label = entry["aria"]["label"].as_str()?;
        (id.contains(prefix)
            && label.contains(title)
            && !label.contains("Deluxe")
            && label.contains(SPOTIFY.display_name()))
        .then(|| id.into())
    })
}

fn open_address(
    window: WindowHandle<MainView>,
    provider: ProviderId,
    kind: ObjectKind,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let url = reference(provider, kind, id).url().unwrap();
    window.update(cx, |view, native, cx| {
        view.submit_catalog(kind, url, native, cx)
    })
}
