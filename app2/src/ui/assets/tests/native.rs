use std::{io, sync::mpsc, time::Duration};

use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Entity, PathBuilder, QuitMode, StyleRefinement,
    WindowBounds, WindowHandle, WindowOptions, canvas, point, rgb, rgba,
};
use image::RgbaImage;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::json;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, IsWindow, IsWindowVisible, SIZE_RESTORED, SendMessageW,
        WM_DPICHANGED, WM_PAINT, WM_SIZE,
    },
};

use super::*;
use crate::ui::fluid_glass::artwork::{self, Seed};

mod dxgi;
use dxgi::Adapter;

const LARGEST_CLIENT: (u32, u32, u32) = (1920, 1000, 144);
const SIZE_SEQUENCE: [(u32, u32, u32); 5] = [
    (800, 400, 96),
    (1280, 720, 96),
    (1200, 600, 144),
    LARGEST_CLIENT,
    (800, 400, 96),
];
const CYCLES: usize = 5;
const RESIZE_SETTLE_DELAY: Duration = Duration::from_millis(250);
const RETIRE_DELAY: Duration = Duration::from_millis(2200);

struct CachedMark {
    edge: f32,
    renders: usize,
}

impl Render for CachedMark {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        mark(LOGO, px(self.edge))
    }
}

struct Scene {
    mark: Entity<CachedMark>,
    effects: bool,
}

impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x17151d))
            .when(self.effects, |scene| {
                scene
                    .child(artwork::pattern(Seed::playlist(1), px(0.), 1.))
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .w(px(200.))
                            .h(px(150.))
                            .backdrop_blur(px(10.))
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    |bounds, (), window, _| {
                                        let center = bounds.center();
                                        let mut path = PathBuilder::fill();
                                        path.move_to(bounds.origin);
                                        path.line_to(point(bounds.right(), center.y));
                                        path.line_to(point(center.x, bounds.bottom()));
                                        path.close();
                                        window.paint_path(path.build().unwrap(), rgba(0xe4caff80));
                                    },
                                )
                                .size_full(),
                            )
                            .child("Mediadeka"),
                    )
            })
            .child(
                self.mark
                    .clone()
                    .cached(StyleRefinement::default().absolute().size(px(320.))),
            )
    }
}

#[test]
#[ignore = "requires hardware D3D11 and DXGI video-memory counters"]
fn gpu_resources_retire_across_hidden_windows() {
    let (sender, receiver) = mpsc::channel();
    crate::ui::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            artwork::configure(cx, false);
            cx.spawn(async move |cx| {
                let result = capture(cx).await;
                let _ = sender.send(result);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    receiver.recv().unwrap().unwrap();
}

async fn capture(cx: &mut AsyncApp) -> gpui::Result<()> {
    assert!(cx.update(|cx| artwork::optics_enabled(cx)));
    let stable = open(cx, false, 48.)?;
    let gpu = stable
        .update(cx, |_, window, _| window.gpu_specs())?
        .filter(|gpu| !gpu.is_software_emulated)
        .ok_or_else(|| io::Error::other("Hardware D3D11 adapter required"))?;
    let adapter = Adapter::find(&gpu.device_name)?;
    resize(stable, SIZE_SEQUENCE[0], cx)?;
    let stable_frame = draw(stable, cx)?;
    let first_pixel = stable_frame.get_pixel(0, 0);
    assert!(stable_frame.pixels().any(|pixel| pixel != first_pixel));
    let one_window_baseline = adapter.query()?;
    let changing = open(cx, true, 64.)?;
    resize(changing, SIZE_SEQUENCE[0], cx)?;
    let eviction_peak = adapter.measure(|| verify_eviction(stable, changing, stable_frame, cx))?;
    let (&small_client, growing) = SIZE_SEQUENCE.split_last().unwrap();
    let mut resize_peaks = Vec::new();
    let mut largest_settled = Vec::new();
    let mut downsized = Vec::new();
    for _ in 0..CYCLES {
        let growing_peak = adapter.measure(|| {
            for &scene in growing {
                draw_at_size(changing, scene, cx)?;
            }
            Ok(())
        })?;
        cx.background_executor().timer(RESIZE_SETTLE_DELAY).await;
        let largest = adapter.query()?;
        largest_settled.push(largest);
        let shrinking_peak = adapter.measure(|| draw_at_size(changing, small_client, cx))?;
        resize_peaks.push(growing_peak.max(largest).max(shrinking_peak));
        cx.background_executor().timer(RESIZE_SETTLE_DELAY).await;
        downsized.push(adapter.query()?);
    }

    let mut reopen_peaks = Vec::new();
    let mut reopen_settled = Vec::new();
    let mut closed = Vec::new();
    close(changing, cx).await?;
    closed.push(adapter.query()?);
    for _ in 1..CYCLES {
        let changing = open(cx, true, 64.)?;
        let sampled = adapter.measure(|| draw_at_size(changing, LARGEST_CLIENT, cx))?;
        cx.background_executor().timer(RESIZE_SETTLE_DELAY).await;
        let settled = adapter.query()?;
        reopen_peaks.push(sampled.max(settled));
        reopen_settled.push(settled);
        close(changing, cx).await?;
        closed.push(adapter.query()?);
    }
    close(stable, cx).await?;
    let all_closed = adapter.query()?;
    let peak = resize_peaks
        .iter()
        .chain(&reopen_peaks)
        .fold(eviction_peak, |max, &sample| max.max(sample));
    let evidence = json!({
        "adapter": gpu.device_name,
        "driver": gpu.driver_info,
        "source": "IDXGIAdapter3 QueryVideoMemoryInfo CurrentUsage, node 0",
        "one_window_baseline": one_window_baseline,
        "resize_client_width_height_dpi": SIZE_SEQUENCE,
        "resize_cycles_same_window": CYCLES,
        "cross_window": {
            "old_tile_retired": true,
            "cached_view_rebuilt": true,
            "rgba_equal": true,
            "peak": eviction_peak,
        },
        "resize_peaks": resize_peaks,
        "largest_settled": largest_settled,
        "downsized": downsized,
        "reopen_peaks": reopen_peaks,
        "reopen_settled": reopen_settled,
        "native_hwnds_destroyed": CYCLES + 1,
        "one_window_closed": closed,
        "all_windows_closed": all_closed,
        "peak": peak,
    });
    println!("{evidence}");
    assert!(
        downsized
            .iter()
            .zip(&largest_settled)
            .all(|(&sample, &peak)| sample.decreased_from(peak)),
        "usage did not retire after resize to the smaller client"
    );
    assert!(
        all_closed.decreased_from(peak),
        "usage did not retire after both windows closed"
    );
    for (phase, samples, warm_index) in [
        ("largest size", &largest_settled, 1),
        ("downsize", &downsized, 1),
        ("reopen", &reopen_settled, 1),
        ("close", &closed, 2),
    ] {
        let warm = samples[warm_index];
        assert!(
            samples[warm_index + 1..]
                .iter()
                .all(|usage| usage.within(warm)),
            "{phase} usage exceeded the warmed plateau",
        );
    }
    Ok(())
}

fn verify_eviction(
    stable: WindowHandle<Scene>,
    changing: WindowHandle<Scene>,
    stable_frame: RgbaImage,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let (old, renders) = stable.update(cx, |view, window, cx| {
        let cached = view.mark.read(cx);
        let key = (
            LOGO,
            mark_raster_side(px(cached.edge), window.scale_factor()),
        );
        (cx.global::<MarkCache>().0[&key].clone(), cached.renders)
    })?;
    assert_eq!(draw(stable, cx)?, stable_frame);
    assert_eq!(
        stable.update(cx, |view, _, cx| view.mark.read(cx).renders)?,
        renders
    );
    let changing_raw = AnyWindowHandle::from(changing);
    for side in 65..=64 + MARK_CACHE_ENTRIES {
        changing.update(cx, |view, _, cx| {
            view.mark.update(cx, |mark, cx| {
                mark.edge = side as f32;
                cx.notify();
            });
        })?;
        changing_raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    let stable_hwnd = stable.update(cx, |view, window, cx| -> gpui::Result<HWND> {
        assert_eq!(view.mark.read(cx).renders, renders);
        let frame = window.render_to_image()?;
        let background = frame.get_pixel(0, 0);
        assert!(frame.pixels().all(|pixel| pixel == background));
        hwnd(window)
    })??;
    unsafe { SendMessageW(stable_hwnd, WM_PAINT, 0, 0) };
    stable.update(cx, |view, window, cx| {
        let painted = view.mark.read(cx);
        let key = (
            LOGO,
            mark_raster_side(px(painted.edge), window.scale_factor()),
        );
        let cache = &cx.global::<MarkCache>().0;
        let current = &cache[&key];
        assert!(cache.len() <= MARK_CACHE_ENTRIES);
        assert!(painted.renders > renders);
        assert!(!Arc::ptr_eq(&old, current));
        assert_eq!(window.render_to_image()?, stable_frame);
        Ok(())
    })?
}

fn open(cx: &mut AsyncApp, effects: bool, edge: f32) -> gpui::Result<WindowHandle<Scene>> {
    cx.update(|cx| {
        let bounds = gpui::Bounds::centered(None, size(px(800.), px(400.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| {
                let mark = cx.new(|_| CachedMark { edge, renders: 0 });
                cx.new(|_| Scene { mark, effects })
            },
        )
    })
}

fn draw(handle: WindowHandle<Scene>, cx: &mut AsyncApp) -> gpui::Result<RgbaImage> {
    AnyWindowHandle::from(handle).update(cx, |_, window, cx| {
        window.draw(cx).clear(cx);
        window.render_to_image()
    })?
}

fn draw_at_size(
    handle: WindowHandle<Scene>,
    dimensions: (u32, u32, u32),
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    resize(handle, dimensions, cx)?;
    let frame = draw(handle, cx)?;
    assert_eq!(frame.dimensions(), (dimensions.0, dimensions.1));
    Ok(())
}

async fn close(handle: WindowHandle<Scene>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let hwnd = handle.update(cx, |_, window, _| hwnd(window))??;
    assert_ne!(unsafe { IsWindow(hwnd) }, 0);
    let count = cx.update(|cx| cx.windows().len());
    let _ = handle.update(cx, |_, window, _| window.remove_window());
    assert_eq!(cx.update(|cx| cx.windows().len()) + 1, count);
    cx.background_executor().timer(RETIRE_DELAY).await;
    assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    Ok(())
}

fn hwnd(window: &Window) -> gpui::Result<HWND> {
    let native = HasWindowHandle::window_handle(window).map_err(io::Error::other)?;
    let RawWindowHandle::Win32(raw) = native.as_raw() else {
        return Err(io::Error::other("Expected a Win32 HWND").into());
    };
    let hwnd = raw.hwnd.get() as HWND;
    assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
    Ok(hwnd)
}

fn resize(
    handle: WindowHandle<Scene>,
    (width, height, dpi): (u32, u32, u32),
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let hwnd = handle.update(cx, |_, window, _| hwnd(window))??;
    let mut outer = RECT::default();
    let mut client = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut outer) == 0 || GetClientRect(hwnd, &mut client) == 0 } {
        return Err(io::Error::last_os_error().into());
    }
    outer.right += width as i32 - (client.right - client.left);
    outer.bottom += height as i32 - (client.bottom - client.top);
    unsafe {
        SendMessageW(
            hwnd,
            WM_DPICHANGED,
            (dpi | dpi << 16) as usize,
            &outer as *const _ as isize,
        );
        if GetClientRect(hwnd, &mut client) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        assert_eq!(
            (client.right - client.left, client.bottom - client.top),
            (width as i32, height as i32)
        );
        SendMessageW(
            hwnd,
            WM_SIZE,
            SIZE_RESTORED as usize,
            (width | height << 16) as isize,
        );
    }
    assert_eq!(
        handle.update(cx, |_, window, _| window.scale_factor())?,
        dpi as f32 / 96.
    );
    Ok(())
}
