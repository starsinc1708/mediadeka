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
            *completion.lock().unwrap() = Some(check_objects(cx));
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    result.lock().unwrap().take().unwrap().unwrap();
}

fn check_objects(cx: &mut AsyncApp) -> gpui::Result<()> {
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
            detail.show_all_tracks = true;
            view.music.object = Some(detail);
            view.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        })?;
        let initial = draw(window, "large-objects", kind.path(), cx)?;
        assert!(initial.contains("Fixture track 00000"));
        assert!(!initial.contains("Fixture track 05000"));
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
        if kind == ObjectKind::Artist {
            assert!(bottom.contains("Fixture release 240"));
            assert!(!bottom.contains("Fixture release 120"));
            assert!(bottom.matches("artist-release-open-").count() < 100);
        } else {
            assert!(bottom.contains("Fixture track 09998"));
        }
    }
    Ok(())
}
