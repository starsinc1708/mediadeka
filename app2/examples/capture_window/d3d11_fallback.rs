use std::{fs, io, path::PathBuf};

use gpui::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Corners, IntoElement, Render, Shader,
    ShaderInstance, Window, WindowBounds, WindowHandle, WindowOptions, canvas, div, prelude::*, px,
    rgb, size,
};
use serde_json::json;

use super::{Scene, native_dpi_change, render_image};

const SCENE: Scene = Scene {
    name: "d3d11-fallback",
    width: 800.,
    height: 400.,
    dpi: 96,
    reduced: true,
};

struct StaticGlass {
    shader: Shader,
    instance: ShaderInstance,
}

impl Render for StaticGlass {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let shader = self.shader;
        let instance = self.instance;
        div().size_full().bg(rgb(0x17151d)).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    window.paint_shader(bounds, Corners::default(), &shader, instance);
                },
            )
            .size_full(),
        )
    }
}

pub(super) fn run(output: PathBuf) -> gpui::Result<()> {
    fs::create_dir_all(&output)?;
    let embedded = sample(false)?;
    let rejected = sample(true)?;
    if embedded.shader.id() == rejected.shader.id() {
        return Err(io::Error::other("Варианты байткода получили один ID шейдера.").into());
    }
    mediadeka::application().run(move |cx| {
        let embedded = open(embedded, cx).unwrap_or_else(|error| super::fail(error));
        let rejected = open(rejected, cx).unwrap_or_else(|error| super::fail(error));
        cx.spawn(async move |cx| {
            let result = compare(&output, embedded, rejected, cx);
            for window in [embedded, rejected] {
                let raw = AnyWindowHandle::from(window);
                let _ = raw.update(cx, |_, window, _| window.remove_window());
            }
            if let Err(error) = result {
                super::fail(error);
            }
        })
        .detach();
    });
    Ok(())
}

fn sample(reject_fragment: bool) -> gpui::Result<StaticGlass> {
    let (shader, instance) = mediadeka::d3d11_fallback_sample_for_capture(reject_fragment)
        .ok_or_else(|| io::Error::other("Не зарегистрирован материал Fluid Glass."))?;
    Ok(StaticGlass { shader, instance })
}

fn open(view: StaticGlass, cx: &mut App) -> gpui::Result<WindowHandle<StaticGlass>> {
    let bounds = Bounds::centered(None, size(px(SCENE.width - 1.), px(SCENE.height)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            show: false,
            focus: false,
            ..Default::default()
        },
        move |_, cx| cx.new(|_| view),
    )
}

fn compare(
    output: &std::path::Path,
    embedded: WindowHandle<StaticGlass>,
    rejected: WindowHandle<StaticGlass>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let (reference, reference_gpu) = frame(embedded, cx)?;
    reference.save(output.join("embedded.png"))?;
    let (fallback, fallback_gpu) = frame(rejected, cx)?;
    fallback.save(output.join("fallback.png"))?;
    let mut pixels = reference.pixels();
    if pixels
        .next()
        .is_none_or(|first| pixels.all(|pixel| pixel == first))
    {
        return Err(io::Error::other("Эталонный кадр Fluid Glass одноцветный.").into());
    }
    if reference_gpu != fallback_gpu || reference != fallback {
        return Err(io::Error::other("Кадр после отказа DXBC не совпал с эталоном.").into());
    }
    let evidence = json!({
        "pid": std::process::id(),
        "gpu": reference_gpu,
        "rgba_equal": true,
        "frame_pixels": [reference.width(), reference.height()],
    });
    fs::write(
        output.join("d3d11-fallback.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    println!("{evidence}");
    Ok(())
}

fn frame(
    view: WindowHandle<StaticGlass>,
    cx: &mut AsyncApp,
) -> gpui::Result<(image::RgbaImage, String)> {
    let raw = AnyWindowHandle::from(view);
    raw.update(cx, |_, window, _| native_dpi_change(window, SCENE))??
        .apply();
    let gpu = raw
        .update(cx, |_, window, _| window.gpu_specs())?
        .filter(|gpu| !gpu.is_software_emulated)
        .ok_or_else(|| io::Error::other("Для проверки требуется аппаратный Direct3D."))?;
    Ok((render_image(raw, SCENE, cx)?, gpu.device_name))
}
