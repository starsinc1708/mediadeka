use std::{ffi::c_void, fs, io, path::Path};

use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, ScrollDelta, ScrollWheelEvent, Window,
    WindowHandle, point, px,
};
use mediadeka::MainView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClientRect, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowThreadProcessId, IsWindowVisible, SW_HIDE, SWP_HIDEWINDOW, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongW, SetWindowPos,
        ShowWindow, WS_EX_NOACTIVATE,
    },
};

use super::{
    Scene, accessibility, focus, focused, key, named, node, node_label, press, require, snapshot,
    wait,
};

const DWMWA_CLOAK: u32 = 13;
const DWMWA_CLOAKED: u32 = 14;
const DWM_CLOAKED_APP: u32 = 1;
const TRACK: &str = "Свет в переходе";
const RETURN_FOCUS: &str = "library-tab-tracks";

#[link(name = "dwmapi")]
unsafe extern "system" {
    #[link_name = "DwmSetWindowAttribute"]
    fn dwm_set(hwnd: HWND, attribute: u32, out: *const c_void, bytes: u32) -> i32;
    #[link_name = "DwmGetWindowAttribute"]
    fn dwm_get(hwnd: HWND, attribute: u32, out: *mut c_void, bytes: u32) -> i32;
}

pub(super) async fn verify(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw: AnyWindowHandle = window.into();
    let hwnd = raw.update(cx, |_, window, _| hwnd(window))??;
    let mut cleanup_error = None;
    let result = async {
        let guard = CloakedWindow::show(hwnd)?;
        let initial = rect(hwnd)?;
        let result = verify_hidden_fullscreen(window, scene, &guard, initial, output, cx).await;
        if result.is_err() {
            cleanup_error = restore_after_failure(raw, &guard, initial, cx)
                .await
                .err()
                .map(|error| format!("{error:#}"));
        }
        result
    }
    .await;
    if let Err(error) = &result {
        let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen()).ok();
        let window_rect = rect(hwnd).ok();
        fs::write(
            output.join("native-fullscreen-blocker.json"),
            serde_json::to_vec_pretty(&json!({
                "error": format!("{error:#}"),
                "cleanup_error": cleanup_error,
                "fullscreen_after_cleanup": fullscreen,
                "foreground_after_cleanup": unsafe { GetForegroundWindow() == hwnd },
                "window_rect_after_cleanup": window_rect,
            }))?,
        )?;
    }
    result
}

async fn verify_hidden_fullscreen(
    window: WindowHandle<MainView>,
    scene: Scene,
    guard: &CloakedWindow,
    initial: [i32; 4],
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw: AnyWindowHandle = window.into();
    let hwnd = guard.0;
    let monitor = monitor_rect(hwnd)?;
    verify_windowed_client(raw, hwnd, scene, cx)?;
    require(
        initial != monitor,
        "Начальное окно уже совпадает с границами монитора.",
    )?;
    window.update(cx, |view, window, _| -> gpui::Result<()> {
        require(!window.is_fullscreen(), "Начальное окно уже полноэкранное.")?;
        view.allow_native_listening_fullscreen_for_capture();
        Ok(())
    })??;

    let rank = wait(
        cx,
        "локальная запись в проекции медиатеки",
        |cx| {
            window.update(cx, |view, _, _| {
                view.library_rank_of_title_for_capture(TRACK)
            })
        },
    )
    .await?;
    let track = format!("library-row-{rank}");
    let initial_viewport = viewport(window, rank, cx)?;
    let wheel_events = reveal_track(window, rank, &track, cx)?;
    require(
        scene.width >= 1000. || wheel_events > 0,
        "Компактный сценарий должен достичь строки прокруткой.",
    )?;
    press(raw, &named(&track), cx)?;
    super::sound(window, TRACK, cx).await?;
    focus(raw, &named(RETURN_FOCUS), cx)?;
    let tree = save_frame(raw, output, "windowed", cx)?;
    let original_focus = raw.update(cx, |_, window, cx| window.focused(cx))?;
    require(
        original_focus.is_some() && focused(&tree) == Some(named(RETURN_FOCUS).as_str()),
        "Перед входом клавиатурный фокус должен быть на вкладке «Треки».",
    )?;
    let before_viewport = viewport(window, rank, cx)?;
    require(
        before_viewport["row_visible"] == true
            && (wheel_events == 0
                || before_viewport["offset_dip"] != initial_viewport["offset_dip"]),
        "Перед входом прокрутка должна оставить строку в видимом окне списка.",
    )?;
    let before = playback(window, cx)?;
    let before_position = position(&before)?;

    guard.verify_cloak()?;
    key(raw, "ctrl-l", cx)?;
    wait(
        cx,
        "Windows Fullscreen для скрытого DWM окна",
        |cx| {
            guard.verify_cloak()?;
            require(
                position(&playback(window, cx)?)? >= before_position,
                "При входе в Windows Fullscreen позиция звука сбросилась.",
            )?;
            let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen())?;
            Ok((fullscreen && rect(hwnd)? == monitor).then_some(()))
        },
    )
    .await?;
    let full = advance(window, before_position, cx).await?;
    let entered = save_frame(raw, output, "native-fullscreen", cx)?;
    require(
        node(&entered, "listening-fullscreen").is_some(),
        "Нет иммерсивного представления.",
    )?;
    let entered_focus = raw.update(cx, |_, window, cx| window.focused(cx))?;
    require(
        entered_focus.is_some()
            && entered_focus != original_focus
            && focused(&entered) == Some(named("listening-fullscreen").as_str()),
        "Вход не перенёс фокус GPUI.",
    )?;
    press(raw, &named("listening-text"), cx)?;
    save_frame(raw, output, "native-fullscreen-lyrics", cx)?;
    let before_exit = playback(window, cx)?;
    let leaving_position = position(&before_exit)?;

    key(raw, "escape", cx)?;
    wait(
        cx,
        "восстановление границ окна после Escape",
        |cx| {
            guard.verify_cloak()?;
            require(
                position(&playback(window, cx)?)? >= leaving_position,
                "При выходе из Windows Fullscreen позиция звука сбросилась.",
            )?;
            let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen())?;
            Ok((!fullscreen && rect(hwnd)? == initial).then_some(()))
        },
    )
    .await?;
    let after = advance(window, leaving_position, cx).await?;
    let restored = save_frame(raw, output, "restored", cx)?;
    let restored_focus = raw.update(cx, |_, window, cx| window.focused(cx))?;
    require(
        restored_focus == original_focus
            && focused(&restored) == Some(named(RETURN_FOCUS).as_str())
            && node(&restored, "listening-fullscreen").is_none()
            && node(&restored, "lyrics-fullscreen").is_none(),
        "Escape не восстановил фокус или оставил полноэкранное представление.",
    )?;
    let restored_viewport = viewport(window, rank, cx)?;
    require(
        restored_viewport == before_viewport && node(&restored, &track).is_some(),
        &format!(
            "Escape изменил положение списка или видимой строки: {before_viewport} -> {restored_viewport}."
        ),
    )?;
    verify_windowed_client(raw, hwnd, scene, cx)?;
    press(raw, &named("library-jump-current"), cx)?;
    let row_id = named(&track);
    let row_focus = wait(
        cx,
        "фокус виртуализированной строки",
        |cx| {
            let tree = snapshot(raw, cx)?;
            if focused(&tree) == Some(row_id.as_str()) {
                raw.update(cx, |_, window, cx| window.focused(cx))
            } else {
                Ok(None)
            }
        },
    )
    .await?;
    save_frame(raw, output, "row-focused", cx)?;
    key(raw, "ctrl-l", cx)?;
    wait(
        cx,
        "полноэкранный режим из строки",
        |cx| {
            guard.verify_cloak()?;
            let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen())?;
            Ok((fullscreen && rect(hwnd)? == monitor).then_some(()))
        },
    )
    .await?;
    key(raw, "escape", cx)?;
    wait(
        cx,
        "восстановление фокуса строки после Escape",
        |cx| {
            guard.verify_cloak()?;
            let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen())?;
            if fullscreen || rect(hwnd)? != initial {
                return Ok(None);
            }
            let tree = snapshot(raw, cx)?;
            let focus = raw.update(cx, |_, window, cx| window.focused(cx))?;
            Ok(
                (focus.as_ref() == Some(&row_focus) && focused(&tree) == Some(row_id.as_str()))
                    .then_some(()),
            )
        },
    )
    .await?;
    verify_windowed_client(raw, hwnd, scene, cx)?;
    let restored_row = save_frame(raw, output, "row-restored", cx)?;
    guard.verify_cloak()?;
    fs::write(
        output.join("native-fullscreen.json"),
        serde_json::to_vec_pretty(&json!({
            "cloaked_by_application": true,
            "no_activate_style": true,
            "foreground": false,
            "initial_rect": initial,
            "fullscreen_monitor_rect": monitor,
            "restored_rect": rect(hwnd)?,
            "focus": {
                "windowed": focused(&tree),
                "fullscreen": focused(&entered),
                "restored": focused(&restored),
                "virtualized_row_restored": focused(&restored_row),
            },
            "virtualized_track": track,
            "wheel_events": wheel_events,
            "viewport": { "initial": initial_viewport, "windowed": before_viewport, "restored": restored_viewport },
            "playback": { "before": before, "fullscreen": full, "before_exit": before_exit, "restored": after }
        }))?,
    )?;
    println!(
        "Нативный Windows Fullscreen вошёл и вышел на скрытом DWM окне. Фокус и воспроизведение сохранены."
    );
    Ok(())
}

fn verify_windowed_client(
    raw: AnyWindowHandle,
    hwnd: HWND,
    scene: Scene,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let mut bounds = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut bounds) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let scale = raw.update(cx, |_, window, _| window.scale_factor())?;
    let expected_scale = scene.dpi as f32 / 96.;
    let dimensions = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    let expected = (
        (scene.width * expected_scale).round() as i32,
        (scene.height * expected_scale).round() as i32,
    );
    require(
        dimensions == expected && (scale - expected_scale).abs() < f32::EPSILON,
        &format!(
            "Клиент HWND: {dimensions:?} при {scale}, ожидалось {expected:?} при {expected_scale}."
        ),
    )
}

async fn restore_after_failure(
    raw: AnyWindowHandle,
    guard: &CloakedWindow,
    initial: [i32; 4],
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen())?;
    let restore = if fullscreen {
        key(raw, "escape", cx)
    } else {
        Ok(())
    };
    if guard.is_foreground() {
        unsafe { ShowWindow(guard.0, SW_HIDE) };
    }
    restore?;
    if fullscreen {
        wait(
            cx,
            "аварийное восстановление окна после Fullscreen",
            |cx| {
                let fullscreen = raw.update(cx, |_, window, _| window.is_fullscreen())?;
                Ok((!fullscreen && rect(guard.0)? == initial).then_some(()))
            },
        )
        .await?;
    }
    require(
        !guard.is_foreground(),
        "Не удалось снять foreground capture HWND.",
    )
}

fn reveal_track(
    window: WindowHandle<MainView>,
    rank: usize,
    track: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<usize> {
    let raw = AnyWindowHandle::from(window);
    let prefix = format!("Слушать · {TRACK} · ");
    const WHEEL_LIMIT: usize = 16;
    for wheels in 0..=WHEEL_LIMIT {
        let tree = snapshot(raw, cx)?;
        if viewport(window, rank, cx)?["row_visible"] == true
            && node_label(&tree, track).is_some_and(|label| label.starts_with(&prefix))
        {
            return Ok(wheels);
        }
        if wheels < WHEEL_LIMIT {
            let position =
                window.update(cx, |view, _, _| view.liked_viewport_for_capture().center())?;
            super::control_feedback::events(
                raw,
                [ScrollWheelEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-48.))),
                    ..Default::default()
                }
                .to_platform_input()],
                cx,
            )?;
        }
    }
    Err(io::Error::other(format!("Строка «{TRACK}» недоступна после прокрутки.")).into())
}

fn viewport(window: WindowHandle<MainView>, rank: usize, cx: &mut AsyncApp) -> gpui::Result<Value> {
    window.update(cx, |view, window, _| {
        let (bounds, offset, _) = view.library_scroll_bounds_for_capture();
        let row = view.library_track_geometry_for_capture(rank, window).map(|(row, _)| row);
        let dip = f32::from;
        json!({
            "bounds_dip": [dip(bounds.left()), dip(bounds.top()), dip(bounds.size.width), dip(bounds.size.height)],
            "offset_dip": offset,
            "row_visible": row.is_some_and(|row| bounds.contains(&row.center())),
            "row_top_dip": row.map(|row| dip(row.top())),
        })
    })
}

fn playback(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<Value> {
    window
        .update(cx, |view, _, cx| view.sound_state_for_capture(cx))?
        .filter(|sound| sound["source"] == "Локальный файл")
        .ok_or_else(|| io::Error::other("Потерян локальный звук во время переключения.").into())
}

fn position(value: &Value) -> gpui::Result<f64> {
    value["position"]
        .as_f64()
        .ok_or_else(|| io::Error::other("Нет позиции libmpv.").into())
}

async fn advance(
    window: WindowHandle<MainView>,
    previous: f64,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    wait(
        cx,
        "звук продолжает воспроизводиться",
        |cx| {
            let tree = snapshot(window.into(), cx)?;
            require(
                node_label(&tree, "player-track") == Some(TRACK),
                "Композиция сменилась во время перехода.",
            )?;
            let sound = playback(window, cx)?;
            let position = position(&sound)?;
            require(
                position >= previous,
                "При смене режима позиция воспроизведения сбросилась.",
            )?;
            Ok((position >= previous + 0.2).then_some(sound))
        },
    )
    .await
}

fn save_frame(
    raw: AnyWindowHandle,
    output: &Path,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    raw.update(cx, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        window.render_to_image()
    })??
    .save(output.join(format!("{name}.png")))?;
    accessibility(raw, &output.join(format!("{name}-a11y.json")), cx)
}

struct CloakedWindow(HWND);

impl CloakedWindow {
    fn show(hwnd: HWND) -> gpui::Result<Self> {
        let mut pid = 0;
        // The capture window is live and hidden. The PID confirms ownership.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        require(
            pid == std::process::id() && unsafe { IsWindowVisible(hwnd) == 0 },
            "Полноэкранная проверка требует собственное скрытое окно.",
        )?;
        let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
        unsafe { SetWindowLongW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as i32) };
        require(
            no_activate(hwnd),
            "Win32 не установила WS_EX_NOACTIVATE на capture HWND.",
        )?;
        let enabled = 1_i32;
        let result = unsafe {
            dwm_set(
                hwnd,
                DWMWA_CLOAK,
                (&enabled as *const i32).cast(),
                size_of::<i32>() as u32,
            )
        };
        hresult(result, "DwmSetWindowAttribute(DWMWA_CLOAK)")?;
        let guard = Self(hwnd);
        guard
            .verify_cloak()
            .map_err(|error| io::Error::other(format!("До показа: {error:#}")))?;
        // Unlike the first ShowWindow call, this uses explicit no-activate
        // flags without applying the launcher's STARTUPINFO show state.
        if !set_visibility(hwnd, SWP_SHOWWINDOW) {
            return Err(io::Error::last_os_error().into());
        }
        guard
            .verify_cloak()
            .map_err(|error| io::Error::other(format!("После SWP_SHOWWINDOW: {error:#}")))?;
        require(
            unsafe { IsWindowVisible(hwnd) != 0 },
            "Win32 не установила WS_VISIBLE на cloaked HWND.",
        )?;
        Ok(guard)
    }

    fn verify_cloak(&self) -> gpui::Result<()> {
        require(
            no_activate(self.0),
            "Capture HWND потеряло WS_EX_NOACTIVATE.",
        )?;
        let mut flags = 0_u32;
        let result = unsafe {
            dwm_get(
                self.0,
                DWMWA_CLOAKED,
                (&mut flags as *mut u32).cast(),
                size_of::<u32>() as u32,
            )
        };
        hresult(result, "DwmGetWindowAttribute(DWMWA_CLOAKED)")?;
        require(
            flags & DWM_CLOAKED_APP != 0,
            &format!("DWM не подтвердил app cloak, flags={flags:#x}."),
        )?;
        require(!self.is_foreground(), "Cloaked HWND получило foreground.")
    }

    fn is_foreground(&self) -> bool {
        unsafe { GetForegroundWindow() == self.0 }
    }
}

impl Drop for CloakedWindow {
    fn drop(&mut self) {
        // The GPUI host is closed by the caller directly after the scenario.
        // App cloak remains set until that window is destroyed.
        if self.is_foreground() {
            unsafe { ShowWindow(self.0, SW_HIDE) };
        } else {
            set_visibility(self.0, SWP_HIDEWINDOW);
        }
    }
}

fn no_activate(hwnd: HWND) -> bool {
    (unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } & WS_EX_NOACTIVATE as i32) != 0
}

fn set_visibility(hwnd: HWND, action: u32) -> bool {
    // The handle belongs to the still-live GPUI window owned by this scenario.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            action | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE,
        ) != 0
    }
}

fn hresult(code: i32, operation: &str) -> gpui::Result<()> {
    require(
        code >= 0,
        &format!("{operation} вернул HRESULT 0x{:08X}.", code as u32),
    )
}

fn hwnd(window: &Window) -> gpui::Result<HWND> {
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|error| io::Error::other(error.to_string()))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
        _ => Err(io::Error::other("Ожидалось окно Win32.").into()),
    }
}

fn as_array(rect: RECT) -> [i32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn rect(hwnd: HWND) -> gpui::Result<[i32; 4]> {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(as_array(rect))
}

fn monitor_rect(hwnd: HWND) -> gpui::Result<[i32; 4]> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(as_array(info.rcMonitor))
}
