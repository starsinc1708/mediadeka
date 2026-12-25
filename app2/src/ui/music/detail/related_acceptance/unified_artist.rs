use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, Keystroke, WindowHandle, px};
use serde_json::{Value, json};

use crate::{
    music::{CatalogBinding, CatalogId, ObjectKind},
    playback::Status,
    providers::ProviderId,
    storage::Store,
    ui::{CaptureLayout, MainView, application, open_capture_window, workspace::Page},
};

use super::{draw, enable_accessibility, key, wait_for};

pub(super) mod fixture;
use fixture::{
    DELUXE, EP, LINK_ALBUM, LINK_ARTIST, LINK_BIO, LINK_GENRE, LINK_PROVIDER, MAIN_ALBUM,
    MAIN_ARTIST, MAIN_BIO, MAIN_GENRE, MAIN_PROVIDER, MAIN_RELEASE, OTHER_ALBUM, OTHER_ARTIST,
    PORTRAIT, SINGLE, TITLE, profile_id, reference,
};

const CHILD: &str = "MEDIADEKA_NATIVE_UNIFIED_ARTIST_MODE";
const REOPEN: &str = "MEDIADEKA_NATIVE_UNIFIED_ARTIST_REOPEN";
const TEST: &str =
    "ui::music::detail::related_acceptance::unified_artist::native_unified_artist_profile";
const EVIDENCE: &str = "MEDIADEKA_UNIFIED_ARTIST_EVIDENCE";

#[derive(Clone, Copy)]
pub(super) struct Scene {
    pub(super) name: &'static str,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) scaled: bool,
    pub(super) contrast: bool,
    pub(super) reduced_motion: bool,
}

pub(super) const SCENES: [Scene; 4] = [
    Scene {
        name: "wide",
        width: 1920,
        height: 1080,
        scaled: false,
        contrast: false,
        reduced_motion: false,
    },
    Scene {
        name: "compact",
        width: 800,
        height: 400,
        scaled: false,
        contrast: false,
        reduced_motion: false,
    },
    Scene {
        name: "compact-150",
        width: 800,
        height: 400,
        scaled: true,
        contrast: false,
        reduced_motion: false,
    },
    Scene {
        name: "compact-contrast-reduced",
        width: 800,
        height: 400,
        scaled: false,
        contrast: true,
        reduced_motion: true,
    },
];

pub(super) fn card_scenes() -> impl Iterator<Item = Scene> {
    let compact = match env::var_os("MEDIADEKA_NATIVE_CARD_MATRIX") {
        None => false,
        Some(value) if value == "full" => false,
        Some(value) if value == "compact" => true,
        Some(_) => panic!("MEDIADEKA_NATIVE_CARD_MATRIX must be full or compact"),
    };
    SCENES.into_iter().filter(move |scene| {
        !compact
            || matches!(
                scene.name,
                "compact" | "compact-150" | "compact-contrast-reduced"
            )
    })
}

#[test]
#[ignore = "runs isolated-catalogue fixture through native GPUI/D3D11 at four window settings"]
fn native_unified_artist_profile() {
    let Ok(mode) = env::var(CHILD) else {
        let evidence = env::var_os(EVIDENCE)
            .or_else(|| env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/acceptance/unified-artist")
            });
        let mut failed = Vec::new();
        for scene in card_scenes() {
            let profile = tempfile::tempdir().unwrap();
            fixture::seed(profile.path()).unwrap();
            let status = run_child(scene, profile.path(), &evidence, false).unwrap();
            if !status.success() {
                failed.push(format!("{}: {status}", scene.name));
            } else if scene.name == "wide" {
                fixture::age_snapshot(
                    profile.path(),
                    LINK_PROVIDER,
                    &format!("artist:{LINK_ARTIST}"),
                    2 * 60 * 60 * 1000,
                )
                .unwrap();
                let status = run_child(scene, profile.path(), &evidence, true).unwrap();
                if !status.success() {
                    failed.push(format!("restart: {status}"));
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
    reopen: bool,
) -> io::Result<ExitStatus> {
    Command::new(env::current_exe()?)
        .args(["--exact", TEST, "--ignored", "--nocapture"])
        .env(CHILD, scene.name)
        .env(REOPEN, if reopen { "1" } else { "0" })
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
    let result = if matches!(env::var(REOPEN).as_deref(), Ok("1")) {
        verify_reopened_artist(window, scene, cx).await
    } else {
        verify_window(window, scene, cx).await
    };
    if result.is_err() {
        let _ = draw(window, scene.name, "failure", cx);
    }
    result
}

async fn verify_reopened_artist(
    window: WindowHandle<MainView>,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let folder =
        PathBuf::from(env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE").unwrap()).join(scene.name);
    let prior: Value = serde_json::from_slice(&fs::read(folder.join("result.json"))?)?;
    let store = Store::open_default()?;
    let unified = prior["confirmed_aliases_catalog_id"].as_str().unwrap();
    assert_persisted_alias(
        &store,
        ObjectKind::Artist,
        MAIN_PROVIDER,
        MAIN_ARTIST,
        unified,
    )?;
    assert_persisted_alias(
        &store,
        ObjectKind::Artist,
        LINK_PROVIDER,
        LINK_ARTIST,
        unified,
    )?;
    assert_persisted_alias(
        &store,
        ObjectKind::Artist,
        LINK_PROVIDER,
        OTHER_ARTIST,
        prior["namesake_catalog_id"].as_str().unwrap(),
    )?;
    window.update(cx, |view, _, cx| view.show_combined_home_for_capture(cx))?;
    open_artist_from_address(window, LINK_ARTIST, cx)?;
    wait_route(window, LINK_PROVIDER, ObjectKind::Artist, LINK_ARTIST, cx).await?;
    open_releases(window, cx).await?;
    wait_control(window, "combined artist after profile reopen", cx, |tree| {
        (discography_count(tree) == 4).then(|| "artist-discography".into())
    })
    .await?;
    let artist = canonical_id(window, cx).await?;
    assert_eq!(prior["confirmed_aliases_catalog_id"], artist);
    capture(window, scene, "reopened-artist-alias", cx)?;

    open_artist_from_address(window, OTHER_ARTIST, cx)?;
    wait_route(window, LINK_PROVIDER, ObjectKind::Artist, OTHER_ARTIST, cx).await?;
    let namesake = canonical_id(window, cx).await?;
    assert_eq!(prior["namesake_catalog_id"], namesake);
    assert_ne!(namesake, artist);
    let internal = format!("mediadeka://artist/{artist}");
    window.update(cx, |view, native, cx| {
        view.submit_catalog(ObjectKind::Artist, internal.clone(), native, cx);
    })?;
    open_releases(window, cx).await?;
    wait_control(
        window,
        "combined artist opened by internal address",
        cx,
        |tree| (discography_count(tree) == 4).then(|| "artist-discography".into()),
    )
    .await?;
    assert_eq!(canonical_id(window, cx).await?, artist);
    capture(window, scene, "reopened-artist-internal-address", cx)?;
    fs::write(
        folder.join("reopened-artist-alias.json"),
        serde_json::to_vec_pretty(&json!({
            "yandex_alias": LINK_ARTIST, "canonical_id": artist,
            "yandex_namesake": OTHER_ARTIST, "separate_canonical_id": namesake,
            "showed_stale_yandex_snapshot_without_credentials": true,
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
        view.submit_catalog(ObjectKind::Artist, TITLE.into(), native, cx);
    })?;

    let search = wait_control(window, "artist in saved search", cx, |tree| {
        row_id(tree, "music-search-saved", MAIN_PROVIDER.display_name())
    })
    .await?;
    press(window, &search, cx)?;
    wait_route(window, MAIN_PROVIDER, ObjectKind::Artist, MAIN_ARTIST, cx).await?;
    let standard = release_id(MAIN_PROVIDER, MAIN_ALBUM);
    let linked = release_id(LINK_PROVIDER, LINK_ALBUM);
    let deluxe = release_id(MAIN_PROVIDER, DELUXE);
    let ep = release_id(MAIN_PROVIDER, EP);
    let single = release_id(LINK_PROVIDER, SINGLE);
    wait_control(window, "artist overview release shelf", cx, |tree| {
        node(tree, "artist-show-releases").map(|_| "artist-show-releases".into())
    })
    .await?;
    wait_for(window, cx, "combined artist metadata", |view, _| {
        view.displayed_music_object()
            .and_then(|detail| detail.artist.as_ref())
            .is_some_and(|profile| profile.sources.len() == 2 && profile.releases.len() == 4)
    })
    .await?;
    let artist_catalog_id = canonical_id(window, cx).await?;
    let deadline = Instant::now() + Duration::from_secs(6);
    while !window.update(cx, |view, _, cx| {
        view.artist_artwork_decoded_for_capture(PORTRAIT, cx)
    })? {
        if Instant::now() > deadline {
            return Err(io::Error::other("Portrait not decoded").into());
        }
        snapshot(window, cx)?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    let overview = capture(window, scene, "from-search", cx)?;
    assert!(active_tab(&overview, "artist-section-overview"));
    let wide_overview = scene.name == "wide";
    assert_eq!(
        node(&overview, "artist-overview-columns").is_some(),
        wide_overview
    );
    assert_eq!(
        node(&overview, "artist-featured-release-open").is_some(),
        wide_overview
    );
    for id in [
        "artist-overview-discography",
        "artist-overview-albums",
        "artist-overview-eps",
        "artist-overview-singles",
    ] {
        assert!(node(&overview, id).is_some(), "{id}");
    }
    assert!(node(&overview, "artist-section-related").is_none());
    assert!(node(&overview, "music-artist-show-tracks").is_none());
    assert!(node(&overview, "artist-filter-types").is_none());
    assert!(!nodes(&overview).any(|item| item["aria"]["label"] == format!("Spotify · {MAIN_BIO}")));
    for caption in [
        "Spotify · 31\u{202f}440 слушателей за месяц",
        "Яндекс Музыка · 7\u{202f}100 слушателей за месяц",
    ] {
        assert!(nodes(&overview).any(|item| item["aria"]["label"] == caption));
    }
    press(window, "artist-section-information", cx)?;
    let information = capture(window, scene, "from-search-information", cx)?;
    assert!(active_tab(&information, "artist-section-information"));
    assert_eq!(discography_count(&information), 0);
    for caption in [
        format!("Spotify · {MAIN_BIO}"),
        format!("Яндекс Музыка · {LINK_BIO}"),
        format!("Жанры · Spotify, Яндекс Музыка · {MAIN_GENRE}"),
        format!("Жанры · Яндекс Музыка · {LINK_GENRE}"),
    ] {
        assert!(
            nodes(&information).any(|item| item["aria"]["label"] == caption),
            "Missing provider label: {caption}"
        );
    }
    press(window, "artist-section-overview", cx)?;
    press(window, "artist-show-releases", cx)?;
    wait_control(window, "combined discography", cx, |tree| {
        node(tree, &single).is_some().then(|| single.clone())
    })
    .await?;
    let discography = capture(window, scene, "from-search-discography", cx)?;
    assert!(active_tab(&discography, "artist-section-releases"));
    assert_eq!(
        focused_control(&discography),
        Some(named("artist-section-releases").as_str())
    );
    assert_eq!(
        discography_order(&discography),
        [&deluxe, &standard, &ep, &single]
    );
    assert!(
        node(&discography, &linked).is_none(),
        "one card for the linked album"
    );
    assert!(
        node(
            &discography,
            &format!("artist-release-source-yandex-music-{LINK_ALBUM}")
        )
        .is_some()
    );
    assert_eq!(
        node(&discography, &deluxe).unwrap()["aria"]["label"],
        "Ночной прилив (Deluxe)"
    );
    press(window, "artist-sort-oldest", cx)?;
    assert_eq!(
        discography_order(&capture(window, scene, "oldest-first", cx)?),
        [&single, &ep, &standard, &deluxe]
    );
    press(window, "artist-source-yandex-music", cx)?;
    press(window, "artist-type-album", cx)?;
    let filtered = capture(window, scene, "filtered", cx)?;
    assert_eq!(discography_count(&filtered), 1);
    assert!(node(&filtered, &linked).is_some());
    focus_control(window, &linked, cx)?;
    wait_visible_release(window, &linked, cx).await?;
    capture(window, scene, "focused-yandex-release", cx)?;
    let scroll = window.update(cx, |view, _, _| scroll_position(view))?;
    assert!(scroll > px(0.) || scene.name == "wide");
    key(window, &Keystroke::parse("enter")?, cx)?;
    wait_route(window, LINK_PROVIDER, ObjectKind::Album, LINK_ALBUM, cx).await?;
    assert_eq!(
        window.update(cx, |view, _, _| {
            view.music_semantics_for_capture()["details"]["title"].clone()
        })?,
        MAIN_RELEASE
    );
    capture(window, scene, "selected-yandex-release", cx)?;

    press(window, "workspace-back", cx)?;
    wait_route(window, MAIN_PROVIDER, ObjectKind::Artist, MAIN_ARTIST, cx).await?;
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        snapshot(window, cx)?;
        let (restored, maximum) = window.update(cx, |view, _, _| {
            (scroll_position(view), view.scroll.max_offset().y)
        })?;
        if (restored - scroll).abs() < px(2.) {
            break;
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "Back restored scroll to {restored:?}; expected {scroll:?}, maximum {maximum:?}"
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    let returned = capture(window, scene, "restored-after-back", cx)?;
    assert!(active_tab(&returned, "artist-section-releases"));
    assert_eq!(discography_count(&returned), 1);
    assert_eq!(focused_control(&returned), Some(named(&linked).as_str()));
    wait_visible_release(window, &linked, cx).await?;

    let mut output = None;
    if scene.name == "wide" {
        press(
            window,
            &format!("artist-release-play-yandex-music-{LINK_ALBUM}"),
            cx,
        )?;
        let editions = [
            reference(MAIN_PROVIDER, ObjectKind::Album, MAIN_ALBUM),
            reference(LINK_PROVIDER, ObjectKind::Album, LINK_ALBUM),
        ];
        wait_for(
            window,
            cx,
            "local PCM from a confirmed album edition",
            |view, cx| {
                matches!(view.player_snapshot.status, Status::Playing)
                    && view.player.read(cx).position() > 0.05
                    && view.player.read(cx).current().is_some_and(|entry| {
                        entry
                            .track
                            .album_ref
                            .as_ref()
                            .is_some_and(|ref_id| editions.contains(ref_id))
                    })
            },
        )
        .await?;
        output = Some(sample_audio_output(window, cx).await?);
        capture(window, scene, "playing-selected-source", cx)?;
        press(window, "workspace-back", cx)?;
        wait_route(window, MAIN_PROVIDER, ObjectKind::Artist, MAIN_ARTIST, cx).await?;
        wait_control(
            window,
            "filtered artist returned from playback",
            cx,
            |tree| node(tree, &linked).map(|_| linked.clone()),
        )
        .await?;
    }

    press(window, "artist-type-ep", cx)?;
    let empty = capture(window, scene, "empty", cx)?;
    assert!(node(&empty, "artist-discography-empty").is_some());
    assert_eq!(discography_count(&empty), 0);
    press(window, "artist-source-spotify", cx)?;
    let multi = capture(window, scene, "multi-source-ep", cx)?;
    assert_eq!(discography_count(&multi), 1);
    assert!(node(&multi, &ep).is_some());
    press(window, "artist-filter-reset", cx)?;
    assert_eq!(discography_count(&capture(window, scene, "reset", cx)?), 4);

    window.update(cx, |view, native, cx| {
        view.show_music_page(Page::Artists, native, cx)
    })?;
    let library = wait_control(window, "artist in library", cx, |tree| {
        row_id(tree, "library-row-", MAIN_PROVIDER.display_name())
            .or_else(|| row_id(tree, "library-row-", ""))
    })
    .await?;
    press(window, &library, cx)?;
    wait_route(window, MAIN_PROVIDER, ObjectKind::Artist, MAIN_ARTIST, cx).await?;
    open_releases(window, cx).await?;
    wait_control(window, "combined discography from library", cx, |tree| {
        (discography_count(tree) == 4).then(|| "artist-discography".into())
    })
    .await?;
    assert_eq!(canonical_id(window, cx).await?, artist_catalog_id);
    capture(window, scene, "from-library", cx)?;

    window.update(cx, |view, native, cx| {
        let album = reference(LINK_PROVIDER, ObjectKind::Album, LINK_ALBUM);
        let url = album.url().unwrap();
        view.submit_catalog(ObjectKind::Album, url, native, cx);
    })?;
    wait_route(window, LINK_PROVIDER, ObjectKind::Album, LINK_ALBUM, cx).await?;
    let displayed_credit = window
        .update(cx, |view, _, _| {
            view.displayed_music_object()
                .and_then(|detail| detail.data.as_ref())
                .and_then(|scope| scope.page.artist_credits.first()?.reference.clone())
        })?
        .ok_or_else(|| io::Error::other("Missing artist credit on displayed album"))?;
    press(window, "music-object-artist-0", cx)?;
    wait_route(
        window,
        displayed_credit.provider,
        ObjectKind::Artist,
        &displayed_credit.id,
        cx,
    )
    .await?;
    assert_eq!(canonical_id(window, cx).await?, artist_catalog_id);
    window.update(cx, |view, native, cx| {
        view.show_music_page(Page::Artists, native, cx)
    })?;
    open_artist_from_address(window, LINK_ARTIST, cx)?;
    wait_route(window, LINK_PROVIDER, ObjectKind::Artist, LINK_ARTIST, cx).await?;
    open_releases(window, cx).await?;
    wait_control(window, "same releases on confirmed source", cx, |tree| {
        (discography_count(tree) == 4).then(|| "artist-discography".into())
    })
    .await?;
    assert_eq!(canonical_id(window, cx).await?, artist_catalog_id);
    capture(window, scene, "from-confirmed-artist", cx)?;
    open_artist_from_address(window, OTHER_ARTIST, cx)?;
    wait_route(window, LINK_PROVIDER, ObjectKind::Artist, OTHER_ARTIST, cx).await?;
    open_releases(window, cx).await?;
    let other = capture(window, scene, "same-name-unrelated", cx)?;
    let namesake_catalog_id = canonical_id(window, cx).await?;
    assert_ne!(namesake_catalog_id, artist_catalog_id);
    assert_eq!(discography_count(&other), 1);
    assert!(node(&other, &release_id(LINK_PROVIDER, OTHER_ALBUM)).is_some());
    assert!(node(&other, &linked).is_none());

    if let Some(folder) = env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE") {
        fs::write(
            PathBuf::from(folder).join(scene.name).join("result.json"),
            serde_json::to_vec_pretty(&json!({
                "window_dip": [scene.width, scene.height], "scale": if scene.scaled { 1.5 } else { 1.0 },
                "high_contrast": scene.contrast, "reduced_motion": scene.reduced_motion,
                "search_library_and_album_credit": true, "linked_edition_card_count": 1, "deluxe_separate": true,
                "audience_biographies_and_genres_have_separate_provider_labels": true,
                "yandex_album_id": LINK_ALBUM, "restored_tab_filter_scroll_and_focus": true,
                "keyboard_focused_release_control_is_fully_visible": true,
                "played_confirmed_album_edition": scene.name == "wide",
                "wasapi_output": output,
                "showed_yandex_snapshot_without_credentials": true,
                "unrelated_artist_id": OTHER_ARTIST,
                "confirmed_aliases_catalog_id": artist_catalog_id,
                "namesake_catalog_id": namesake_catalog_id,
            }))?,
        )?;
    }
    println!(
        "{}: search, library, 4 releases, Yandex album, Back and independent namesake",
        scene.name
    );
    Ok(())
}

fn open_artist_from_address(
    window: WindowHandle<MainView>,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let url = reference(LINK_PROVIDER, ObjectKind::Artist, id)
        .url()
        .unwrap();
    window.update(cx, |view, native, cx| {
        view.submit_catalog(ObjectKind::Artist, url, native, cx)
    })
}

pub(super) async fn open_releases(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let id = "artist-section-releases";
    wait_control(window, "releases tab", cx, |tree| {
        node(tree, id).map(|_| id.into())
    })
    .await?;
    press(window, id, cx)
}

async fn wait_route(
    window: WindowHandle<MainView>,
    provider: ProviderId,
    kind: ObjectKind,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let expected = reference(provider, kind, id);
    wait_for(window, cx, id, |view, _| {
        view.workspace
            .routes
            .current()
            .music_target()
            .is_some_and(|target| {
                target.object == expected
                    && target.profile.as_deref() == Some(profile_id(provider).as_str())
            })
            && view.music_semantics_for_capture()["details"]["title"].is_string()
    })
    .await
}

pub(super) async fn canonical_id(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
) -> gpui::Result<String> {
    wait_for(window, cx, "persisted catalogue ID", |view, _| {
        view.workspace.routes.current().catalog_id().is_some()
    })
    .await?;
    window.update(cx, |view, _, _| {
        view.workspace
            .routes
            .current()
            .catalog_id()
            .unwrap()
            .as_str()
            .to_owned()
    })
}

pub(super) fn assert_persisted_alias(
    store: &Store,
    kind: ObjectKind,
    provider: ProviderId,
    native_id: &str,
    canonical: &str,
) -> gpui::Result<()> {
    let id = CatalogId::parse(canonical).unwrap();
    let binding = CatalogBinding::new(
        reference(provider, kind, native_id),
        Some(profile_id(provider)),
        None,
    )
    .unwrap();
    assert_eq!(store.get_catalog_binding(&binding)?.as_ref(), Some(&id));
    let entity = store.catalog_entity(&id)?.unwrap();
    assert_eq!(entity.kind, kind);
    assert!(
        entity
            .bindings
            .iter()
            .any(|stored| stored.object == binding.object && stored.profile == binding.profile)
    );
    Ok(())
}

pub(super) fn capture(
    window: WindowHandle<MainView>,
    scene: Scene,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let tree = serde_json::from_str::<Value>(&draw(window, scene.name, name, cx)?)?;
    let scale = if scene.scaled { 1.5 } else { 1.0 };
    assert_eq!(tree["frame"]["scale_factor"].as_f64(), Some(scale));
    if let Some(folder) = env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE") {
        let file = PathBuf::from(folder)
            .join(scene.name)
            .join(format!("{name}.png"));
        assert_eq!(
            image::image_dimensions(file)?,
            (
                (scene.width as f64 * scale) as u32,
                (scene.height as f64 * scale) as u32
            )
        );
    }
    Ok(tree)
}

pub(super) fn snapshot(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<Value> {
    AnyWindowHandle::from(window).update(cx, |_, native, cx| {
        native.simulate_next_frame(cx);
        native.draw(cx).clear(cx);
        let tree = native
            .debug_a11y_tree_json()
            .ok_or_else(|| io::Error::other("Missing accessibility tree"))?;
        Ok(serde_json::from_str(&tree)?)
    })?
}

pub(super) async fn wait_control(
    window: WindowHandle<MainView>,
    description: &str,
    cx: &mut AsyncApp,
    find: impl Fn(&Value) -> Option<String>,
) -> gpui::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(id) = find(&snapshot(window, cx)?) {
            return Ok(id);
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!("Missing control: {description}")).into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

async fn wait_visible_release(
    window: WindowHandle<MainView>,
    release: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let expected = named(release);
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let tree = snapshot(window, cx)?;
        let focused = focused_control(&tree) == Some(expected.as_str());
        let bounds = window.update(cx, |view, _, _| {
            view.artist_release_focus_bounds_for_capture()
        })?;
        if focused
            && let Some((control, viewport)) = bounds
            && control.size.height > px(0.)
            && control.size.width > px(0.)
            && control.top() >= viewport.top() - px(1.)
            && control.bottom() <= viewport.bottom() + px(1.)
            && control.left() >= viewport.left() - px(1.)
            && control.right() <= viewport.right() + px(1.)
        {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "Focused release control {release} clipped in workspace: focus={focused}, bounds={bounds:?}"
            ))
            .into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
}

pub(super) async fn sample_audio_output(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    if env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref() == Ok("1") {
        let state = window.update(cx, |view, _, cx| view.sound_state_for_capture(cx))?;
        let state = state.ok_or_else(|| io::Error::other("Missing capture audio state"))?;
        assert_eq!(state["audio_output"], "null");
        println!("Isolated playback {state}");
        return Ok(Value::Null);
    }
    let start = Instant::now();
    loop {
        window.update(cx, |view, _, cx| {
            view.sample_fluid_glass_audio_for_capture(start.elapsed(), cx);
        })?;
        snapshot(window, cx)?;
        let (levels, status, position, recording) = window.update(cx, |view, _, cx| {
            let player = view.player.read(cx);
            (
                view.fluid_glass_audio_for_capture(cx),
                view.fluid_glass_audio_status_for_capture(cx),
                player.position(),
                player.current().map(
                    |entry| json!({"track_id": entry.track.id, "album": entry.track.album_ref}),
                ),
            )
        })?;
        let signal = levels.iter().any(|&band| band > f32::EPSILON);
        if signal || start.elapsed() > Duration::from_secs(5) {
            let evidence = json!({
                "signal": signal, "bands": levels, "position_seconds": position,
                "queued_recording": recording,
                "status": status.map(|(diagnostic, playing)| json!({
                    "diagnostic": diagnostic, "process_audio_playing": playing
                })),
            });
            println!("Wide confirmed edition WASAPI output {evidence}");
            return Ok(evidence);
        }
        cx.background_executor()
            .timer(Duration::from_millis(40))
            .await;
    }
}

pub(super) fn press(
    window: WindowHandle<MainView>,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    focus_control(window, id, cx)?;
    key(window, &Keystroke::parse("enter")?, cx)
}

pub(super) fn focus_control(
    window: WindowHandle<MainView>,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let formatted = if id.starts_with("Name(") || id.starts_with("NamedInteger(") {
        id.into()
    } else {
        named(id)
    };
    let tree = snapshot(window, cx)?;
    if !nodes(&tree).any(|item| item["element_id"] == formatted) {
        return Err(io::Error::other(format!("Missing keyboard target: {formatted}")).into());
    }
    let tab = Keystroke::parse("tab")?;
    for _ in 0..=tree["frame"]["tab_stop_count"].as_u64().unwrap_or(64) {
        if focused_control(&snapshot(window, cx)?) == Some(formatted.as_str()) {
            return Ok(());
        }
        key(window, &tab, cx)?;
    }
    Err(io::Error::other(format!("Tab did not reach {formatted}")).into())
}

pub(super) fn focused_control(tree: &Value) -> Option<&str> {
    let focus = tree["gpui_focus"].as_str()?;
    tree["nodes"][focus]["element_id"].as_str()
}

fn row_id(tree: &Value, prefix: &str, source: &str) -> Option<String> {
    nodes(tree).find_map(|item| {
        let id = item["element_id"].as_str()?;
        let label = item["aria"]["label"].as_str()?;
        (id.contains(prefix) && label.contains(TITLE) && label.contains(source)).then(|| id.into())
    })
}

pub(super) fn nodes(tree: &Value) -> impl Iterator<Item = &Value> {
    tree["nodes"]
        .as_object()
        .into_iter()
        .flat_map(|items| items.values())
}

pub(super) fn node<'a>(tree: &'a Value, id: &str) -> Option<&'a Value> {
    let id = named(id);
    nodes(tree).find(|item| item["element_id"] == id)
}

pub(super) fn scroll_position(view: &MainView) -> gpui::Pixels {
    crate::ui::components::scrollbar::scroll_offset(&view.scroll)
}

pub(super) fn named(id: &str) -> String {
    format!("Name({id:?})")
}

fn release_id(provider: ProviderId, id: &str) -> String {
    format!("artist-release-open-{}-{id}", provider.as_str())
}

pub(super) fn active_tab(tree: &Value, id: &str) -> bool {
    node(tree, id)
        .is_some_and(|tab| tab["aria"]["role"] == "Tab" && tab["aria"]["selected"] == true)
}

fn discography_count(tree: &Value) -> usize {
    nodes(tree)
        .filter(|item| {
            item["element_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("Name(\"artist-release-open-"))
        })
        .count()
}

fn discography_order(tree: &Value) -> Vec<&str> {
    let mut order = Vec::new();
    let mut pending = vec![&tree["root"]];
    while let Some(id) = pending.pop().and_then(Value::as_str) {
        let item = &tree["nodes"][id];
        if let Some(id) = item["element_id"]
            .as_str()
            .and_then(|id| id.strip_prefix("Name(\""))
            .and_then(|id| id.strip_suffix("\")"))
            .filter(|id| id.starts_with("artist-release-open-"))
        {
            order.push(id);
        }
        pending.extend(item["children"].as_array().into_iter().flatten().rev());
    }
    order
}
