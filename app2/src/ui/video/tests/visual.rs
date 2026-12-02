use std::cell::{Cell, RefCell};

use gpui::{InputEvent as _, KeyUpEvent, Keystroke};
use serde_json::{Value, json};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GetClientRect, GetForegroundWindow, GetWindowRect, IsWindowVisible, SIZE_RESTORED,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetWindowPos,
        WM_GETOBJECT, WM_SIZE,
    },
};

use super::*;

const TEST: &str = "ui::video::tests::visual::native_silent_local_video_visual";
const EVIDENCE: &str = "MEDIADEKA_SILENT_VIDEO_EVIDENCE";
const SCENE: &str = "MEDIADEKA_SILENT_VIDEO_SCENE";
const SCENES: [(&str, f32, f32); 2] = [("1920x1080", 1920., 1080.), ("800x400", 800., 400.)];
const OPEN: &str = "open-local-video";
const UIA_ROOT_OBJECT_ID: isize = -25;

thread_local! {
    static SELECTION: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static OFFSCREEN_CHILD: Cell<bool> = const { Cell::new(false) };
}

pub(in crate::ui::video) fn take_visual_selection() -> Option<PathBuf> {
    SELECTION.take()
}

pub(in crate::ui::video) fn visual_open_active() -> bool {
    OFFSCREEN_CHILD.get()
}

struct OffscreenChild;

impl Drop for OffscreenChild {
    fn drop(&mut self) {
        OFFSCREEN_CHILD.set(false);
    }
}

#[test]
#[ignore = "requires native Windows desktop, bundled libmpv and ffprobe on PATH"]
fn native_silent_local_video_visual() {
    let output = PathBuf::from(env::var_os(EVIDENCE).expect("set the video evidence directory"));
    fs::create_dir_all(&output).unwrap();
    let output = output.canonicalize().unwrap();
    let Ok(scene) = env::var(SCENE) else {
        for (scene, _, _) in SCENES {
            let profile = tempfile::tempdir().unwrap();
            let child = Process::new(env::current_exe().unwrap())
                .args([TEST, "--exact", "--ignored", "--nocapture"])
                .env(EVIDENCE, &output)
                .env(SCENE, scene)
                .env("MEDIADEKA_PROFILE_DIR", profile.path())
                .output()
                .unwrap();
            let log = [child.stdout, child.stderr].concat();
            fs::write(output.join(format!("{scene}.log")), &log).unwrap();
            assert!(child.status.success(), "{}", String::from_utf8_lossy(&log));
        }
        return;
    };
    let (_, width, height) = SCENES.into_iter().find(|entry| entry.0 == scene).unwrap();
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    assert!(fs::read_dir(&profile).unwrap().next().is_none());
    let output = output.join(scene);
    fs::create_dir(&output).unwrap();
    let fixtures = tempfile::tempdir().unwrap();
    let valid = fixtures.path().join("Движение.mkv");
    let invalid = fixtures.path().join("Нечитаемое видео.mkv");
    fs::write(
        &valid,
        include_bytes!("../../../playback/video/fixtures/sparse-ffv1-resize.mkv"),
    )
    .unwrap();
    fs::write(&invalid, b"not a Matroska stream").unwrap();
    verify_video_only(&valid, &output);

    let result = Arc::new(Mutex::new(None));
    let completed = Arc::clone(&result);
    assert!(!OFFSCREEN_CHILD.replace(true));
    let _offscreen = OffscreenChild;
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            assert!(visual_open_active());
            cx.spawn(async move |cx| {
                let result = check(cx, valid, invalid, &output, width, height).await;
                *completed.lock().unwrap() = Some(result);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    result.lock().unwrap().take().unwrap().unwrap();
}

fn verify_video_only(path: &Path, output: &Path) {
    let probe = Process::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_packets",
            "-show_entries",
            "stream=codec_type,codec_name,nb_read_packets:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    let result: Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(
        result["streams"],
        json!([{ "codec_type": "video", "codec_name": "ffv1", "nb_read_packets": "12" }])
    );
    let duration = result["format"]["duration"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((35.9..=36.1).contains(&duration));
    fs::write(output.join("ffprobe.json"), probe.stdout).unwrap();
}

async fn check(
    cx: &mut AsyncApp,
    valid: PathBuf,
    invalid: PathBuf,
    output: &Path,
    width: f32,
    height: f32,
) -> gpui::Result<()> {
    let main = cx.update(|cx| {
        crate::ui::open_capture_window_for_native_resize(
            cx,
            CaptureLayout {
                width,
                height,
                reduced_motion: true,
            },
        )
    })?;
    let shell = AnyWindowHandle::from(main);
    resize_hidden(shell, width, height, cx)?;
    main.update(cx, |view, window, cx| {
        view.start_home_skeleton_for_capture(window, cx)
    })?;
    enable_accessibility(shell, cx)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    wait(cx, deadline, "open-video toolbar", |cx| {
        if !main.update(cx, |_, window, _| matches_viewport(window, width, height))? {
            return Ok(false);
        }
        let (_, tree) = read_tree(shell, cx)?;
        Ok(node(&tree, OPEN)["aria"]["label"] == "Открыть видео")
    })
    .await?;
    assert_idle(main, cx)?;
    record(shell, output, "shell-before-open", cx)?;
    let video = open_from_toolbar(main, valid, cx, deadline).await?;
    let raw = AnyWindowHandle::from(video);
    size_video(video, width, height, cx, deadline).await?;
    wait(cx, deadline, "paused video with a frame", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.status == Status::Ready
                && view.status.paused
                && view.status.seekable
                && view.picture.read(cx).frame_size().is_some()
        })
    })
    .await?;
    let (first, initial) = record(raw, output, "video-open", cx)?;
    assert_playback_controls(&initial, "Воспроизвести");
    let first_frame = video.update(cx, |view, _, cx| view.picture.read(cx).stats().shown)?;
    activate(raw, "video-play", cx)?;
    wait(cx, deadline, "second sparse frame during playback", |cx| {
        video.update(cx, |view, _, cx| {
            !view.status.paused
                && view.status.position_ms >= 3000
                && view.picture.read(cx).stats().shown > first_frame
        })
    })
    .await?;
    let (playing, active) = record(raw, output, "video-playing", cx)?;
    assert_playback_controls(&active, "Пауза");
    assert_frame_changed(&first, &playing);
    let (other_width, other_height) = if width > 1000. {
        (800., 400.)
    } else {
        (1100., 700.)
    };
    let before_resize = video.update(cx, |view, _, cx| {
        (view.status.position_ms, view.picture.read(cx).stats().shown)
    })?;
    size_video(video, other_width, other_height, cx, deadline).await?;
    let resized_baseline = video.update(cx, |view, _, cx| {
        assert_eq!(view.status.status, Status::Ready);
        assert!(!view.status.paused);
        (view.status.position_ms, view.picture.read(cx).stats().shown)
    })?;
    assert!(resized_baseline.0 >= before_resize.0);
    wait(cx, deadline, "playback advances after resizing", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.status == Status::Ready
                && !view.status.paused
                && view.status.position_ms >= resized_baseline.0.saturating_add(300)
                && view.picture.read(cx).stats().shown > resized_baseline.1
        })
    })
    .await?;
    let (resized, resized_tree) = record(raw, output, "video-resized-playing", cx)?;
    assert_playback_controls(&resized_tree, "Пауза");
    assert_colorful_frame(&resized);
    let before_restore = video.update(cx, |view, _, cx| {
        (view.status.position_ms, view.picture.read(cx).stats().shown)
    })?;
    size_video(video, width, height, cx, deadline).await?;
    let restored_baseline = video.update(cx, |view, _, cx| {
        assert_eq!(view.status.status, Status::Ready);
        assert!(!view.status.paused);
        (view.status.position_ms, view.picture.read(cx).stats().shown)
    })?;
    assert!(restored_baseline.0 >= before_restore.0);
    wait(
        cx,
        deadline,
        "playback advances after restoring size",
        |cx| {
            video.update(cx, |view, _, cx| {
                view.status.status == Status::Ready
                    && !view.status.paused
                    && view.status.position_ms >= restored_baseline.0.saturating_add(300)
                    && view.picture.read(cx).stats().shown > restored_baseline.1
            })
        },
    )
    .await?;
    let (restored, restored_tree) = record(raw, output, "video-restored-playing", cx)?;
    assert_playback_controls(&restored_tree, "Пауза");
    assert_colorful_frame(&restored);
    let after_restore = video.update(cx, |view, _, _| view.status.position_ms)?;
    activate(raw, "video-play", cx)?;
    wait(cx, deadline, "video paused from the controls", |cx| {
        video.update(cx, |view, _, _| view.status.paused)
    })
    .await?;
    let previous = video.update(cx, |view, _, cx| view.picture.read(cx).stats().shown)?;
    focus_control(raw, "video-seek", cx)?;
    key(raw, "home", cx)?;
    wait(cx, deadline, "seek to start from keyboard", |cx| {
        video.update(cx, |view, _, cx| {
            view.status.position_ms <= 150 && view.picture.read(cx).stats().shown > previous
        })
    })
    .await?;
    let start_frame = video.update(cx, |view, _, cx| view.picture.read(cx).stats().shown)?;
    focus_control(raw, "video-seek", cx)?;
    key(raw, "right", cx)?;
    wait(
        cx,
        deadline,
        "confirmed keyboard seek and new frame",
        |cx| {
            video.update(cx, |view, _, cx| {
                view.status.paused
                    && view.status.position_ms.abs_diff(QUIT_POSITION_MS) <= 150
                    && view.picture.read(cx).stats().shown > start_frame
            })
        },
    )
    .await?;
    let (sought, post_seek) = record(raw, output, "video-seek", cx)?;
    assert_playback_controls(&post_seek, "Воспроизвести");
    assert_frame_changed(&first, &sought);
    let slider_value = node(&post_seek, "video-seek")["aria"]["numeric_value"]
        .as_f64()
        .unwrap();
    assert!((slider_value - QUIT_POSITION_MS as f64 / 1000.).abs() <= 0.15);
    close_from_controls(main, video, output, "shell-after-video", cx, deadline).await?;

    let broken = open_from_toolbar(main, invalid, cx, deadline).await?;
    size_video(broken, width, height, cx, deadline).await?;
    wait(cx, deadline, "invalid source shows an error", |cx| {
        broken.update(
            cx,
            |view, _, _| matches!(&view.status.status, Status::Error(error) if !error.is_empty()),
        )
    })
    .await?;
    let error = broken.update(cx, |view, _, cx| {
        assert!(view.picture.read(cx).frame_size().is_none());
        match &view.status.status {
            Status::Error(error) => error.clone(),
            _ => unreachable!(),
        }
    })?;
    let (error_frame, failure) = record(broken.into(), output, "video-error", cx)?;
    let error_text_pixels = error_text_pixels(&error_frame, height);
    assert!(
        error_text_pixels > 25,
        "no visible text above the video controls"
    );
    assert_eq!(node(&failure, "video-status")["aria"]["role"], "Status");
    assert_eq!(node(&failure, "video-play")["aria"]["role"], "Button");
    assert!(!has_action(&failure, "video-play", "Click"));
    assert_eq!(
        node(&failure, "video-seek")["aria"]["description"],
        "Недоступно"
    );
    for action in ["Increment", "Decrement", "SetValue"] {
        assert!(!has_action(&failure, "video-seek", action));
    }
    close_from_controls(main, broken, output, "shell-after-error", cx, deadline).await?;
    fs::write(
        output.join("verified.json"),
        serde_json::to_vec_pretty(&json!({
            "viewport_dip": [width, height],
            "video_pixels": [first.dimensions(), playing.dimensions(), sought.dimensions()],
            "resize_viewport_dip": [other_width, other_height],
            "resize_positions_ms": [before_resize.0, resized_baseline.0, before_restore.0, restored_baseline.0, after_restore],
            "resize_frame_counters": [before_resize.1, resized_baseline.1, before_restore.1, restored_baseline.1],
            "resize_pixels": [resized.dimensions(), restored.dimensions()],
            "seek_position_seconds": slider_value,
            "error_message": error,
            "error_text_pixels": error_text_pixels,
            "error_play_and_seek_unavailable": true,
            "capture_windows_hidden_and_unfocused": true,
            "returned_to_idle_shell_after_both_closes": true,
        }))?,
    )?;
    Ok(())
}

async fn open_from_toolbar(
    main: WindowHandle<MainView>,
    path: PathBuf,
    cx: &mut AsyncApp,
    deadline: Instant,
) -> gpui::Result<WindowHandle<VideoWindow>> {
    assert!(SELECTION.replace(Some(path)).is_none());
    let activation = activate(main.into(), OPEN, cx);
    let remaining = take_visual_selection();
    activation?;
    assert!(
        remaining.is_none(),
        "the toolbar did not request a local video"
    );
    wait_opened(main, cx, deadline).await
}

async fn size_video(
    video: WindowHandle<VideoWindow>,
    width: f32,
    height: f32,
    cx: &mut AsyncApp,
    deadline: Instant,
) -> gpui::Result<()> {
    resize_hidden(video.into(), width, height, cx)?;
    wait(cx, deadline, "video viewport size", |cx| {
        video.update(cx, |_, window, _| matches_viewport(window, width, height))
    })
    .await
    .map_err(|error| {
        let observed = video.update(cx, |_, window, _| window.viewport_size());
        io::Error::other(format!(
            "{error}: requested {width}x{height} DIP, GPUI viewport {observed:?}"
        ))
    })?;
    enable_accessibility(video.into(), cx)
}

fn resize_hidden(
    raw: AnyWindowHandle,
    width: f32,
    height: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let (hwnd, scale) = raw.update(cx, |_, window, _| {
        hidden_hwnd(window).map(|hwnd| (hwnd, window.scale_factor()))
    })??;
    let target = [
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    ];
    let mut geometry = window_geometry(hwnd)?;
    let initial = geometry;
    for _ in 0..2 {
        if geometry.client == target {
            break;
        }
        let outer_width = target[0] + geometry.outer[0] - geometry.client[0];
        let outer_height = target[1] + geometry.outer[1] - geometry.client[1];
        if unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                outer_width,
                outer_height,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        geometry = window_geometry(hwnd)?;
    }
    let observed = raw.update(cx, |_, window, _| window.viewport_size())?;
    eprintln!(
        "Hidden HWND requested {width}x{height} DIP at scale {scale} ({target:?} px), \
         native {initial:?} -> {geometry:?}, GPUI viewport {observed:?}"
    );
    if geometry.client != target {
        return Err(io::Error::other(format!(
            "hidden HWND client is {:?} px, expected {target:?} px",
            geometry.client
        ))
        .into());
    }
    if raw.update(cx, |_, window, _| !matches_viewport(window, width, height))? {
        let [client_width, client_height] = geometry.client;
        let packed = u32::from(u16::try_from(client_width)?)
            | (u32::from(u16::try_from(client_height)?) << 16);
        unsafe { SendMessageW(hwnd, WM_SIZE, SIZE_RESTORED as usize, packed as isize) };
        let synced = raw.update(cx, |_, window, cx| {
            window.bounds_changed(cx);
            window.viewport_size()
        })?;
        eprintln!("Hidden HWND GPUI viewport after measured WM_SIZE: {synced:?}");
    }
    raw.update(cx, |_, window, _| hidden_hwnd(window).map(|_| ()))?
}

#[derive(Clone, Copy, Debug)]
struct WindowGeometry {
    outer: [i32; 2],
    client: [i32; 2],
}

fn window_geometry(hwnd: HWND) -> io::Result<WindowGeometry> {
    let mut outer = RECT::default();
    let mut client = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 } {
        return Err(io::Error::last_os_error());
    }
    Ok(WindowGeometry {
        outer: [outer.right - outer.left, outer.bottom - outer.top],
        client: [client.right - client.left, client.bottom - client.top],
    })
}

fn matches_viewport(window: &Window, width: f32, height: f32) -> bool {
    let size = window.viewport_size();
    (f32::from(size.width) - width).abs() <= 2. && (f32::from(size.height) - height).abs() <= 2.
}

async fn close_from_controls(
    main: WindowHandle<MainView>,
    video: WindowHandle<VideoWindow>,
    output: &Path,
    name: &str,
    cx: &mut AsyncApp,
    deadline: Instant,
) -> gpui::Result<()> {
    activate(video.into(), "video-close", cx)?;
    wait(cx, deadline, "video closed from controls", |cx| {
        Ok(video.update(cx, |_, _, _| ()).is_err())
    })
    .await?;
    assert_idle(main, cx)?;
    let (_, tree) = record(main.into(), output, name, cx)?;
    assert_eq!(node(&tree, OPEN)["aria"]["label"], "Открыть видео");
    assert!(has_action(&tree, OPEN, "Click"));
    Ok(())
}

fn assert_idle(main: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    main.update(cx, |view, _, cx| {
        let player = view.player.read(cx).snapshot();
        assert_eq!(player.status, crate::playback::Status::Idle);
        assert_eq!(player.queue_len, 0);
        assert_eq!(player.queue_position, None);
        assert_eq!(player.sound_source, None);
    })
}

fn assert_playback_controls(tree: &Value, play_label: &str) {
    assert_eq!(node(tree, "video-play")["aria"]["label"], play_label);
    assert!(has_action(tree, "video-play", "Click"));
    assert!(has_action(tree, "video-seek", "SetValue"));
    assert!(has_action(tree, "video-close", "Click"));
}

fn assert_colorful_frame(image: &image::RgbaImage) {
    let pixels = video_pixels(image);
    assert!(
        pixels
            .iter()
            .filter(|&&[r, g, b]| r.max(g).max(b) - r.min(g).min(b) > 40)
            .count()
            > 25
    );
}

fn assert_frame_changed(before: &image::RgbaImage, after: &image::RgbaImage) {
    assert_eq!(before.dimensions(), after.dimensions());
    let before = video_pixels(before);
    let after = video_pixels(after);
    let colorful = |&&[r, g, b]: &&[u8; 3]| r.max(g).max(b) - r.min(g).min(b) > 40;
    assert!(before.iter().filter(colorful).count() > 25);
    assert!(after.iter().filter(colorful).count() > 25);
    let changes = before
        .iter()
        .zip(&after)
        .filter(|(left, right)| colorful(left) && colorful(right) && left != right)
        .count();
    assert!(changes > 25, "only {changes} video samples changed");
}

fn error_text_pixels(image: &image::RgbaImage, viewport_height: f32) -> usize {
    let scale = image.height() as f32 / viewport_height;
    let controls_height = control_size::SM + 2. * space::SM;
    let end = image.height() - (controls_height * scale).round() as u32;
    let start = end - (22. * scale).round() as u32;
    (start..end)
        .flat_map(|y| (0..image.width() / 2).map(move |x| image.get_pixel(x, y)))
        .filter(|pixel| {
            let [r, g, b, _] = pixel.0;
            r.min(g).min(b) > 150
        })
        .count()
}

fn enable_accessibility(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<()> {
    let hwnd = raw.update(cx, |_, window, _| hidden_hwnd(window))??;
    unsafe { SendMessageW(hwnd, WM_GETOBJECT, 0, UIA_ROOT_OBJECT_ID) };
    Ok(())
}

fn hidden_hwnd(window: &Window) -> gpui::Result<HWND> {
    let handle = HasWindowHandle::window_handle(window).map_err(io::Error::other)?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err(io::Error::other("expected a Win32 video capture window").into());
    };
    let hwnd = handle.hwnd.get() as HWND;
    assert_eq!(
        unsafe { IsWindowVisible(hwnd) },
        0,
        "capture window was shown"
    );
    assert_ne!(
        unsafe { GetForegroundWindow() },
        hwnd,
        "capture window took foreground"
    );
    Ok(hwnd)
}

fn key(raw: AnyWindowHandle, name: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let keystroke = Keystroke::parse(name)?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    })
}

fn activate(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    focus_control(raw, id, cx)?;
    key(raw, "enter", cx)
}

fn focus_control(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let (_, mut tree) = read_tree(raw, cx)?;
    let stops = tree["frame"]["tab_stop_count"].as_u64().unwrap_or(64);
    let element_id = format!("Name({id:?})");
    for _ in 0..=stops {
        if tree["gpui_focus"]
            .as_str()
            .is_some_and(|focused| tree["nodes"][focused]["element_id"] == element_id)
        {
            return Ok(());
        }
        key(raw, "tab", cx)?;
        (_, tree) = read_tree(raw, cx)?;
    }
    Err(io::Error::other(format!("GPUI focus did not reach {id}")).into())
}

fn node<'a>(tree: &'a Value, id: &str) -> &'a Value {
    let element_id = format!("Name({id:?})");
    tree["nodes"]
        .as_object()
        .and_then(|nodes| nodes.values().find(|node| node["element_id"] == element_id))
        .unwrap_or(&Value::Null)
}

fn has_action(tree: &Value, id: &str, action: &str) -> bool {
    node(tree, id)["aria"]["on_action"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|entry| entry == action))
}

fn read_tree(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<(String, Value)> {
    raw.update(cx, |_, window, cx| {
        hidden_hwnd(window)?;
        window.draw(cx).clear(cx);
        tree(window)
    })?
}

fn tree(window: &Window) -> gpui::Result<(String, Value)> {
    let text = window
        .debug_a11y_tree_json()
        .ok_or_else(|| io::Error::other("missing GPUI accessibility tree"))?;
    let parsed = serde_json::from_str(&text)?;
    Ok((text, parsed))
}

fn record(
    raw: AnyWindowHandle,
    output: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<(image::RgbaImage, Value)> {
    raw.update(cx, |_, window, cx| {
        let hwnd = hidden_hwnd(window)?;
        window.draw(cx).clear(cx);
        let (source, tree) = tree(window)?;
        let image = window.render_to_image()?;
        let [width, height] = window_geometry(hwnd)?.client;
        assert_eq!(
            image.dimensions(),
            (u32::try_from(width)?, u32::try_from(height)?),
            "{name}: readback dimensions differ from the native client"
        );
        image.save(output.join(format!("{name}.png")))?;
        fs::write(output.join(format!("{name}-a11y.json")), source)?;
        Ok((image, tree))
    })?
}
