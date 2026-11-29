use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

use gpui::{AsyncApp, WindowHandle, px, size};
use serde_json::{Value, json};

use crate::{
    music::{MusicPage, ObjectKind, region},
    providers::{Home, ProviderId},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{Snapshot, Store},
    ui::{
        CaptureLayout, MainView, application, components::scrollbar::set_handle_offset,
        open_capture_window,
    },
};

use super::{
    draw, enable_accessibility,
    unified_artist::{
        SCENES, Scene, canonical_id, capture,
        fixture::{age_snapshot, profile_id, reference},
        node, nodes, scroll_position, snapshot, wait_control,
    },
    unified_release::fixture::{
        self, DELUXE_TITLE, SPOTIFY_ALBUM, SPOTIFY_ARTIST, SPOTIFY_DELUXE, STANDARD, YANDEX_ALBUM,
        YANDEX_ARTIST,
    },
    wait_for,
};

const TEST: &str =
    "ui::music::detail::related_acceptance::track_plays::native_catalogue_track_plays";
const CHILD: &str = "MEDIADEKA_NATIVE_TRACK_PLAYS_MODE";
const PHASE: &str = "MEDIADEKA_NATIVE_TRACK_PLAYS_PHASE";
const EVIDENCE: &str = "MEDIADEKA_TRACK_PLAYS_EVIDENCE";
const SPOTIFY: ProviderId = ProviderId::Spotify;
const YANDEX: ProviderId = ProviderId::YandexMusic;
type ExpectedCounts = [Option<(u64, &'static str)>; 4];
const SPOTIFY_RELEASE: ExpectedCounts = [
    Some((1_234_567, "1\u{202f}234\u{202f}567 прослушиваний")),
    Some((0, "0 прослушиваний")),
    None,
    None,
];
const SPOTIFY_WITH_YANDEX_PEER: ExpectedCounts = [
    SPOTIFY_RELEASE[0],
    SPOTIFY_RELEASE[1],
    Some((0, "0 прослушиваний · Яндекс Музыка")),
    None,
];
const YANDEX_RELEASE: ExpectedCounts = [
    Some((987_654, "987\u{202f}654 прослушивания")),
    Some((2_000, "2\u{202f}000 прослушиваний")),
    Some((0, "0 прослушиваний")),
    None,
];
const SPOTIFY_POPULAR: ExpectedCounts = [
    Some((1, "1 прослушивание")),
    Some((0, "0 прослушиваний")),
    None,
    None,
];
const YANDEX_POPULAR: ExpectedCounts = [
    Some((2, "2 прослушивания")),
    None,
    Some((0, "0 прослушиваний")),
    None,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Original,
    Restart,
    Disconnected,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Restart => "restart",
            Self::Disconnected => "disconnected",
        }
    }
}

#[test]
#[ignore = "checks source-specific track counts and cached reopens in native Windows GPUI/D3D11"]
fn native_catalogue_track_plays() {
    let Ok(mode) = env::var(CHILD) else {
        let evidence = env::var_os(EVIDENCE)
            .or_else(|| env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target/acceptance/catalog-track-plays")
            });
        let mut failures = Vec::new();
        for scene in SCENES {
            let profile = tempfile::tempdir().unwrap();
            seed(profile.path()).unwrap();
            for phase in [Phase::Original, Phase::Restart, Phase::Disconnected] {
                match phase {
                    Phase::Original => {}
                    Phase::Restart => {
                        age_snapshot(
                            profile.path(),
                            YANDEX,
                            &format!("album:{YANDEX_ALBUM}"),
                            4 * 24 * 60 * 60 * 1000,
                        )
                        .unwrap();
                        age_snapshot(
                            profile.path(),
                            YANDEX,
                            &format!("artist:{YANDEX_ARTIST}"),
                            2 * 60 * 60 * 1000,
                        )
                        .unwrap();
                    }
                    Phase::Disconnected => {
                        let store = Store::open(profile.path()).unwrap();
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
                    }
                }
                let result = Command::new(env::current_exe().unwrap())
                    .args(["--exact", TEST, "--ignored", "--nocapture"])
                    .env(CHILD, scene.name)
                    .env(PHASE, phase.name())
                    .env("MEDIADEKA_PROFILE_DIR", profile.path())
                    .env("MEDIADEKA_NATIVE_RELATED_EVIDENCE", &evidence)
                    .env("MEDIADEKA_GUI", "3")
                    .env("HTTP_PROXY", "http://127.0.0.1:1")
                    .env("HTTPS_PROXY", "http://127.0.0.1:1")
                    .status()
                    .unwrap();
                if !result.success() {
                    failures.push(format!("{}/{}: {result}", scene.name, phase.name()));
                    break;
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join(", "));
        return;
    };
    let scene = SCENES.into_iter().find(|scene| scene.name == mode).unwrap();
    let phase = [Phase::Original, Phase::Restart, Phase::Disconnected]
        .into_iter()
        .find(|phase| {
            env::var(PHASE)
                .as_deref()
                .is_ok_and(|value| value == phase.name())
        })
        .unwrap();
    let result = Arc::new(Mutex::new(None));
    let completion = result.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            *completion.lock().unwrap() = Some(verify(scene, phase, cx).await);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    result.lock().unwrap().take().unwrap().unwrap();
}

fn seed(path: &Path) -> gpui::Result<()> {
    fixture::seed(path)?;
    let store = Store::open(path)?;
    let region = region();
    for (provider, album, artist, peer, peer_artist, release_counts, popular_counts) in [
        (
            SPOTIFY,
            SPOTIFY_ALBUM,
            SPOTIFY_ARTIST,
            YANDEX,
            YANDEX_ARTIST,
            SPOTIFY_RELEASE,
            SPOTIFY_POPULAR,
        ),
        (
            YANDEX,
            YANDEX_ALBUM,
            YANDEX_ARTIST,
            SPOTIFY,
            SPOTIFY_ARTIST,
            YANDEX_RELEASE,
            YANDEX_POPULAR,
        ),
    ] {
        let account = store.account(provider, &profile_id(provider))?.unwrap();
        let release_slot = format!("album:{album}");
        let mut release = store
            .music_snapshot::<MusicPage>(provider, Some(&account), &region, &release_slot)?
            .unwrap();
        set_counts(&mut release, release_counts);
        assert!(store.save_music_snapshot(
            provider,
            Some(&account),
            &region,
            &release_slot,
            &release
        )?);
        let artist_slot = format!("artist:{artist}");
        let mut page = store
            .music_snapshot::<MusicPage>(provider, Some(&account), &region, &artist_slot)?
            .unwrap();
        page.tracks = release.tracks[..popular_counts.len()].to_vec();
        page.artist_details
            .as_mut()
            .unwrap()
            .profile_links
            .push(reference(peer, ObjectKind::Artist, peer_artist));
        set_counts(&mut page, popular_counts);
        assert!(store.save_music_snapshot(
            provider,
            Some(&account),
            &region,
            &artist_slot,
            &page
        )?);
    }
    Ok(())
}

fn set_counts(page: &mut MusicPage, counts: ExpectedCounts) {
    page.track_play_counts = page
        .tracks
        .iter()
        .zip(counts)
        .filter_map(|(track, count)| count.map(|(count, _)| (track.id.clone(), count)))
        .collect();
}

async fn verify(scene: Scene, phase: Phase, cx: &mut AsyncApp) -> gpui::Result<()> {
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
    let result = verify_window(window, scene, phase, cx).await;
    if result.is_err() {
        let _ = draw(window, scene.name, &format!("failed-{}", phase.name()), cx);
    }
    result
}

async fn verify_window(
    window: WindowHandle<MainView>,
    scene: Scene,
    phase: Phase,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let accounts = Store::open_default()?.accounts()?;
    assert_eq!(
        accounts.iter().any(|account| account.provider == SPOTIFY),
        phase != Phase::Disconnected
    );
    assert!(accounts.iter().any(|account| account.provider == YANDEX));
    window.update(cx, |view, _, cx| {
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
        view.set_fluid_high_contrast_for_capture(scene.contrast, cx);
        assert_eq!(view.fluid_high_contrast(cx), scene.contrast);
        assert_eq!(view.reduced_motion, scene.reduced_motion);
    })?;
    let folder =
        PathBuf::from(env::var_os("MEDIADEKA_NATIVE_RELATED_EVIDENCE").unwrap()).join(scene.name);
    let mut checks = Vec::new();
    let phase_name = phase.name();
    let (provider, native_album, album_counts, native_artist, popular) =
        if phase == Phase::Disconnected {
            (
                YANDEX,
                YANDEX_ALBUM,
                YANDEX_RELEASE,
                YANDEX_ARTIST,
                YANDEX_POPULAR,
            )
        } else {
            (
                SPOTIFY,
                SPOTIFY_ALBUM,
                SPOTIFY_WITH_YANDEX_PEER,
                SPOTIFY_ARTIST,
                SPOTIFY_POPULAR,
            )
        };
    open_alias(window, SPOTIFY, ObjectKind::Album, SPOTIFY_ALBUM, cx)?;
    wait_data(window, provider, ObjectKind::Album, native_album, cx).await?;
    if phase != Phase::Disconnected {
        let id = "release-source-metadata-yandex-music";
        wait_control(window, "known Yandex album version", cx, |tree| {
            node(tree, id).map(|_| id.into())
        })
        .await?;
    }
    let album = canonical_id(window, cx).await?;
    let track_total = fixture::expected_tracks(provider, STANDARD).len();
    checks.push(
        record(
            window,
            scene,
            &format!("album-{}-{phase_name}", provider.as_str()),
            track_total,
            album_counts,
            cx,
        )
        .await?,
    );

    open_alias(window, SPOTIFY, ObjectKind::Artist, SPOTIFY_ARTIST, cx)?;
    wait_data(window, provider, ObjectKind::Artist, native_artist, cx).await?;
    if phase == Phase::Original {
        let id = "artist-profile-source-yandex-music";
        wait_control(window, "confirmed artist aliases", cx, |tree| {
            node(tree, id).map(|_| id.into())
        })
        .await?;
    }
    let artist = canonical_id(window, cx).await?;
    checks.push(
        record(
            window,
            scene,
            &format!("artist-{}-{phase_name}", provider.as_str()),
            popular.len(),
            popular,
            cx,
        )
        .await?,
    );

    open_alias(window, YANDEX, ObjectKind::Album, YANDEX_ALBUM, cx)?;
    wait_data(window, provider, ObjectKind::Album, native_album, cx).await?;
    assert_eq!(canonical_id(window, cx).await?, album);
    checks.push(
        record(
            window,
            scene,
            &format!("album-alternate-alias-{phase_name}"),
            track_total,
            album_counts,
            cx,
        )
        .await?,
    );
    open_alias(window, YANDEX, ObjectKind::Artist, YANDEX_ARTIST, cx)?;
    wait_data(window, provider, ObjectKind::Artist, native_artist, cx).await?;
    assert_eq!(canonical_id(window, cx).await?, artist);
    checks.push(
        record(
            window,
            scene,
            &format!("artist-alternate-alias-{phase_name}"),
            popular.len(),
            popular,
            cx,
        )
        .await?,
    );
    let hero = if phase == Phase::Original {
        Some(verify_hero(window, scene, cx).await?)
    } else {
        let prior: Value = serde_json::from_slice(&fs::read(folder.join("original.json"))?)?;
        assert_eq!(prior["album_id"], album);
        assert_eq!(prior["artist_id"], artist);
        None
    };
    fs::write(
        folder.join(format!("{phase_name}.json")),
        serde_json::to_vec_pretty(&json!({
            "phase": phase_name, "window_dip": [scene.width, scene.height], "dpi": if scene.scaled { 150 } else { 100 },
            "high_contrast": scene.contrast, "reduced_motion": scene.reduced_motion,
            "album_id": album, "artist_id": artist,
            "displayed_provider": provider.as_str(), "hero": hero,
            "spotify_disconnected": phase == Phase::Disconnected, "rows": checks,
        }))?,
    )?;
    println!(
        "{} / {phase_name}: exact source, full count, genuine zero and omitted row",
        scene.name
    );
    Ok(())
}

fn open_alias(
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

async fn verify_hero(
    window: WindowHandle<MainView>,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    open_alias(window, SPOTIFY, ObjectKind::Album, SPOTIFY_ALBUM, cx)?;
    wait_data(window, SPOTIFY, ObjectKind::Album, SPOTIFY_ALBUM, cx).await?;
    let mut normal = hero_state(window, cx)?;
    let collapse_distance = normal.hero_height - 68.;
    if normal.max_scroll < collapse_distance + 20. {
        let required_height = normal.height - (collapse_distance + 20. - normal.max_scroll);
        resize(window, normal.width, required_height.max(400.), cx).await?;
        normal = hero_state(window, cx)?;
    }
    assert!(
        normal.max_scroll >= normal.hero_height - 68.,
        "not enough room for normal collapse: {normal:?}"
    );
    let normal_before = hero_frame(window, scene, "hero-normal-before", STANDARD, false, cx)?;
    move_scroll(window, normal_before.max_scroll, cx)?;
    let normal_after = hero_frame(window, scene, "hero-normal-after", STANDARD, false, cx)?;
    assert!(
        normal_after.scroll > 50. && normal_after.hero_height < normal_before.hero_height - 10.,
        "regular scroll should collapse the hero: {normal_before:?} -> {normal_after:?}"
    );

    open_alias(window, SPOTIFY, ObjectKind::Album, SPOTIFY_DELUXE, cx)?;
    wait_data(window, SPOTIFY, ObjectKind::Album, SPOTIFY_DELUXE, cx).await?;
    resize(window, scene.width as f32, 620., cx).await?;
    for _ in 0..12 {
        let current = hero_state(window, cx)?;
        if (6. ..=24.).contains(&current.max_scroll) {
            break;
        }
        let height = if current.max_scroll > 0. {
            current.height + current.max_scroll - 15.
        } else {
            current.height - 38.
        };
        resize(window, current.width, height.max(400.), cx).await?;
    }
    let short_before = hero_frame(window, scene, "hero-short-before", DELUXE_TITLE, true, cx)?;
    assert!(
        (6. ..=24.).contains(&short_before.max_scroll),
        "positive short scroll required: {short_before:?}"
    );
    move_scroll(window, short_before.max_scroll, cx)?;
    let short_after = hero_frame(window, scene, "hero-short-after", DELUXE_TITLE, true, cx)?;
    assert!(
        short_after.scroll >= 5.
            && (short_after.hero_height - short_before.hero_height).abs() <= 1.
            && (short_after.cover - short_before.cover).abs() <= 1.,
        "short scroll resized the hero: {short_before:?} -> {short_after:?}"
    );
    Ok(json!({
        "short": {"before": short_before.json(), "after": short_after.json(), "title_and_spotify_link_visible_to_accessibility": true},
        "normal": {"before": normal_before.json(), "after": normal_after.json()},
    }))
}

#[derive(Debug)]
struct HeroState {
    width: f32,
    height: f32,
    max_scroll: f32,
    scroll: f32,
    hero_height: f32,
    cover: f32,
}

impl HeroState {
    fn json(&self) -> Value {
        json!({"viewport_dip": [self.width, self.height], "max_scroll_dip": self.max_scroll,
            "scroll_dip": self.scroll, "hero_height_dip": self.hero_height, "cover_dip": self.cover})
    }
}

fn hero_state(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<HeroState> {
    snapshot(window, cx)?;
    window.update(cx, |view, native, cx| {
        let viewport = native.viewport_size();
        let content = view.adaptive_content(native);
        let compact = content.compact() || viewport.height < px(560.);
        let hero = view
            .object_hero_scroll(content.width, compact, cx)
            .ok_or_else(|| io::Error::other("Missing release hero"))?;
        Ok(HeroState {
            width: f32::from(viewport.width),
            height: f32::from(viewport.height),
            max_scroll: f32::from(view.scroll.max_offset().y),
            scroll: f32::from(scroll_position(view)),
            hero_height: f32::from(hero.height()),
            cover: hero.artwork_size(),
        })
    })?
}

async fn resize(
    window: WindowHandle<MainView>,
    width: f32,
    height: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    window.update(cx, |view, native, _| {
        set_handle_offset(&view.scroll, px(0.));
        native.resize(size(px(width), px(height)));
        native.refresh();
    })?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let viewport = window.update(cx, |_, native, _| native.viewport_size())?;
        if (f32::from(viewport.width) - width).abs() <= 2.
            && (f32::from(viewport.height) - height).abs() <= 2.
        {
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            return Err(io::Error::other(format!(
                "Timed out resizing native client to {width} × {height} DIP: {viewport:?}"
            ))
            .into());
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(25))
            .await;
    }
}

fn move_scroll(window: WindowHandle<MainView>, offset: f32, cx: &mut AsyncApp) -> gpui::Result<()> {
    window.update(cx, |view, native, _| {
        if set_handle_offset(&view.scroll, px(offset)) {
            native.refresh();
        }
    })
}

fn hero_frame(
    window: WindowHandle<MainView>,
    scene: Scene,
    name: &str,
    title: &str,
    expect_link: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<HeroState> {
    let state = hero_state(window, cx)?;
    let tree: Value = serde_json::from_str(&draw(window, scene.name, name, cx)?)?;
    assert_eq!(
        tree["frame"]["scale_factor"].as_f64(),
        Some(if scene.scaled { 1.5 } else { 1. })
    );
    assert_eq!(
        node(&tree, "music-object-title").unwrap()["aria"]["label"],
        title,
        "{name}"
    );
    if expect_link {
        assert!(
            nodes(&tree).any(|item| {
                item["aria"]["role"] == "Link"
                    && item["aria"]["label"] == "Открыть в Mediadeka · Spotify"
            }),
            "{name}: Spotify link missing from short-scroll hero"
        );
    }
    Ok(state)
}

async fn wait_data(
    window: WindowHandle<MainView>,
    provider: ProviderId,
    kind: ObjectKind,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let object = reference(provider, kind, id);
    let profile = profile_id(provider);
    let mut tracks = fixture::expected_tracks(
        provider,
        if id == SPOTIFY_DELUXE {
            DELUXE_TITLE
        } else {
            STANDARD
        },
    );
    if kind == ObjectKind::Artist {
        tracks.truncate(SPOTIFY_POPULAR.len());
    }
    wait_for(window, cx, id, |view, _| {
        view.displayed_music_object()
            .and_then(|detail| detail.data.as_ref())
            .is_some_and(|scope| {
                scope.page.reference == object
                    && scope.profile.as_deref() == Some(profile.as_str())
                    && scope
                        .page
                        .tracks
                        .iter()
                        .map(|track| &track.id)
                        .eq(tracks.iter())
            })
    })
    .await
}

async fn record(
    window: WindowHandle<MainView>,
    scene: Scene,
    name: &str,
    track_total: usize,
    counts: ExpectedCounts,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let first_id = "music-track-play-count-0";
    wait_control(window, name, cx, |tree| {
        node(tree, first_id).map(|_| first_id.into())
    })
    .await?;
    if counts == SPOTIFY_WITH_YANDEX_PEER {
        let borrowed = "music-track-play-count-2";
        wait_control(
            window,
            "attributed count from the confirmed peer",
            cx,
            |tree| {
                node(tree, borrowed).and_then(|item| {
                    (item["aria"]["label"] == SPOTIFY_WITH_YANDEX_PEER[2].unwrap().1)
                        .then(|| borrowed.into())
                })
            },
        )
        .await?;
    }
    let prior = if scene.width < 1000 {
        Some(window.update(cx, |view, native, _| {
            let prior = scroll_position(view);
            if set_handle_offset(&view.scroll, px(148.)) {
                native.refresh();
            }
            prior
        })?)
    } else {
        None
    };
    let tree = capture(window, scene, name, cx)?;
    if let Some(prior) = prior {
        window.update(cx, |view, native, _| {
            if set_handle_offset(&view.scroll, prior) {
                native.refresh();
            }
        })?;
    }
    assert!(node(&tree, "release-profile-sources").is_none());
    assert!(!nodes(&tree).any(|item| {
        item["aria"]["label"] == "Треки на площадке"
            || item["element_id"].as_str().is_some_and(|id| {
                id.starts_with("Name(\"release-source-spotify\"")
                    || id.starts_with("Name(\"release-source-yandex-music\"")
            })
    }));
    let rendered_tracks = nodes(&tree)
        .filter(|item| {
            item["element_id"]
                .as_str()
                .is_some_and(|id| id.starts_with("Name(\"music-track-title-"))
        })
        .count();
    assert_eq!(rendered_tracks, track_total, "{name}: one track list");
    if track_total > 6 {
        assert_eq!(
            node(&tree, "music-track-title-0").unwrap()["aria"]["label"],
            node(&tree, "music-track-title-6").unwrap()["aria"]["label"],
            "{name}: deliberate repeated recording retained"
        );
    }
    let mut observed = Vec::new();
    for (index, expected) in counts.into_iter().enumerate() {
        let track_id = format!("music-track-title-{index}");
        assert!(
            node(&tree, &track_id).is_some(),
            "{name}: missing track row {index}"
        );
        let id = format!("music-track-play-count-{index}");
        let actual = node(&tree, &id);
        match expected {
            Some((value, label)) => {
                let actual =
                    actual.ok_or_else(|| io::Error::other(format!("{name}: missing {id}")))?;
                assert_eq!(actual["aria"]["role"], "Label", "{name}: {id}");
                assert_eq!(actual["aria"]["label"], label, "{name}: {id}");
                observed
                    .push(json!({"row": index, "value": value, "label": actual["aria"]["label"]}));
            }
            None => {
                assert!(actual.is_none(), "{name}: unexpected {id}");
                observed.push(json!({"row": index, "value": null, "label": null}));
            }
        }
    }
    Ok(json!({"frame": name, "tracklist_rows": rendered_tracks, "native_row_labels": observed}))
}
