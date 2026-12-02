use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command as Process,
    sync::{Arc, Mutex},
    time::Instant,
};

use gpui::{AnyWindowHandle, AsyncApp, QuitMode};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use super::*;
mod torrserver;
mod visual;
use crate::{
    playback::{Playback, QueueEntry, SoundSource},
    playlist::{Media, PlaylistKey, PlaylistTrack},
    ui::{CaptureLayout, application, open_capture_window},
};
pub(super) use visual::take_visual_selection;

const TEST: &str = "ui::video::tests::native_local_video_restores_after_close";
const QUIT_TEST: &str = "ui::video::tests::native_local_video_restores_after_app_quit";
const FIXTURE: &str = "MEDIADEKA_LOCAL_VIDEO_FIXTURE";
const QUIT_PHASE: &str = "MEDIADEKA_LOCAL_VIDEO_QUIT_PHASE";
const SEEK: f64 = 5.5;
const QUIT_SEEK: f64 = 5.2;
const QUIT_POSITION_MS: u64 = 6000;

#[test]
#[ignore = "requires a native Windows desktop, bundled libmpv and FFmpeg on PATH"]
fn native_local_video_restores_after_close() {
    let evidence = env::var_os("MEDIADEKA_LOCAL_VIDEO_EVIDENCE").map(PathBuf::from);
    if let Some(media) = env::var_os(FIXTURE) {
        let result = Arc::new(Mutex::new(None));
        let completed = Arc::clone(&result);
        application()
            .with_quit_mode(QuitMode::Explicit)
            .run(move |cx| {
                cx.spawn(async move |cx| {
                    let outcome = check(cx, PathBuf::from(media), evidence.as_deref()).await;
                    *completed.lock().unwrap() = Some(outcome);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        result.lock().unwrap().take().unwrap().unwrap();
        return;
    }

    let profile = tempfile::tempdir().unwrap();
    let fixture = profile.path().join("Движение.mkv");
    generate_video(&fixture);
    let encode = Process::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "24",
        ])
        .arg(profile.path().join("music.wav"))
        .output()
        .unwrap();
    assert!(
        encode.status.success(),
        "{}",
        String::from_utf8_lossy(&encode.stderr)
    );
    run_child(TEST, &fixture, profile.path(), None);
}

#[test]
#[ignore = "requires a native Windows desktop and bundled libmpv"]
fn native_local_video_restores_after_app_quit() {
    if let Some(media) = env::var_os(FIXTURE) {
        let reopen = env::var(QUIT_PHASE).unwrap() == "reopen";
        let result = Arc::new(Mutex::new(None));
        let completed = Arc::clone(&result);
        application()
            .with_quit_mode(QuitMode::Explicit)
            .run(move |cx| {
                cx.spawn(async move |cx| {
                    let outcome = check_app_quit(cx, PathBuf::from(media), reopen).await;
                    *completed.lock().unwrap() = Some(outcome);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        result.lock().unwrap().take().unwrap().unwrap();
        return;
    }

    let profile = tempfile::tempdir().unwrap();
    let fixture = profile.path().join("Движение.mkv");
    crate::playback::video::tests::write_sparse_fixture(&fixture);
    run_child(QUIT_TEST, &fixture, profile.path(), Some("save"));
    run_child(QUIT_TEST, &fixture, profile.path(), Some("reopen"));
}

fn generate_video(fixture: &Path) {
    let encode = Process::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:sample_rate=48000",
            "-t",
            "12",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(fixture)
        .output()
        .unwrap();
    assert!(
        encode.status.success(),
        "{}",
        String::from_utf8_lossy(&encode.stderr)
    );
}

fn run_child(test: &str, fixture: &Path, profile: &Path, phase: Option<&str>) {
    let mut child = Process::new(env::current_exe().unwrap());
    child
        .args([test, "--exact", "--ignored", "--nocapture"])
        .env(FIXTURE, fixture)
        .env("MEDIADEKA_PROFILE_DIR", profile);
    if let Some(phase) = phase {
        child.env(QUIT_PHASE, phase);
    }
    let output = child.output().unwrap();
    let log = [output.stdout, output.stderr].concat();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&log));
    println!("{}", String::from_utf8_lossy(&log));
}

async fn check_app_quit(cx: &mut AsyncApp, fixture: PathBuf, reopen: bool) -> gpui::Result<()> {
    let main = main_window(cx)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    let video = open_selected(main, cx, fixture, deadline).await?;
    wait(cx, deadline, "video loaded before app quit", |cx| {
        video.update(cx, |view, _, _| {
            view.status.status == Status::Ready && view.status.seekable
        })
    })
    .await?;
    if !reopen {
        video.update(cx, |view, _, cx| view.seek(QUIT_SEEK, cx))?;
    }
    wait(cx, deadline, "confirmed video position", |cx| {
        video.update(cx, |view, _, _| {
            view.status.paused && view.status.position_ms.abs_diff(QUIT_POSITION_MS) <= 150
        })
    })
    .await?;
    println!(
        "App quit phase reopened={reopen}, sparse seek {QUIT_SEEK:.1} s, confirmed position {QUIT_POSITION_MS} ms."
    );
    Ok(())
}

fn main_window(cx: &mut AsyncApp) -> gpui::Result<WindowHandle<MainView>> {
    capture_main(cx, 800., 400.)
}

fn capture_main(
    cx: &mut AsyncApp,
    width: f32,
    height: f32,
) -> gpui::Result<WindowHandle<MainView>> {
    cx.update(|cx| {
        open_capture_window(
            cx,
            CaptureLayout {
                width,
                height,
                reduced_motion: true,
            },
        )
    })
}

async fn check(cx: &mut AsyncApp, fixture: PathBuf, evidence: Option<&Path>) -> gpui::Result<()> {
    if let Some(evidence) = evidence {
        fs::create_dir_all(evidence)?;
    }
    let main = main_window(cx)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    main.update(cx, |view, _, cx| {
        view.player
            .update(cx, |bar, cx| bar.command(cx, Playback::request_devices));
    })?;
    let mut device = None;
    wait(cx, deadline, "WASAPI output", |cx| {
        device = main.update(cx, |view, _, cx| {
            view.player
                .read(cx)
                .video_test_audio_outputs()
                .1
                .iter()
                .find(|device| device.id.starts_with("wasapi/"))
                .map(|device| device.id.clone())
        })?;
        Ok(device.is_some())
    })
    .await?;
    let device = device.unwrap();
    main.update(cx, |view, _, cx| {
        view.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.select_device(device.clone()))
        });
    })?;
    wait(cx, deadline, "selected audio output", |cx| {
        main.update(cx, |view, _, cx| {
            view.player.read(cx).video_test_audio_outputs().0 == device
        })
    })
    .await?;
    let entry = QueueEntry {
        playlist: PlaylistKey::Local(1),
        playlist_revision: None,
        index: 0,
        track: PlaylistTrack {
            id: "generated-audio".into(),
            title: "Тестовый звук".into(),
            artist: String::new(),
            artists: Vec::new(),
            artist_credits: Vec::new(),
            album_ref: None,
            album: None,
            artwork: None,
            added: None,
            duration: Some(24),
            media: Some(Media::File(fixture.with_file_name("music.wav"))),
        },
        recommendations: Vec::new(),
    };
    main.update(cx, |view, _, cx| {
        view.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.play(vec![entry], 0))
        });
    })?;
    wait(cx, deadline, "initial audio", |cx| {
        main.update(cx, |view, _, cx| {
            let bar = view.player.read(cx);
            bar.current_sound_source() == Some(SoundSource::LocalFile) && bar.position() > 0.3
        })
    })
    .await?;
    let video = open_selected(main, cx, fixture.clone(), deadline).await?;
    let audio_position = main.update(cx, |view, _, cx| {
        view.player.update(cx, |bar, cx| {
            assert!(bar.dormant());
            assert_eq!(bar.current_index(), Some(0));
            let position = bar.position();
            assert!(position > 0.);
            bar.command(cx, Playback::toggle_pause);
            assert!(bar.dormant());
            position
        })
    })?;
    wait(cx, deadline, "initial video frame", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.status == Status::Ready && view.picture.read(cx).frame_size().is_some()
        })
    })
    .await?;
    let first = capture(video, cx, evidence, "video-open")?;
    video.update(cx, |view, _, cx| {
        assert!(view.status.paused);
        assert!(view.send(Command::TogglePause, cx));
    })?;
    wait(cx, deadline, "playing video", |cx| {
        video.update(cx, |view, _, _| {
            !view.status.paused && view.status.position_ms >= 500
        })
    })
    .await?;
    let playing = capture(video, cx, evidence, "video-playing")?;
    assert_ne!(first, playing);
    video.update(cx, |view, _, cx| {
        assert!(view.send(Command::TogglePause, cx))
    })?;
    wait(cx, deadline, "paused video", |cx| {
        video.update(cx, |view, _, _| view.status.paused)
    })
    .await?;
    let previous = video.update(cx, |view, _, cx| {
        assert!(view.status.seekable);
        let frame = view.picture.read(cx).stats().shown;
        view.seek(SEEK, cx);
        frame
    })?;
    wait(cx, deadline, "paused exact seek", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.paused
                && view.status.position_ms.abs_diff(5500) <= 150
                && view.picture.read(cx).stats().shown > previous
        })
    })
    .await?;
    let sought = capture(video, cx, evidence, "video-seek")?;
    assert_ne!(playing, sought);
    video.update(cx, |_, window, _| window.resize(size(px(680.), px(440.))))?;
    wait(cx, deadline, "video resize", |cx| {
        video.update(cx, |_, window, _| {
            (f32::from(window.viewport_size().width) - 680.).abs() <= 2.
        })
    })
    .await?;
    capture(video, cx, evidence, "video-resize")?;
    video.update(cx, |_, window, _| window.toggle_fullscreen())?;
    wait(cx, deadline, "video fullscreen", |cx| {
        video.update(cx, |_, window, _| window.is_fullscreen())
    })
    .await?;
    capture(video, cx, evidence, "video-fullscreen")?;
    video.update(cx, |_, window, _| window.toggle_fullscreen())?;
    wait(cx, deadline, "video windowed", |cx| {
        video.update(cx, |_, window, _| !window.is_fullscreen())
    })
    .await?;
    close(video, cx, deadline).await?;
    cx.background_executor()
        .timer(Duration::from_millis(240))
        .await;
    main.update(cx, |view, _, cx| {
        let bar = view.player.read(cx);
        assert!(bar.dormant());
        assert_eq!(bar.current_sound_source(), None);
        assert_eq!(bar.position(), audio_position);
    })?;
    let reopened = open_selected(main, cx, fixture, deadline).await?;
    wait(cx, deadline, "restored video", |cx| {
        reopened.update(cx, |view, _, cx| {
            view.status.status == Status::Ready
                && view.status.paused
                && view.status.position_ms.abs_diff(5500) <= 150
                && view.picture.read(cx).frame_size().is_some()
        })
    })
    .await?;
    capture(reopened, cx, evidence, "video-reopened")?;
    let reject_checkpoint = crate::runtime::database()
        .spawn(|| -> gpui::Result<()> {
            let profile = crate::storage::Store::profile_directory()?;
            rusqlite::Connection::open(profile.join("mediadeka.sqlite3"))?.execute_batch(
                "CREATE TRIGGER test_video_checkpoint_failure
             BEFORE INSERT ON local_video_resume
             BEGIN SELECT RAISE(FAIL, 'test checkpoint failure'); END;",
            )?;
            Ok(())
        })
        .await;
    reject_checkpoint?;
    request_close(reopened, cx)?;
    wait(
        cx,
        deadline,
        "video save fails after renderer stopped",
        |cx| {
            reopened.update(cx, |view, _, _| {
                view.save_error.is_some() && matches!(view.status.status, Status::Stopped(Some(_)))
            })
        },
    )
    .await?;
    reopened.update(cx, |view, window, _| view.close_without_saving(window))?;
    wait(cx, deadline, "close video after save error", |cx| {
        Ok(reopened.update(cx, |_, _, _| ()).is_err())
    })
    .await?;
    main.update(cx, |view, _, cx| {
        view.player
            .update(cx, |bar, cx| bar.command(cx, Playback::toggle_pause));
    })?;
    wait(cx, deadline, "explicit music resume", |cx| {
        main.update(cx, |view, _, cx| {
            let bar = view.player.read(cx);
            bar.current_sound_source() == Some(SoundSource::LocalFile)
                && bar.position() >= audio_position
                && bar.video_test_audio_outputs().0 == device
        })
    })
    .await?;
    println!(
        "Native video displayed live frames, restored {SEEK:.1} s, and music waited for explicit resume."
    );
    Ok(())
}

async fn open_selected(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    path: PathBuf,
    deadline: Instant,
) -> gpui::Result<WindowHandle<VideoWindow>> {
    main.update(cx, |view, window, cx| {
        view.local_video.window = None;
        view.open_selected_video(path, window, cx);
    })?;
    wait_opened(main, cx, deadline).await
}

async fn wait_opened(
    main: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    deadline: Instant,
) -> gpui::Result<WindowHandle<VideoWindow>> {
    let mut opened = None;
    wait(cx, deadline, "video window after audio stop", |cx| {
        opened = main
            .update(cx, |view, _, _| view.local_video.window)?
            .filter(|handle| handle.update(cx, |_, _, _| ()).is_ok());
        Ok(opened.is_some())
    })
    .await?;
    Ok(opened.unwrap())
}

async fn wait(
    cx: &mut AsyncApp,
    deadline: Instant,
    stage: &str,
    mut ready: impl FnMut(&mut AsyncApp) -> gpui::Result<bool>,
) -> gpui::Result<()> {
    while !ready(cx)? {
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("timed out during {stage}")).into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    Ok(())
}

async fn close(
    video: WindowHandle<VideoWindow>,
    cx: &mut AsyncApp,
    deadline: Instant,
) -> gpui::Result<()> {
    request_close(video, cx)?;
    wait(cx, deadline, "native video close", |cx| {
        Ok(video.update(cx, |_, _, _| ()).is_err())
    })
    .await
}

fn request_close(video: WindowHandle<VideoWindow>, cx: &mut AsyncApp) -> gpui::Result<()> {
    video.update(cx, |_, window, _| -> gpui::Result<()> {
        let handle = window.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("expected a Win32 video window").into());
        };
        if unsafe { PostMessageW(handle.hwnd.get() as _, WM_CLOSE, 0, 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    })?
}

fn capture(
    video: WindowHandle<VideoWindow>,
    cx: &mut AsyncApp,
    evidence: Option<&Path>,
    name: &str,
) -> gpui::Result<Vec<[u8; 3]>> {
    AnyWindowHandle::from(video).update(cx, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image()?;
        if let Some(directory) = evidence {
            image.save(directory.join(format!("{name}.png")))?;
        }
        let pixels = video_pixels(&image);
        assert!(
            pixels
                .iter()
                .filter(|[r, g, b]| (*r).max(*g).max(*b) > 160)
                .count()
                > 25,
            "{name} had no video pixels"
        );
        Ok(pixels)
    })?
}

fn video_pixels(image: &image::RgbaImage) -> Vec<[u8; 3]> {
    (0..image.height() * 3 / 4)
        .step_by(13)
        .flat_map(|y| {
            (0..image.width()).step_by(13).map(move |x| {
                let [r, g, b, _] = image.get_pixel(x, y).0;
                [r, g, b]
            })
        })
        .collect()
}
