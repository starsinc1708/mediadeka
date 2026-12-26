use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

mod art;
mod mask;

use gpui::{AsyncApp, QuitMode, WindowHandle};
use serde_json::Value;

use crate::{
    model::PublicLink,
    music::{
        ArtistDetails, MusicPage, ObjectKind, ObjectRef, ReleaseDetails, ReleaseKind, ScopedPage,
        independent::{CatalogDetail, CatalogError, CatalogHit},
    },
    playlist::{Media, PlaylistKey, PlaylistTrack},
    providers::{Home, Profile, ProviderId},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{AccountSummary, Snapshot, Store},
    ui::{
        CaptureLayout, MainView, application, open_capture_window,
        workspace::{LocalTrackTarget, MusicTarget, Route},
    },
};

use super::{
    super::Detail,
    enable_accessibility,
    unified_artist::{SCENES, Scene, capture, named, node, nodes, press},
    wait_for,
};

const CHILD: &str = "MEDIADEKA_UNIFIED_PAGES_SCENE";
const EVIDENCE: &str = "MEDIADEKA_NATIVE_RELATED_EVIDENCE";
const TEST: &str = concat!(module_path!(), "::native_unified_music_pages");
const TITLE: &str = "Длинное название для сравнения одного и того же объекта";

#[test]
#[ignore = "captures five music detail kinds in isolated native Windows D3D11 windows"]
fn native_unified_music_pages() {
    let Some(mode) = env::var_os(CHILD) else {
        let output = env::var_os(EVIDENCE).map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/acceptance/unified-music-pages")
        });
        fs::create_dir_all(&output).unwrap();
        let run = tempfile::Builder::new()
            .prefix("frames-")
            .tempdir_in(output)
            .unwrap()
            .keep();
        println!("Native page evidence: {}", run.display());
        for scene in SCENES {
            let profile = tempfile::tempdir().unwrap();
            let test = TEST.split_once("::").unwrap().1;
            let output = Command::new(env::current_exe().unwrap())
                .args(["--exact", test, "--ignored", "--nocapture"])
                .env(CHILD, scene.name)
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .env("MEDIADEKA_LOCALIZATION_CAPTURE", "1")
                .env("HTTP_PROXY", "http://127.0.0.1:1")
                .env("HTTPS_PROXY", "http://127.0.0.1:1")
                .env(EVIDENCE, &run)
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}: {}{}",
                scene.name,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    };
    let scene = SCENES
        .into_iter()
        .find(|scene| Some(scene.name) == mode.to_str())
        .unwrap();
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    art::seed(&profile).unwrap();
    crate::ui::playlist::acceptance::write_capture_silence(&profile.join("shape-silence.wav"))
        .unwrap();
    let id = {
        let store = Store::open(&profile).unwrap();
        assert!(store.accounts().unwrap().is_empty());
        store.create_local_playlist(TITLE, &[]).unwrap()
    };
    let outcome = Arc::new(Mutex::new(None));
    let done = outcome.clone();
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                *done.lock().unwrap() = Some(check(scene, id, &profile, cx).await);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    outcome.lock().unwrap().take().unwrap().unwrap();
}

async fn check(scene: Scene, playlist: i64, profile: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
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
    for (space, connected) in [("guest", false), ("connected", true)] {
        window.update(cx, |view, _, cx| {
            let request = view.state.begin(Intent::Startup);
            view.state.finish(
                &request,
                Screen::Home(HomeView {
                    session: ActiveSession::Guest,
                    content: HomeContent::Fresh(Snapshot::received(Home {
                        title: String::new(),
                        items: vec![],
                        sections: vec![],
                    })),
                    accounts: connected
                        .then(|| AccountSummary {
                            provider: ProviderId::Spotify,
                            profile: Profile {
                                id: "fixture".into(),
                                name: "Fixture".into(),
                            },
                        })
                        .into_iter()
                        .collect(),
                    switch_issue: None,
                }),
            );
            view.set_fluid_high_contrast_for_capture(scene.contrast, cx);
            cx.notify();
        })?;
        connected_pages(window, scene, space, connected, cx)?;
        public_pages(window, scene, space, connected, cx).await?;
        local_pages(window, scene, space, playlist, profile, cx).await?;
    }
    window.update(cx, |_, native, _| native.remove_window())?;
    Ok(())
}

fn connected_pages(
    window: WindowHandle<MainView>,
    scene: Scene,
    space: &str,
    connected: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for (name, kind, single) in [
        ("track", ObjectKind::Track, false),
        ("album", ObjectKind::Album, false),
        ("single", ObjectKind::Album, true),
        ("artist", ObjectKind::Artist, false),
    ] {
        window.update(cx, |view, _, cx| {
            let target = MusicTarget {
                object: ObjectRef {
                    provider: ProviderId::Spotify,
                    id: name.into(),
                    kind,
                },
                title: TITLE.into(),
                profile: connected.then(|| "fixture".into()),
                artwork: None,
            };
            let mut page = MusicPage::new(target.object.clone(), target.title.clone());
            page.single = single;
            if kind == ObjectKind::Album {
                page.release_details = Some(ReleaseDetails {
                    kind: Some(if single {
                        ReleaseKind::Single
                    } else {
                        ReleaseKind::Album
                    }),
                    ..Default::default()
                });
            }
            if kind == ObjectKind::Artist {
                page.artist_details = Some(ArtistDetails::default());
            }
            let mut detail = Detail::new(target.clone());
            detail.data = Some(ScopedPage {
                page: Arc::new(page),
                profile: target.profile.clone(),
                receipt: None,
            });
            view.music.object = Some(detail);
            view.workspace.routes.push(Route::Object(target));
            cx.notify();
        })?;
        let tree = capture(window, scene, &format!("{space}-{name}"), cx)?;
        check_hero(&tree, "music-object-title", "music-object-artwork");
        for id in [
            "music-release-source",
            "music-track-source",
            "music-artist-source",
            "music-object-play",
        ] {
            assert!(node(&tree, id).is_none(), "{name}: {id}");
        }
        if single {
            assert_eq!(
                window.update(cx, |v, _, _| {
                    v.music_semantics_for_capture()["details"]["release_kind"].clone()
                })?,
                "single"
            );
        }
    }
    Ok(())
}

async fn public_pages(
    window: WindowHandle<MainView>,
    scene: Scene,
    space: &str,
    connected: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for (name, kind, resource, typed) in [
        ("track", ObjectKind::Track, "recording", None),
        ("uncredited", ObjectKind::Track, "recording", None),
        ("artist", ObjectKind::Artist, "artist", None),
        (
            "album",
            ObjectKind::Album,
            "release",
            Some(ReleaseKind::Album),
        ),
        (
            "single",
            ObjectKind::Album,
            "release",
            Some(ReleaseKind::Single),
        ),
    ] {
        let id = if typed == Some(ReleaseKind::Single) {
            "30000000-1111-2222-3333-666666666666"
        } else {
            "10000000-1111-2222-3333-666666666666"
        };
        let link = PublicLink {
            platform: "musicbrainz".into(),
            kind,
            id: id.into(),
            url: format!("https://musicbrainz.org/{resource}/{id}"),
        };
        window.update(cx, |view, _, cx| {
            let mut hit = CatalogHit::new(link.clone(), TITLE.into());
            hit.artwork = Some(art::COVER.to_owned());
            hit.release_kind = typed;
            if name == "track" {
                hit.artists.push("Fixture".into());
            }
            view.workspace
                .routes
                .push(Route::PublicMusic { link: link.clone() });
            view.music.public_hint = Some(hit.clone());
            view.set_public_detail_for_focus_test(
                Some(Ok(CatalogDetail {
                    item: hit,
                    related: if kind == ObjectKind::Album {
                        let mut row =
                            CatalogHit::new(public_recording(), "Трек с точной связью".into());
                        row.artists.push("Fixture".into());
                        vec![row]
                    } else {
                        vec![]
                    },
                    partial: false,
                })),
                cx,
            );
        })?;
        art::visible(window, cx).await?;
        let frame = format!("{space}-public-{name}");
        let tree = capture(window, scene, &frame, cx)?;
        let folder = PathBuf::from(env::var_os(EVIDENCE).unwrap()).join(scene.name);
        let size = art::check(
            &folder.join(format!("{frame}.png")),
            kind == ObjectKind::Artist,
        )?;
        if connected {
            let guest = art::check(
                &folder.join(format!("guest-public-{name}.png")),
                kind == ObjectKind::Artist,
            )?;
            assert!(
                size[0].abs_diff(guest[0]) <= 2 && size[1].abs_diff(guest[1]) <= 2,
                "layout changed when an account was added: {guest:?} -> {size:?}"
            );
        }
        check_hero(&tree, "public-music-title", "music-object-artwork");
        let kind_label = match typed {
            Some(ReleaseKind::Album) => crate::tr!("track.album"),
            Some(ReleaseKind::Single) => crate::tr!("catalog.single"),
            _ => kind.label(),
        };
        assert_eq!(
            node(&tree, "public-music-kind").and_then(|n| n["aria"]["label"].as_str()),
            Some(kind_label)
        );
        for id in [
            "public-music-rights",
            "public-music-facts",
            "public-music-artwork-source",
            "public-track-original-0",
            "public-music-download",
            "native-catalog-page",
            "native-watch-progress",
            "native-watch-unknown",
        ] {
            assert!(node(&tree, id).is_none());
        }
        assert!(node(&tree, "public-music-details").is_some_and(clickable));
        let play = node(&tree, "public-music-listen");
        assert_eq!(play.is_some(), name == "track");
        assert_eq!(
            node(&tree, "public-music-availability").is_some(),
            name == "uncredited"
        );
        let track = match kind {
            ObjectKind::Track => play.map(|button| (button, TITLE)),
            ObjectKind::Album => Some((
                node(&tree, "public-track-listen-0").unwrap(),
                "Трек с точной связью",
            )),
            _ => None,
        };
        if let Some((button, title)) = track {
            assert!(clickable(button));
            assert_eq!(
                button["aria"]["label"],
                crate::trf!("acq.listen-named", name = title)
            );
            assert_eq!(
                button["aria"]["description"],
                crate::tr!("independent.auto-download")
            );
        }
        for id in ["music-object-play", "native-play-local"] {
            assert!(node(&tree, id).is_none());
        }
    }
    if scene.name == "wide" {
        press(window, "public-music-details", cx)?;
        let expanded = super::unified_artist::snapshot(window, cx)?;
        for id in [
            "public-music-download",
            "public-track-original-0",
            "native-catalog-page",
        ] {
            assert!(node(&expanded, id).is_some_and(clickable), "{id}");
        }
        press(window, "public-music-details", cx)?;
        let dest = public_recording();
        press(window, &format!("public-music-related-0-{}", dest.url), cx)?;
        let target = Route::PublicMusic { link: dest };
        assert!(window.update(cx, |v, _, _| {
            v.workspace.routes.current().same_destination(&target)
        })?);
    }
    window.update(cx, |view, _, cx| {
        view.set_public_detail_for_focus_test(None, cx)
    })?;
    let loading = capture(window, scene, &format!("{space}-public-loading"), cx)?;
    assert!(node(&loading, "public-music-loading").is_some());
    window.update(cx, |view, _, cx| {
        view.set_public_detail_for_focus_test(Some(Err(CatalogError::Unavailable)), cx)
    })?;
    let offline = capture(window, scene, &format!("{space}-public-offline"), cx)?;
    assert!(node(&offline, "public-music-error").is_some());
    Ok(())
}

async fn local_pages(
    window: WindowHandle<MainView>,
    scene: Scene,
    space: &str,
    playlist: i64,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for (file, exists) in [("not-mounted.wav", false), ("shape-silence.wav", true)] {
        let path = profile.join(file);
        window.update(cx, |view, window, cx| {
            let track = PlaylistTrack {
                id: path.to_string_lossy().into_owned(),
                title: TITLE.into(),
                artist: "Fixture".into(),
                artists: vec![],
                artist_credits: vec![],
                album: None,
                album_ref: None,
                artwork: None,
                added: None,
                duration: None,
                media: Some(Media::File(path)),
            };
            view.navigate(
                Route::LocalTrack(Box::new(LocalTrackTarget {
                    key: PlaylistKey::Local(playlist),
                    track,
                })),
                window,
                cx,
            );
        })?;
        super::unified_artist::wait_control(
            window,
            "completed local file availability",
            cx,
            |tree| {
                if exists {
                    node(tree, "music-object-play")
                        .filter(|n| clickable(n))
                        .map(|_| named("music-object-play"))
                } else {
                    node(tree, "music-track-availability")
                        .filter(|n| n["aria"]["label"] == crate::tr!("catalog.audio-unavailable"))
                        .map(|_| named("music-track-availability"))
                }
            },
        )
        .await?;
        let local = capture(window, scene, &format!("{space}-local-track-{exists}"), cx)?;
        check_hero(&local, "music-object-title", "music-object-artwork");
        assert!(node(&local, "music-track-source").is_none());
        if !exists {
            assert!(node(&local, "music-object-play").is_none_or(|n| !clickable(n)));
        }
    }
    window.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(playlist, window, cx)
    })?;
    wait_for(window, cx, "empty local playlist", |view, _| {
        view.playlist_status_for_capture() == Some(Ok(0))
    })
    .await?;
    let empty = capture(window, scene, &format!("{space}-local-playlist"), cx)?;
    check_hero(&empty, "playlist-title", "playlist-hero-artwork");
    assert!(node(&empty, "playlist-play").is_none());
    Ok(())
}

fn check_hero(tree: &Value, title: &str, artwork: &str) {
    for (id, role) in [(title, "Heading"), (artwork, "Image")] {
        let id = named(id);
        let matches: Vec<_> = nodes(tree).filter(|n| n["element_id"] == id).collect();
        assert_eq!(matches.len(), 1, "duplicate or missing {id}");
        assert_eq!(matches[0]["aria"]["role"], role, "{id}");
        if role == "Heading" {
            assert_eq!(matches[0]["aria"]["label"], TITLE, "{id}");
        }
    }
}

fn public_recording() -> PublicLink {
    let id = "20000000-1111-2222-3333-666666666666";
    PublicLink {
        platform: "musicbrainz".into(),
        kind: ObjectKind::Track,
        id: id.into(),
        url: format!("https://musicbrainz.org/recording/{id}"),
    }
}

fn clickable(n: &Value) -> bool {
    n["aria"]["on_action"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
}
