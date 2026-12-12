use super::*;
use crate::{
    music::{ArtistProfile, ScopedPage},
    playlist::{Media, PlaylistTrack},
    providers::HomeItem,
    ui::{music::detail::Detail, workspace::Route},
};

#[test]
#[ignore = "opens a native GPUI window with large offline album and artist fixtures"]
fn large_object_scrolls_into_virtual_rows() {
    const CHILD: &str = "MEDIADEKA_LARGE_OBJECT_CHILD";
    if env::var_os(CHILD).is_none() {
        let directory = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "ui::music::detail::related_acceptance::large_objects::large_object_scrolls_into_virtual_rows",
                "--ignored",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("MEDIADEKA_PROFILE_DIR", directory.path())
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let result = Arc::new(Mutex::new(None));
    let completion = result.clone();
    application().run(move |cx| {
        cx.spawn(async move |cx| {
            *completion.lock().unwrap() = Some(check_objects(cx).await);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    result.lock().unwrap().take().unwrap().unwrap();
}

async fn check_objects(cx: &mut AsyncApp) -> gpui::Result<()> {
    let window = cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width: 1100.,
                height: 680.,
                reduced_motion: true,
            },
        )
    })?;
    enable_accessibility(window, false, cx)?;
    window.update(cx, |view, _, cx| view.show_combined_home_for_capture(cx))?;
    for kind in [ObjectKind::Album, ObjectKind::Artist] {
        window.update(cx, |view, _, cx| {
            let object = ObjectRef::native(ProviderId::YandexMusic, kind, "900001".into()).unwrap();
            let title = format!("Offline {}", kind.path());
            let mut page = MusicPage::new(object.clone(), title.clone());
            page.tracks = (0..10000)
                .map(|i| PlaylistTrack {
                    id: i.to_string(),
                    title: format!("Fixture track {i:05}"),
                    artist: "Performer".into(),
                    artists: vec![],
                    artist_credits: vec![],
                    album: None,
                    album_ref: None,
                    artwork: None,
                    added: None,
                    duration: Some(71),
                    media: Some(Media::File("fixture.wav".into())),
                })
                .collect();
            if kind == ObjectKind::Artist {
                page.releases = (1..=240)
                    .map(|i| HomeItem {
                        id: format!("album:{i}"),
                        title: format!("Fixture release {i:03}"),
                        subtitle: String::new(),
                        artwork: None,
                        url: None,
                    })
                    .collect();
            }
            let target = MusicTarget {
                object,
                title,
                profile: None,
                artwork: None,
            };
            view.workspace.routes.push(Route::Object(target.clone()));
            let mut detail = Detail::new(target);
            let data = ScopedPage {
                page: Arc::new(page),
                profile: None,
                receipt: None,
            };
            if kind == ObjectKind::Artist {
                detail.set_artist(Some(ArtistProfile::from_source(data.clone())));
            }
            detail.data = Some(data);
            view.music.object = Some(detail);
            view.scroll.set_offset(point(px(0.), px(0.)));
            view.focus_workspace_page();
            cx.notify();
        })?;
        if kind == ObjectKind::Artist {
            let overview = draw(window, "large-objects", "artist-overview", cx)?;
            assert!(overview.contains("Fixture track 00004"));
            assert!(!overview.contains("Fixture track 00005"));
            assert!(!overview.contains("artist-filter-types"));
            unified_artist::press(window, "music-artist-show-tracks", cx)?;
            let tracks = unified_artist::snapshot(window, cx)?;
            assert!(unified_artist::active_tab(&tracks, "artist-section-tracks"));
        }
        let initial = draw(window, "large-objects", kind.path(), cx)?;
        assert!(initial.contains("Fixture track 00000"));
        assert!(!initial.contains("Fixture track 05000"));
        window.update(cx, |view, window, cx| window.focus(&view.focus, cx))?;
        check_tab_scroll(window, cx).await.map_err(|error| {
            io::Error::other(format!("{} keyboard traversal: {error:#}", kind.path()))
        })?;
        let extent = window.update(cx, |view, _, _| view.scroll.max_offset().y)?;
        assert!(extent > px(300000.), "extent {extent:?}");
        window.update(cx, |view, _, cx| {
            view.scroll.set_offset(point(px(0.), -extent * 0.5));
            cx.notify();
        })?;
        let middle = draw(
            window,
            "large-objects",
            &format!("{}-middle", kind.path()),
            cx,
        )?;
        assert!(middle.contains("Fixture track 05") || middle.contains("Fixture track 04"));
        assert!(!middle.contains("Fixture track 02500"));
        assert!(middle.matches("music-track-title-").count() < 100);
        window.update(cx, |view, _, cx| {
            view.scroll.set_offset(point(px(0.), -extent));
            cx.notify();
        })?;
        let bottom = draw(window, "large-objects", &format!("{}-end", kind.path()), cx)?;
        assert!(bottom.contains("Fixture track 09998"));
        if kind == ObjectKind::Artist {
            window.update(cx, |view, window, cx| {
                view.scroll.set_offset(point(px(0.), px(0.)));
                window.focus(&view.focus, cx);
                cx.notify();
            })?;
            unified_artist::press(window, "artist-section-releases", cx)?;
            let start = draw(window, "large-objects", "artist-releases", cx)?;
            assert!(!start.contains("Fixture release 120"));
            window.update(cx, |view, _, cx| {
                view.scroll
                    .set_offset(point(px(0.), -view.scroll.max_offset().y));
                cx.notify();
            })?;
            let end = draw(window, "large-objects", "artist-releases-end", cx)?;
            assert!(end.contains("Fixture release 240"));
            assert!(!end.contains("Fixture release 120"));
            assert!(end.matches("artist-release-open-").count() < 100);
        }
    }
    Ok(())
}

async fn check_tab_scroll(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let tab = Keystroke::parse("tab")?;
    let mut entry = Vec::new();
    for _ in 0..80 {
        let tree: Value = serde_json::from_str(&draw(window, "", "", cx)?)?;
        let focus = unified_artist::focused_control(&tree);
        if focus == Some("NamedInteger(\"music-track\", 0)") {
            break;
        }
        entry.push(focus.map(str::to_owned));
        key(window, &tab, cx)?;
    }
    assert!(entry.len() < 80, "Could not tab into tracks: {entry:?}");
    for (stroke, indices) in [
        ("tab", (1..=16).collect::<Vec<_>>()),
        ("shift-tab", (0..16).rev().collect()),
    ] {
        let stroke = Keystroke::parse(stroke)?;
        for index in indices {
            let expected = format!("NamedInteger(\"music-track\", {index})");
            let mut found = false;
            let mut trace = Vec::new();
            for _ in 0..8 {
                key(window, &stroke, cx)?;
                cx.background_executor()
                    .timer(Duration::from_millis(15))
                    .await;
                let tree: Value = serde_json::from_str(&draw(window, "", "", cx)?)?;
                let focus = unified_artist::focused_control(&tree);
                trace.push((
                    focus.map(str::to_owned),
                    window.update(cx, |view, _, _| {
                        (view.scroll.offset().y, view.scroll.bounds())
                    })?,
                ));
                if focus == Some(&expected) {
                    found = true;
                    break;
                }
                if let Some(other) =
                    focus.filter(|id| id.starts_with("NamedInteger(\"music-track\""))
                {
                    return Err(
                        io::Error::other(format!("Expected {expected}, reached {other}")).into(),
                    );
                }
            }
            assert!(found, "Tab never reached {expected}: {trace:?}");
            if index == 16 {
                let offset = window.update(cx, |view, _, _| view.scroll.offset().y)?;
                assert!(
                    offset < px(-300.),
                    "Focused row 16 remains outside viewport at {offset:?}"
                );
            }
        }
    }
    Ok(())
}
