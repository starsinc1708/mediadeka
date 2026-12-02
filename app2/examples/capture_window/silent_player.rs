use std::{env, ffi::OsString, fs, io, path::PathBuf};

use gpui::AnyWindowHandle;
use mediadeka::CaptureLayout;

use super::{
    Scene, draw, fail,
    sound::{accessibility, activate_accessibility, node, node_label},
};

#[path = "silent_player/porcelain.rs"]
mod porcelain;
#[path = "silent_player/volume.rs"]
mod volume;

pub(super) fn run(mut args: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let output = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("Missing output directory"))?;
    if args.next().is_some() {
        return Err(io::Error::other("Unexpected argument").into());
    }
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    unsafe {
        env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
    }
    mediadeka::application().run(move |cx| {
        let anchor = mediadeka::open_silent_player_capture(
            cx,
            CaptureLayout {
                width: 800.,
                height: 400.,
                reduced_motion: true,
            },
            false,
        )
        .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let _profile = profile;
            let result: gpui::Result<()> = async {
                resize_hidden(anchor, 800., 400., cx)?;
                for (width, height) in [(800., 400.), (1100., 700.)] {
                    for playing in [false, true] {
                        let name = format!(
                            "{}x{}-{}",
                            width as u32,
                            height as u32,
                            if playing { "playing" } else { "paused" }
                        );
                        let layout = CaptureLayout {
                            width,
                            height,
                            reduced_motion: true,
                        };
                        let raw: AnyWindowHandle = cx.update(|cx| {
                            mediadeka::open_silent_player_capture(cx, layout, playing)
                        })?;
                        resize_hidden(raw, width, height, cx)?;
                        activate_accessibility(raw, cx)?;
                        let scene = Scene {
                            name: "silent-player",
                            width,
                            height,
                            dpi: 96,
                            reduced: true,
                        };
                        ensure_hidden(raw, cx)?;
                        draw(raw, scene, Some(&output.join(format!("{name}.png"))), cx)?;
                        let tree =
                            accessibility(raw, &output.join(format!("{name}-a11y.json")), cx)?;
                        let label = if playing {
                            "Пауза"
                        } else {
                            "Воспроизвести"
                        };
                        let selected = ["player-shuffle", "player-repeat"].into_iter().all(|id| {
                            node(&tree, id).is_some_and(|node| node["aria"]["toggled"] == "True")
                        });
                        let value = |id| {
                            node(&tree, id).and_then(|node| node["aria"]["numeric_value"].as_f64())
                        };
                        let role = |id, role| {
                            node(&tree, id).is_some_and(|node| node["aria"]["role"] == role)
                        };
                        let range = |id, min, max| {
                            node(&tree, id).is_some_and(|node| {
                                node["aria"]["min_numeric_value"] == min
                                    && node["aria"]["max_numeric_value"] == max
                            })
                        };
                        let valid = node_label(&tree, "player-play") == Some(label)
                            && [
                                "player-play",
                                "player-prev",
                                "player-next",
                                "player-shuffle",
                                "player-repeat",
                            ]
                            .into_iter()
                            .all(|id| role(id, "Button"))
                            && role("player-progress", "Slider")
                            && range("player-progress", 0., 240.)
                            && role("player-volume", "Slider")
                            && range("player-volume", 0., 1.)
                            && selected
                            && value("player-progress").is_some_and(|v| {
                                (v - if playing { 120. } else { 90. }).abs() < 0.1
                            })
                            && value("player-volume").is_some_and(|v| (v - 0.6).abs() < 0.01);
                        if !valid {
                            return Err(io::Error::other(format!(
                                "Invalid passive player state: {name}"
                            ))
                            .into());
                        }
                        if !playing {
                            porcelain::verify(
                                raw,
                                scene,
                                &output.join(format!("porcelain-{name}")),
                                cx,
                            )
                            .await?;
                            volume::verify(raw, scene, &output.join(format!("volume-{name}")), cx)?;
                        }
                        ensure_hidden(raw, cx)?;
                        raw.update(cx, |_, window, _| window.remove_window())?;
                    }
                }
                Ok(())
            }
            .await;
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
            if let Err(error) = result {
                fail(error);
            }
        })
        .detach();
    });
    Ok(())
}

fn resize_hidden(
    raw: AnyWindowHandle,
    width: f32,
    height: f32,
    cx: &mut gpui::AsyncApp,
) -> gpui::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetForegroundWindow, GetWindowRect, IsWindowVisible, SIZE_RESTORED,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetWindowPos,
        WM_SIZE,
    };
    let (hwnd, scale) = raw.update(cx, |_, window, _| -> gpui::Result<_> {
        let handle = HasWindowHandle::window_handle(window).map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("Expected Win32 window").into());
        };
        Ok((
            handle.hwnd.get() as windows_sys::Win32::Foundation::HWND,
            window.scale_factor(),
        ))
    })??;
    if unsafe { IsWindowVisible(hwnd) != 0 || GetForegroundWindow() == hwnd } {
        return Err(io::Error::other("Capture window is visible or foreground").into());
    }
    let target = [
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    ];
    let (mut client, mut outer) = (Default::default(), Default::default());
    for _ in 0..2 {
        if unsafe { GetClientRect(hwnd, &mut client) == 0 || GetWindowRect(hwnd, &mut outer) == 0 }
        {
            return Err(io::Error::last_os_error().into());
        }
        let size = [client.right - client.left, client.bottom - client.top];
        if size == target {
            break;
        }
        let outer_width = target[0] + outer.right - outer.left - size[0];
        let outer_height = target[1] + outer.bottom - outer.top - size[1];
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
    }
    if unsafe { GetClientRect(hwnd, &mut client) == 0 } {
        return Err(io::Error::last_os_error().into());
    }
    if [client.right - client.left, client.bottom - client.top] != target {
        return Err(io::Error::other("Unexpected client size").into());
    }
    let packed =
        u32::from(u16::try_from(target[0])?) | (u32::from(u16::try_from(target[1])?) << 16);
    unsafe {
        SendMessageW(hwnd, WM_SIZE, SIZE_RESTORED as usize, packed as isize);
    }
    let viewport = raw.update(cx, |_, window, cx| {
        window.bounds_changed(cx);
        window.viewport_size()
    })?;
    if (f32::from(viewport.width) - width).abs() > 0.1
        || (f32::from(viewport.height) - height).abs() > 0.1
        || unsafe { IsWindowVisible(hwnd) != 0 || GetForegroundWindow() == hwnd }
    {
        return Err(io::Error::other("Capture viewport or foreground mismatch").into());
    }
    Ok(())
}

pub(super) fn ensure_hidden(raw: AnyWindowHandle, cx: &mut gpui::AsyncApp) -> gpui::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindowVisible};
    raw.update(cx, |_, window, _| -> gpui::Result<()> {
        let handle = HasWindowHandle::window_handle(window).map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("Expected Win32 window").into());
        };
        let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        if unsafe { IsWindowVisible(hwnd) != 0 || GetForegroundWindow() == hwnd } {
            return Err(io::Error::other("Capture window is visible or foreground").into());
        }
        Ok(())
    })?
}
