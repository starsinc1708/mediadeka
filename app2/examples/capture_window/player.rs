use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{
    AnyWindowHandle, AsyncApp, FrameEvent, FrameTimingCollector, InputEvent as _, KeyUpEvent,
    Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta,
    ScrollWheelEvent, WindowHandle, point, px,
};
use mediadeka::{CaptureLayout, MainView};
use serde_json::json;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SPI_SETCLIENTAREAANIMATION, SPIF_SENDCHANGE, SystemParametersInfoW,
};

use super::{
    Scene, draw, fail, native_dpi_change,
    sound::{accessibility, activate_accessibility, node},
};

const QUEUE_JUMP: &str = "queue-jump-current";
const QUEUE_JUMP_LABEL: &str = "К текущему треку";
const QUEUE_ENTRY: &str = "player-queue-entry";

const ARTWORK: &str = "https://i.scdn.co/image/ab67616d00001e02815e5c079d7641d60b51825d";
const CACHED_ARTWORK: &str =
    "spotify/b1c8dbfc94496c95638b5608d9c327c578fcf1eed6f94d3f1145cdfee71e3d9d.cover";
const QUEUE_COUNT: usize = 24;
type PlayerState = (bool, bool, Option<usize>, bool, Option<&'static str>, usize);
const SCENES: [Scene; 3] = [
    Scene {
        name: "wide-100",
        width: 1500.,
        height: 850.,
        dpi: 96,
        reduced: true,
    },
    Scene {
        name: "minimum-100",
        width: 800.,
        height: 400.,
        dpi: 96,
        reduced: true,
    },
    Scene {
        name: "minimum-150",
        width: 800.,
        height: 400.,
        dpi: 144,
        reduced: true,
    },
];

pub(super) fn run(args: impl Iterator<Item = OsString>, mini_only: bool) -> gpui::Result<()> {
    let mut args = args.peekable();
    let keep_motion = !mini_only && args.next_if(|arg| arg == "--keep-system-motion").is_some();
    let arguments = args.collect::<Vec<_>>();
    let (output, wav, artwork_directory) = match arguments.as_slice() {
        [output] => (output, None, None),
        [output, wav] => (output, Some(wav), None),
        [output, wav, artwork] => (output, Some(wav), Some(artwork)),
        _ => {
            return Err(io::Error::other(
                "--player [--keep-system-motion] <кадры> [<WAV> [<каталог кэша artwork>]]",
            )
            .into());
        }
    };
    let output = PathBuf::from(output);
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    let source = match wav {
        Some(wav) => PathBuf::from(wav).canonicalize()?,
        None => {
            let wav = profile.path().join("Awake.wav");
            mediadeka::write_capture_silence(&wav)?;
            wav
        }
    };
    let id = mediadeka::seed_playlist_capture(profile.path(), &vec![source; QUEUE_COUNT])?;
    match artwork_directory {
        Some(directory) => {
            let cache = profile.path().join("artwork").join(CACHED_ARTWORK);
            fs::create_dir_all(profile.path().join("artwork/spotify"))?;
            fs::copy(Path::new(directory).join(CACHED_ARTWORK), cache)?;
        }
        None => super::studio::fixture::seed_cover(
            profile.path(),
            "cover-player",
            ARTWORK,
            image::RgbImage::from_pixel(256, 256, image::Rgb([110, 200, 60])),
        )?,
    }
    // Set the isolated profile before constructing GPUI and its worker threads.
    unsafe {
        std::env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
        std::env::set_var("MEDIADEKA_LOCALIZATION_CAPTURE", "1");
    }
    mediadeka::application().run(move |cx| {
        let anchor = new_window(SCENES[0], cx).unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let profile_path = profile.path().to_path_buf();
            let _profile = profile;
            let result: gpui::Result<()> = async {
                if !mini_only {
                    for scene in SCENES {
                        verify_scene(scene, id, &output, cx).await?;
                    }
                    if keep_motion {
                        println!("SKIP live-motion (--keep-system-motion)");
                    } else {
                        verify_live_motion(id, &output.join("live-motion"), cx).await?;
                    }
                }
                verify_mini_player(id, &output, &profile_path, cx).await?;
                if !mini_only {
                    capture_queue_jump(id, &output, cx).await?;
                }
                anchor.update(cx, |_, window, _| window.remove_window())?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                fail(error);
            }
        })
        .detach();
    });
    Ok(())
}

fn new_window(scene: Scene, cx: &mut gpui::App) -> gpui::Result<WindowHandle<MainView>> {
    mediadeka::open_capture_window(
        cx,
        CaptureLayout {
            width: scene.width,
            height: scene.height,
            reduced_motion: scene.reduced,
        },
    )
}

async fn verify_scene(scene: Scene, id: i64, output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let output = output.join(scene.name);
    fs::create_dir_all(&output)?;
    let window = cx.update(|cx| new_window(scene, cx))?;
    let raw = AnyWindowHandle::from(window);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    window.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(id, window, cx)
    })?;
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(8);
    while window
        .update(cx, |view, _, _| view.playlist_status_for_capture())?
        .is_none()
    {
        require(
            Instant::now() < deadline,
            "Локальный плейлист не загрузился.",
        )?;
        timer.timer(Duration::from_millis(30)).await;
    }
    activate_accessibility(raw, cx)?;
    draw(raw, scene, Some(&output.join("empty.png")), cx)?;
    let idle = accessibility(raw, &output.join("empty-a11y.json"), cx)?;
    require(
        node(&idle, "player-track").is_some_and(|track| {
            track["aria"]["value"] == "Сейчас ничего не играет"
                && track["aria"]["description"] == "Выберите трек"
        }),
        "Пустой плеер должен объявлять полное состояние и действие.",
    )?;
    window.update(cx, |view, _, cx| {
        view.play_local_with_artwork_for_capture(id, ARTWORK, cx)
    })??;
    await_seekable(window, 0, cx).await?;
    if scene.name == SCENES[0].name {
        measure_position_ticks(window, scene, &output, cx).await?;
    }
    let focus = |window: WindowHandle<MainView>, cx: &mut AsyncApp| -> gpui::Result<()> {
        window.update(cx, |view, window, cx| {
            view.reset_player_probe_focus_for_capture(window, cx)
        })?;
        Ok(())
    };

    focus(window, cx)?;
    draw(raw, scene, None, cx)?;
    focus_player(raw, "player-volume", cx)?;
    draw(raw, scene, Some(&output.join("volume-focus.png")), cx)?;
    focus_player(raw, "player-progress", cx)?;
    capture_progress(raw, scene, &output.join("progress-focus.png"), cx)?;

    focus(window, cx)?;
    draw(raw, scene, None, cx)?;
    focus_player(raw, "player-queue", cx)?;
    draw(raw, scene, Some(&output.join("queue-button-focus.png")), cx)?;
    key(raw, "enter", cx)?;
    require(
        state(window, cx)?.4 == Some("queue"),
        "Клавиатура не открыла очередь.",
    )?;
    draw(raw, scene, Some(&output.join("queue.png")), cx)?;
    let queue = accessibility(raw, &output.join("queue-a11y.json"), cx)?;
    require(
        node(&queue, "right-panel-title").is_none()
            && node(&queue, "right-panel-queue")
                .is_some_and(|body| body["aria"]["label"] == "Очередь")
            && node(&queue, "right-panel-tab-queue")
                .is_some_and(|tab| tab["aria"]["role"] == "Tab" && tab["aria"]["selected"] == true),
        "Активная вкладка должна называть очередь без дублирующего заголовка.",
    )?;
    key(raw, "tab", cx)?;
    draw(raw, scene, Some(&output.join("queue-row-focus.png")), cx)?;
    key(raw, "escape", cx)?;
    draw(raw, scene, None, cx)?;
    key(raw, "shift-tab", cx)?;
    draw(raw, scene, None, cx)?;
    key(raw, "enter", cx)?;
    require(
        state(window, cx)?.4 == Some("devices"),
        "Клавиатура не открыла устройства.",
    )?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while state(window, cx)?.5 == 0 {
        require(
            Instant::now() < deadline,
            "Список устройств не получен от движка.",
        )?;
        timer.timer(Duration::from_millis(50)).await;
    }
    draw(raw, scene, Some(&output.join("devices.png")), cx)?;
    key(raw, "tab", cx)?;
    draw(raw, scene, Some(&output.join("device-row-focus.png")), cx)?;
    key(raw, "escape", cx)?;
    draw(raw, scene, None, cx)?;
    focus_player(raw, "player-next", cx)?;
    key(raw, "enter", cx)?;
    await_seekable(window, 1, cx).await?;
    await_sleeve_artwork(raw, scene, cx).await?;
    key(raw, "tab", cx)?;
    draw(raw, scene, None, cx)?;
    key(raw, "tab", cx)?;
    capture_progress(raw, scene, &output.join("bright-progress-focus.png"), cx)?;
    println!(
        "{}: очередь с {QUEUE_COUNT} повторениями, устройств {}, навигация с клавиатуры.",
        scene.name,
        state(window, cx)?.5
    );
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn measure_position_ticks(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let timer = cx.background_executor().clone();
    timer.timer(Duration::from_millis(450)).await;
    let notifications =
        window.update(cx, |view, _, cx| view.observe_player_ticks_for_capture(cx))?;
    let raw = AnyWindowHandle::from(window);
    let trace_enabled_here = gpui::set_trace_enabled(true);
    let mut frames = FrameTimingCollector::new();
    let sampled: gpui::Result<()> = async {
        for _ in 0..6 {
            timer.timer(Duration::from_millis(160)).await;
            draw(raw, scene, None, cx)?;
        }
        Ok(())
    }
    .await;
    let events = frames.collect_unseen();
    if trace_enabled_here {
        gpui::set_trace_enabled(false);
    }
    sampled?;
    let (ticks, transport) = notifications();
    require(ticks >= 4, "Плеер не сообщил о ходе позиции.")?;
    require(
        transport == 0,
        "Тики позиции уведомили подписчиков транспорта.",
    )?;
    let mut times: Vec<_> = events
        .into_iter()
        .filter_map(|event| match event {
            FrameEvent::Draw(frame) if frame.window_id == raw.window_id() => {
                Some(frame.draw_duration().as_secs_f64() * 1_000.)
            }
            _ => None,
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let p95 = times.get((times.len() * 95).div_ceil(100).saturating_sub(1));
    let report = format!(
        "GPUI position events {ticks}, transport observer calls {transport}, draws {}, CPU draw P95 {p95:?} ms\n",
        times.len()
    );
    print!("{report}");
    fs::write(output.join("position-ticks.txt"), report)?;
    Ok(())
}

async fn await_sleeve_artwork(
    raw: AnyWindowHandle,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        draw(raw, scene, None, cx)?;
        let cover_visible = raw.update(cx, |_, window, _| -> gpui::Result<bool> {
            let frame = window.render_to_image()?;
            let top = frame.height().saturating_sub(140);
            let mut green = 0;
            for y in top..frame.height() {
                for x in 0..frame.width() {
                    let [r, g, b, _] = frame.get_pixel(x, y).0;
                    if g > 150 && g.saturating_sub(r) > 60 && g.saturating_sub(b) > 60 {
                        green += 1;
                    }
                }
            }
            Ok(green >= 400)
        })??;
        if cover_visible {
            return Ok(());
        }
        require(Instant::now() < deadline, "Обложка не показана в плеере.")?;
        timer.timer(Duration::from_millis(60)).await;
    }
}

fn capture_progress(
    raw: AnyWindowHandle,
    scene: Scene,
    path: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    draw(raw, scene, Some(path), cx)?;
    let ring_pixels = raw.update(cx, |_, window, _| -> gpui::Result<usize> {
        let frame = window.render_to_image()?;
        let scale = scene.dpi as f32 / 96.;
        let first_row = frame.height().saturating_sub((90. * scale) as u32);
        let middle = frame.width() / 2;
        let count = (first_row..frame.height())
            .filter(|&y| {
                (middle - 10..middle + 10).all(|x| {
                    let [r, g, b, _] = frame.get_pixel(x, y).0;
                    r.abs_diff(0xf0) <= 4 && g.abs_diff(0xed) <= 4 && b.abs_diff(0xf4) <= 4
                })
            })
            .count();
        Ok(count)
    })??;
    require(
        ring_pixels >= 2,
        "Не виден непрерывный контур фокуса перемотки.",
    )
}

async fn verify_live_motion(id: i64, output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    fs::create_dir_all(output)?;
    let original = MotionSetting::read()?;
    MotionSetting::write(true)?;
    let window = cx.update(mediadeka::open_main_window)?;
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(id, window, cx)
    })?;
    window.update(cx, |view, _, cx| {
        view.play_local_with_artwork_for_capture(id, ARTWORK, cx)
    })??;
    await_seekable(window, 0, cx).await?;
    require(
        !state(window, cx)?.0,
        "Первое состояние движения не совпало с Windows.",
    )?;
    raw.update(cx, |_, window, cx| {
        window.draw(cx).clear(cx);
    })?;
    window.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx)
    })?;
    activate_accessibility(raw, cx)?;
    focus_player(raw, "player-next", cx)?;
    // Observe a full preference cycle to align the next switch with Mediadeka's one-second
    // observer. Otherwise a natural fade could finish before Windows' change reaches the view.
    MotionSetting::write(false)?;
    await_motion(window, true, cx).await?;
    MotionSetting::write(true)?;
    await_motion(window, false, cx).await?;
    let timer = cx.background_executor().clone();
    timer.timer(Duration::from_millis(850)).await;
    let transition_start = Instant::now();
    key(raw, "enter", cx)?;
    require(
        state(window, cx)?.1 && state(window, cx)?.2 == Some(1),
        "Обычный переход обложки не запущен.",
    )?;
    save_frame(raw, &output.join("animated-first.png"), cx)?;
    MotionSetting::write(false)?;
    let start = Instant::now();
    await_motion(window, true, cx).await?;
    require(
        transition_start.elapsed() < Duration::from_millis(400),
        &format!(
            "Windows сменила настройку после естественного окончания анимации обложки: {} мс.",
            transition_start.elapsed().as_millis()
        ),
    )?;
    require(
        !state(window, cx)?.1,
        "После изменения настройки переход остался активен.",
    )?;
    println!(
        "Windows: изменение обнаружено уже открытым плеером за {} мс. Переход завершён через {} мс от начала.",
        start.elapsed().as_millis(),
        transition_start.elapsed().as_millis(),
    );
    save_frame(raw, &output.join("settled.png"), cx)?;
    key(raw, "enter", cx)?;
    await_seekable(window, 2, cx).await?;
    require(
        !state(window, cx)?.1,
        "Следующий трек запустил переход при уменьшенном движении.",
    )?;
    save_frame(raw, &output.join("next-first.png"), cx)?;
    timer.timer(Duration::from_millis(350)).await;
    save_frame(raw, &output.join("next-last.png"), cx)?;
    raw.update(cx, |_, window, _| window.remove_window())?;
    MotionSetting::write(original.0)?;
    Ok(())
}

async fn await_motion(
    window: WindowHandle<MainView>,
    reduced: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(3);
    while state(window, cx)?.0 != reduced {
        require(
            Instant::now() < deadline,
            "Открытый плеер не получил системное уменьшение движения.",
        )?;
        timer.timer(Duration::from_millis(10)).await;
    }
    Ok(())
}

async fn verify_mini_player(
    id: i64,
    output: &Path,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for (suffix, scene, restart) in [
        ("", SCENES[0], false),
        (
            "-150",
            Scene {
                name: "minimum-150",
                width: 800.,
                height: 400.,
                dpi: 144,
                reduced: true,
            },
            true,
        ),
    ] {
        verify_mini_scene(id, output, profile, scene, suffix, restart, cx).await?;
    }
    Ok(())
}

fn verify_mini_frame(mini: AnyWindowHandle, mode: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        UI::WindowsAndMessaging::{GetWindowRect, HTCAPTION, HTTOP, SendMessageW, WM_NCHITTEST},
    };

    let (hwnd, scale, position) = mini.update(cx, |_, window, cx| {
        let y = if mode == "minimal" {
            px(34.)
        } else {
            window.viewport_size().height / 2.
        };
        let position = point(px(42.), y);
        window.dispatch_event(
            MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        super::live_motion::hwnd(window).map(|hwnd| (hwnd, window.scale_factor(), position))
    })??;
    let mut origin = POINT::default();
    let mut bounds = RECT::default();
    if unsafe { ClientToScreen(hwnd, &mut origin) == 0 || GetWindowRect(hwnd, &mut bounds) == 0 } {
        return Err(io::Error::last_os_error().into());
    }
    let hit = |x: i32, y: i32| {
        let packed = ((origin.x + x) & 0xffff) | ((origin.y + y) << 16);
        unsafe { SendMessageW(hwnd, WM_NCHITTEST, 0, packed as isize) }
    };
    let drag = hit(
        (f32::from(position.x) * scale) as i32,
        (f32::from(position.y) * scale) as i32,
    );
    let resize = hit(50, 1);
    let inset = origin.y - bounds.top;
    println!("mini {mode}: top={inset}, drag={drag}, resize={resize}");
    require(inset == 0, "Остался системный заголовок мини-плеера.")?;
    require(
        drag == HTCAPTION as isize && resize == HTTOP as isize,
        "Мини-плеер потерял перемещение или изменение размера.",
    )
}

async fn verify_mini_scene(
    id: i64,
    output: &Path,
    profile: &Path,
    scene: Scene,
    suffix: &str,
    restart: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let window = cx.update(|cx| new_window(scene, cx))?;
    let raw = AnyWindowHandle::from(window);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    let main_bounds = raw.update(cx, |_, window, _| window.window_bounds().get_bounds())?;
    window.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(id, window, cx)
    })?;
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(8);
    while window
        .update(cx, |view, _, _| view.playlist_status_for_capture())?
        .is_none()
    {
        require(
            Instant::now() < deadline,
            "Локальный плейлист не загрузился.",
        )?;
        timer.timer(Duration::from_millis(30)).await;
    }
    window.update(cx, |view, _, cx| {
        view.play_local_with_artwork_for_capture(id, ARTWORK, cx)
    })??;
    await_seekable(window, 0, cx).await?;
    raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    let mini = window
        .update(cx, |view, window, cx| {
            view.open_mini_player_for_capture(window, cx)
        })?
        .ok_or_else(|| io::Error::other("Мини-плеер не открылся."))?;
    let border = window.update(cx, |view, _, cx| view.mini_player_border_for_capture(cx))?;
    println!("mini DWMWA_BORDER_COLOR=NONE: {border:?}");
    require(
        matches!(
            border,
            Some(0 | windows_sys::Win32::Foundation::E_INVALIDARG)
        ),
        "Не удалось отключить рамку DWM мини-плеера.",
    )?;
    let timer = cx.background_executor().clone();
    timer.timer(Duration::from_millis(400)).await;
    if scene.dpi != 96 {
        let change = mini.update(cx, |_, window, _| {
            native_dpi_change(
                window,
                Scene {
                    width: 420.,
                    height: 200.,
                    dpi: scene.dpi,
                    ..scene
                },
            )
        })??;
        change.apply();
        timer.timer(Duration::from_millis(160)).await;
    }
    mini.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    let mut frames = Vec::new();
    for index in 0..3 {
        let (mode, bounds) = window
            .update(cx, |view, _, cx| view.mini_player_state_for_capture(cx))?
            .ok_or_else(|| io::Error::other("Мини-плеер закрылся до кадра."))?;
        save_frame(mini, &output.join(format!("mini-{mode}{suffix}.png")), cx)?;
        verify_mini_frame(mini, mode, cx)?;
        frames.push((mode, bounds));
        if index < 2 {
            let previous = mode;
            window.update(cx, |view, _, cx| {
                view.cycle_mini_player_mode_for_capture(cx)
            })?;
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
                let current =
                    window.update(cx, |view, _, cx| view.mini_player_state_for_capture(cx))?;
                if current.is_some_and(|(mode, _)| mode != previous) {
                    break;
                }
                require(
                    Instant::now() < deadline,
                    "Режим мини-плеера не переключился.",
                )?;
            }
        }
    }
    let modes: Vec<_> = frames.iter().map(|(mode, _)| *mode).collect();
    require(
        modes == ["wide", "compact", "minimal"],
        "Режимы мини-плеера переключаются не по кругу.",
    )?;
    let origin = frames[0].1.origin;
    for (mode, bounds) in &frames {
        require(
            bounds.origin == origin,
            match *mode {
                "wide" => "Мини-плеер открылся не в левом верхнем углу.",
                _ => "Смена режима сдвинула левый верхний угол мини-плеера.",
            },
        )?;
    }
    let sizes: Vec<_> = frames.iter().map(|(_, bounds)| bounds.size).collect();
    require(
        sizes[0] == gpui::size(px(420.), px(200.))
            && sizes[1] == gpui::size(px(320.), px(144.))
            && sizes[2] == gpui::size(px(320.), px(128.)),
        "Размеры режимов мини-плеера не совпали с ожидаемыми.",
    )?;
    let evidence: Vec<_> = frames
        .iter()
        .map(|(mode, bounds)| {
            json!({
                "mode": mode,
                "origin": [f32::from(bounds.origin.x), f32::from(bounds.origin.y)],
                "size": [f32::from(bounds.size.width), f32::from(bounds.size.height)],
            })
        })
        .collect();
    std::fs::write(
        output.join(format!("mini-modes{suffix}.json")),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("мини-плеер{suffix}: режимы {modes:?}");
    if restart {
        let mut placement = mini.update(cx, |_, window, _| {
            native_dpi_change(
                window,
                Scene {
                    width: 360.,
                    height: 152.,
                    ..scene
                },
            )
        })??;
        placement.rect.left -= 42;
        placement.rect.right -= 42;
        placement.rect.top -= 24;
        placement.rect.bottom -= 24;
        placement.apply();
        let deadline = Instant::now() + Duration::from_secs(6);
        let moved = loop {
            let (_, bounds) = window
                .update(cx, |view, _, cx| view.mini_player_state_for_capture(cx))?
                .ok_or_else(|| io::Error::other("Мини-плеер закрылся при перемещении."))?;
            if bounds.size == gpui::size(px(360.), px(152.)) && bounds.origin != origin {
                break [f32::from(bounds.origin.x), f32::from(bounds.origin.y)];
            }
            require(
                Instant::now() < deadline,
                &format!("Мини-плеер не принял новые координаты и размер: {bounds:?}"),
            )?;
            timer.timer(Duration::from_millis(20)).await;
        };
        window.update(cx, |view, _, cx| {
            view.toggle_mini_player_pin_for_capture(cx)
        })?;
        let deadline = Instant::now() + Duration::from_secs(6);
        let pin = loop {
            let state = window.update(cx, |view, _, cx| view.mini_player_pin_for_capture(cx))?;
            let saved = window.update(cx, |view, _, _| view.mini_player_saved_for_capture())?;
            if state == Some((true, true)) && saved {
                break state;
            }
            require(
                Instant::now() < deadline,
                "Закрепление мини-плеера не применилось или не сохранилось.",
            )?;
            timer.timer(Duration::from_millis(20)).await;
        };
        save_frame(mini, &output.join("mini-pinned-150.png"), cx)?;
        let reopened = reopen(output, profile, cx).await?;
        require(
            reopened["mode"] == "minimal"
                && reopened["pinned"] == true
                && reopened["topmost"] == true
                && reopened["size"] == json!([360., 152.])
                && moved.iter().enumerate().all(|(axis, value)| {
                    reopened["origin"][axis]
                        .as_f64()
                        .is_some_and(|actual| (actual - f64::from(*value)).abs() <= 1.)
                }),
            &format!("Не восстановлены режим, закрепление или геометрия {moved:?}: {reopened}"),
        )?;
        std::fs::write(
            output.join("mini-restart.json"),
            serde_json::to_vec_pretty(&json!({
                "pin_before_restart": pin,
                "moved_origin": moved,
                "resized_dip": [360, 152],
                "restored": reopened,
            }))?,
        )?;
        println!("мини-плеер: режим и закрепление пережили перезапуск");
    }
    let final_bounds = raw.update(cx, |_, window, _| window.window_bounds().get_bounds())?;
    require(
        main_bounds == final_bounds,
        "Мини-плеер изменил геометрию основного окна.",
    )?;
    std::fs::write(
        output.join(format!("mini-main-window{suffix}.json")),
        serde_json::to_vec_pretty(&json!({
            "before": [f32::from(main_bounds.origin.x), f32::from(main_bounds.origin.y),
                       f32::from(main_bounds.size.width), f32::from(main_bounds.size.height)],
            "after": [f32::from(final_bounds.origin.x), f32::from(final_bounds.origin.y),
                      f32::from(final_bounds.size.width), f32::from(final_bounds.size.height)],
        }))?,
    )?;
    mini.update(cx, |_, window, _| window.remove_window())?;
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn reopen(
    output: &Path,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<serde_json::Value> {
    let executable = std::env::current_exe()?;
    let directory = output.join("restart");
    fs::create_dir_all(&directory)?;
    let mut command = std::process::Command::new(executable);
    command.arg("--player-reopen").arg(profile).arg(&directory);
    for name in ["MEDIADEKA_PROFILE_DIR", "HTTPS_PROXY", "HTTP_PROXY"] {
        command.env_remove(name);
    }
    let result = command.output()?;
    fs::write(directory.join("stdout.txt"), &result.stdout)?;
    fs::write(directory.join("stderr.txt"), &result.stderr)?;
    require(
        result.status.success(),
        &format!(
            "Перезапуск мини-плеера завершился с {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        ),
    )?;
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("reopen.json"))?)?;
    cx.background_executor()
        .timer(Duration::from_millis(10))
        .await;
    Ok(report)
}

pub(super) fn reopen_window(args: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let mut args = args;
    let usage = || io::Error::other("--player-reopen <профиль> <каталог>");
    let profile = args.next().map(PathBuf::from).ok_or_else(usage)?;
    let output = args.next().map(PathBuf::from).ok_or_else(usage)?;
    if args.next().is_some() {
        return Err(usage().into());
    }
    fs::create_dir_all(&output)?;
    unsafe { std::env::set_var("MEDIADEKA_PROFILE_DIR", &profile) };
    mediadeka::application().run(move |cx| {
        let window = new_window(SCENES[0], cx).unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let result: gpui::Result<()> = async {
                window
                    .update(cx, |view, _, cx| view.restore_mini_player_for_capture(cx))?
                    .map_err(io::Error::other)?;
                let timer = cx.background_executor().clone();
                let deadline = Instant::now() + Duration::from_secs(15);
                while !window.update(cx, |view, _, _| view.mini_player_restored_for_capture())? {
                    if Instant::now() >= deadline {
                        return Err(io::Error::other(
                            "Перезапуск не восстановил сохранённый мини-плеер.",
                        )
                        .into());
                    }
                    AnyWindowHandle::from(window)
                        .update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
                    timer.timer(Duration::from_millis(30)).await;
                }
                AnyWindowHandle::from(window)
                    .update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
                timer.timer(Duration::from_millis(220)).await;
                let mini = window
                    .update(cx, |view, window, cx| {
                        view.open_mini_player_for_capture(window, cx)
                    })?
                    .ok_or_else(|| io::Error::other("Перезапуск не открыл мини-плеер."))?;
                timer.timer(Duration::from_millis(420)).await;
                let (mode, bounds) = window
                    .update(cx, |view, _, cx| view.mini_player_state_for_capture(cx))?
                    .ok_or_else(|| io::Error::other("Мини-плеер закрылся при перезапуске."))?;
                let (pinned, topmost) = window
                    .update(cx, |view, _, cx| view.mini_player_pin_for_capture(cx))?
                    .ok_or_else(|| io::Error::other("Нет состояния закрепления мини-плеера."))?;
                fs::write(
                    output.join("reopen.json"),
                    serde_json::to_vec_pretty(&json!({
                        "mode": mode,
                        "pinned": pinned,
                        "topmost": topmost,
                        "size": [f32::from(bounds.size.width), f32::from(bounds.size.height)],
                        "origin": [f32::from(bounds.origin.x), f32::from(bounds.origin.y)],
                    }))?,
                )?;
                mini.update(cx, |_, window, _| window.remove_window())?;
                let _ = window.update(cx, |_, window, _| window.remove_window());
                Ok(())
            }
            .await;
            if let Err(error) = result {
                fail(error);
            }
        })
        .detach();
    });
    Ok(())
}

async fn capture_queue_jump(id: i64, output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let directory = output.join("current-track");
    fs::create_dir_all(&directory)?;
    let scene = Scene {
        reduced: false,
        ..SCENES[0]
    };
    let window = cx.update(|cx| new_window(scene, cx))?;
    let raw = AnyWindowHandle::from(window);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    window.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(id, window, cx)
    })?;
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(8);
    while window
        .update(cx, |view, _, _| view.playlist_status_for_capture())?
        .is_none()
    {
        require(
            Instant::now() < deadline,
            "Локальный плейлист не загрузился для очереди.",
        )?;
        timer.timer(Duration::from_millis(30)).await;
    }
    window.update(cx, |view, _, cx| {
        view.play_local_with_artwork_for_capture(id, ARTWORK, cx)
    })??;
    await_seekable(window, 0, cx).await?;
    activate_accessibility(raw, cx)?;
    window.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx)
    })?;
    draw(raw, scene, None, cx)?;
    focus_player(raw, "player-queue", cx)?;
    key(raw, "enter", cx)?;
    require(
        state(window, cx)?.4 == Some("queue"),
        "Клавиатура не открыла очередь для перехода.",
    )?;
    draw(raw, scene, None, cx)?;
    let anchor = point(px(scene.width - 160.), px(scene.height * 0.64));
    wheel(raw, anchor, -scene.height, cx)?;
    let current = state(window, cx)?
        .2
        .ok_or_else(|| io::Error::other("Нет текущей записи."))?;
    let viewport = window.update(cx, |view, _, _| view.queue_viewport_for_capture())?;
    let queued = window.update(cx, |view, _, cx| view.queue_order_for_capture(cx))?;
    let target = queued
        .iter()
        .enumerate()
        .filter(|(index, _)| *index > current + 1)
        .filter_map(|(index, _)| {
            let bounds = window
                .update(cx, |view, _, _| view.queue_item_bounds_for_capture(index))
                .ok()??;
            (bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom())
                .then_some((index, bounds))
        })
        .max_by_key(|(index, _)| *index);
    let (target, bounds) = target
        .ok_or_else(|| io::Error::other("Прокрутка не показала записи очереди ниже текущей."))?;
    click(raw, point(bounds.left() + px(22.), bounds.center().y), cx)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        draw(raw, scene, None, cx)?;
        let playing = window.update(cx, |view, _, cx| view.queue_jump_state_for_capture(cx))?;
        if playing["index"] == target && playing["position"].as_f64().unwrap_or_default() > 0.2 {
            break;
        }
        require(
            Instant::now() < deadline,
            "Нажатие на строку очереди не запустило запись.",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    wheel(raw, anchor, scene.height * 8., cx)?;
    let before = window.update(cx, |view, _, cx| view.queue_jump_state_for_capture(cx))?;
    let tree = accessibility(
        raw,
        &directory.join("queue-current-track-before-a11y.json"),
        cx,
    )?;
    let button = node(&tree, QUEUE_JUMP).map(|node| node["aria"].clone());
    require(
        button.as_ref().and_then(|aria| aria["label"].as_str()) == Some(QUEUE_JUMP_LABEL),
        "Кнопка перехода в шапке очереди недоступна.",
    )?;
    window.update(cx, |view, window, cx| {
        view.press_queue_jump_for_capture(window, cx)
    })?;
    save_frame(raw, &directory.join("queue-current-track.png"), cx)?;
    let after = window.update(cx, |view, _, cx| view.queue_jump_state_for_capture(cx))?;
    let focused = focus_element(&accessibility(
        raw,
        &directory.join("queue-current-track-a11y.json"),
        cx,
    )?);
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    save_frame(raw, &directory.join("queue-current-track-settled.png"), cx)?;
    let settled = window.update(cx, |view, _, cx| view.queue_jump_state_for_capture(cx))?;
    require(
        before["index"] == after["index"] && after["index"] == settled["index"],
        "Переход в очереди сменил текущую запись.",
    )?;
    let moved = |state: &serde_json::Value| state["position"].as_f64().unwrap_or_default();
    require(
        (moved(&after) - moved(&before)).abs() < 0.2,
        &format!("Переход в очереди сдвинул позицию воспроизведения: {before} -> {after}"),
    )?;
    require(
        after["row_visible"] == true,
        "Текущая запись не попала в окно очереди.",
    )?;
    require(
        before["first_item"] != after["first_item"],
        "Ведущая строка очереди не изменилась после перехода.",
    )?;
    let entry = window
        .update(cx, |view, _, cx| view.queue_order_for_capture(cx))?
        .get(target)
        .map(|(id, _)| *id)
        .ok_or_else(|| io::Error::other("Текущая запись покинула очередь."))?;
    let expected = format!("NamedInteger({QUEUE_ENTRY:?}, {entry})");
    require(
        focused.as_deref() == Some(expected.as_str()),
        &format!("Фокус очереди остался на {focused:?} вместо {expected}."),
    )?;
    let row = window
        .update(cx, |view, _, _| view.queue_item_bounds_for_capture(target))?
        .ok_or_else(|| io::Error::other("Строка очереди исчезла после перехода."))?;
    let flash = row_luminance(&directory.join("queue-current-track.png"), row)?;
    let base = row_luminance(&directory.join("queue-current-track-settled.png"), row)?;
    require(
        (flash - base).abs() > 3.,
        &format!("Подсветка строки очереди не видна: {flash} против {base}"),
    )?;
    fs::write(
        directory.join("queue-current-track.json"),
        serde_json::to_vec_pretty(&json!({
            "target": target,
            "entry": entry,
            "button": button,
            "before": before,
            "after": after,
            "settled": settled,
            "focus": focused,
            "flash_luminance": flash,
            "settled_luminance": base,
        }))?,
    )?;
    println!(
        "{}: очередь прокручена к записи {target}, подсветка подтверждена",
        scene.name
    );
    window.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

fn wheel(
    raw: AnyWindowHandle,
    position: gpui::Point<gpui::Pixels>,
    delta: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        for event in [
            MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                ..Default::default()
            }
            .to_platform_input(),
        ] {
            window.dispatch_event(event, cx);
        }
        window.draw(cx).clear(cx);
    })?;
    Ok(())
}

fn click(
    raw: AnyWindowHandle,
    position: gpui::Point<gpui::Pixels>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| {
        for event in [
            MouseMoveEvent {
                position,
                ..Default::default()
            }
            .to_platform_input(),
            MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
        ] {
            window.dispatch_event(event, cx);
        }
    })?;
    Ok(())
}

fn focus_player(raw: AnyWindowHandle, id: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    super::studio::focus_with_tab(raw, &format!("Name({id:?})"), "shift-tab", cx)
}

fn focus_element(tree: &serde_json::Value) -> Option<String> {
    let focused = tree["gpui_focus"].as_str()?;
    tree["nodes"][focused]["element_id"]
        .as_str()
        .map(str::to_owned)
}

fn row_luminance(path: &Path, row: gpui::Bounds<gpui::Pixels>) -> gpui::Result<f32> {
    let frame = image::open(path)?.to_rgb8();
    let y = f32::from(row.center().y) as u32;
    let right = f32::from(row.right()) as u32;
    let mut total = 0f32;
    let mut count = 0f32;
    for x in (right.saturating_sub(150))..right.saturating_sub(30) {
        let pixel = frame.get_pixel(x, y);
        total += pixel
            .0
            .iter()
            .map(|&channel| f32::from(channel))
            .sum::<f32>();
        count += 1.;
    }
    Ok(total / count.max(1.))
}

fn save_frame(raw: AnyWindowHandle, path: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    raw.update(cx, |_, window, cx| -> gpui::Result<()> {
        window.draw(cx).clear(cx);
        window.render_to_image()?.save(path)?;
        Ok(())
    })?
}

async fn await_seekable(
    window: WindowHandle<MainView>,
    index: usize,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let timer = cx.background_executor().clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, _, track, seekable, _, _) = state(window, cx)?;
        if track == Some(index) && seekable {
            return Ok(());
        }
        require(
            Instant::now() < deadline,
            "libmpv не подтвердил доступ к перемотке записи.",
        )?;
        timer.timer(Duration::from_millis(50)).await;
    }
}

fn state(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<PlayerState> {
    window.update(cx, |view, _, cx| view.player_state_for_capture(cx))
}

fn key(raw: AnyWindowHandle, key: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let key = Keystroke::parse(key)?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(key.clone(), cx);
        window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
    })?;
    Ok(())
}

fn require(condition: bool, error: &str) -> gpui::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(error).into())
    }
}

struct MotionSetting(bool);

impl MotionSetting {
    fn read() -> io::Result<Self> {
        let mut enabled = 0i32;
        // Windows writes one BOOL into the live stack slot.
        if unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(enabled != 0))
    }

    fn write(enabled: bool) -> io::Result<()> {
        // SPI_SETCLIENTAREAANIMATION interprets pvParam as a BOOL value.
        // Send the change to the current session without updating the user profile.
        if unsafe {
            SystemParametersInfoW(
                SPI_SETCLIENTAREAANIMATION,
                0,
                usize::from(enabled) as *mut _,
                SPIF_SENDCHANGE,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for MotionSetting {
    fn drop(&mut self) {
        let _ = Self::write(self.0);
    }
}
