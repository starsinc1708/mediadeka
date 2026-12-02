//! Native profile acceptance and offscreen rendering wall time.

use std::{
    env, fs, io,
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AsyncApp, WindowHandle};
use mediadeka::{
    GlassPalette, MainView, PatternId, PatternSelection, QualityChoice, VisualSettings,
};
use serde_json::{Value, json};

use super::super::render_image;
use super::{Scene, require};

// A color-field patch between the desktop toolbar and track list.
const BACKGROUND: [u32; 4] = [1370, 80, 1700, 170];
const PHASES_MS: [u64; 2] = [0, 2000];
const WARM_SAMPLES: usize = 8;
const EXTENDED_SAMPLES: usize = 120;
const PHASE_STEP_MS: u64 = 40;
const MEASUREMENT: &str = "Warmed forced GPUI draw, native GPU rasterization and readback, excluding PNG encoding and screen presentation.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Performance {
    Standard,
    Extended,
}

pub(super) fn requested() -> Option<String> {
    env::var("MEDIADEKA_GLASS_QUALITY")
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

pub(super) fn verify(
    window: WindowHandle<MainView>,
    scene: Scene,
    requested: &str,
    output: &Path,
    performance: Option<Performance>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    if performance.is_some() {
        window.update(cx, |view, window, cx| {
            view.set_visual_for_capture(
                GlassPalette::Solar,
                VisualSettings {
                    pattern: PatternSelection::Fixed(PatternId::ThermalFlow),
                    quality: QualityChoice::High,
                    ..VisualSettings::default()
                },
                window,
                cx,
            );
        })?;
    }
    let selected = match requested {
        "ultra" => ("ultra", 1.0, 60, true),
        "high" => ("high", 0.75, 60, true),
        "balanced" => ("balanced", 0.50, 30, true),
        "eco" => ("eco", 0.375, 15, false),
        "static" => ("static", 0.50, 0, false),
        _ => {
            return Err(io::Error::other(format!(
                "Неизвестный профиль Fluid Glass {requested:?}."
            ))
            .into());
        }
    };
    let expected = if scene.reduced {
        ("static", 0.50, 0, false)
    } else {
        selected
    };
    let (actual, device, dpi_scale) = window.update(cx, |view, window, cx| {
        (
            view.fluid_glass_quality_for_capture(window, cx),
            window.gpu_specs(),
            window.scale_factor(),
        )
    })?;
    let effects = !env::var_os("MEDIADEKA_GLASS_EFFECTS").is_some_and(|value| value == "off");
    require(
        actual == effects.then_some(expected),
        &format!(
            "Профиль {requested} в сцене {} вернул {actual:?}.",
            scene.name
        ),
    )?;
    if performance.is_some() {
        require(
            actual.is_some() && device.as_ref().is_some_and(|gpu| !gpu.is_software_emulated),
            "Профиль требует активного шейдера и аппаратного GPU.",
        )?;
    }
    let Some((effective, raster_scale, fps, reactive_audio)) = actual else {
        return Ok(());
    };
    let pixels = [
        (scene.width * dpi_scale).round() as u32,
        (scene.height * dpi_scale).round() as u32,
    ];
    let probe = (scene.width == 1920. && scene.height == 1080. && scene.dpi == 96)
        .then(|| probe(window, scene, output, fps, cx))
        .transpose()?;
    let memory = if performance.is_some() {
        require(
            probe.is_some(),
            "Отсутствует полный замер кадров 1920×1080 при 96 DPI.",
        )?;
        Some(process_memory())
    } else {
        None
    };
    fs::write(
        output.join("quality-profile.json"),
        serde_json::to_vec_pretty(&json!({
            "requested": requested,
            "effective": effective,
            "device": device,
            "dimensions_dip": [scene.width, scene.height],
            "frame_pixels": pixels,
            "dpi_scale": dpi_scale,
            "reduced_motion": scene.reduced,
            "background_raster_scale": raster_scale,
            "nominal_background_pixels": pixels.map(|extent| (extent as f32 * raster_scale).ceil() as u32),
            "target_atmosphere_fps": fps,
            "audio_reactive": reactive_audio,
            "probe": probe,
            "process_memory": memory,
        }))?,
    )?;
    println!(
        "{}: Fluid Glass {requested} → {effective}, background {:.1}%, target {fps} fps, audio {reactive_audio}",
        scene.name,
        raster_scale * 100.
    );
    if performance == Some(Performance::Extended) {
        extended_probe(window, scene, output, cx)?;
    }
    Ok(())
}

fn probe(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    fps: u32,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let [start, end] = PHASES_MS;
    let before = sample(window, scene, start, cx)?;
    let after = sample(window, scene, end, cx)?;
    let [left, top, right, bottom] = BACKGROUND;
    let changed = (top..bottom)
        .flat_map(|y| (left..right).map(move |x| (x, y)))
        .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
        .count();

    let elapsed_ms = sample_frame_times::<WARM_SAMPLES>(window, scene, end, cx)?;
    let mut sorted = elapsed_ms;
    sorted.sort_by(f64::total_cmp);
    let median_ms = (sorted[WARM_SAMPLES / 2 - 1] + sorted[WARM_SAMPLES / 2]) / 2.;

    let frames = ["quality-0ms.png", "quality-2000ms.png"];
    before.save(output.join(frames[0]))?;
    after.save(output.join(frames[1]))?;
    set_phase(window, 0, cx)?;
    require(
        (changed > 0) == (fps > 0),
        &format!(
            "Движение фона не соответствует профилю {fps} кадр/с. Изменилось {changed} пикселей."
        ),
    )?;
    println!(
        "Fluid Glass profile: {changed} changed background pixels and {median_ms:.2} ms median offscreen capture including GPU readback"
    );
    Ok(json!({
        "region_exclusive_right_bottom": BACKGROUND,
        "shader_phases_ms": PHASES_MS,
        "frames": frames,
        "changed_pixels": changed,
        "forced_offscreen_frame_wall_ms": elapsed_ms,
        "median_wall_ms": median_ms,
        "measurement": MEASUREMENT,
    }))
}

fn extended_probe(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let previous_phase = PHASES_MS[1] + WARM_SAMPLES as u64 * PHASE_STEP_MS;
    let before = process_memory();
    let elapsed_ms = sample_frame_times::<EXTENDED_SAMPLES>(window, scene, previous_phase, cx)?;
    let after = process_memory();
    set_phase(window, 0, cx)?;

    let mut sorted = elapsed_ms;
    sorted.sort_unstable_by(f64::total_cmp);
    let at = |percent: usize| sorted[(sorted.len() * percent).div_ceil(100) - 1];
    let (p50, p95, p99) = (at(50), at(95), at(99));
    fs::write(
        output.join("quality-performance-extended.json"),
        serde_json::to_vec_pretty(&json!({
            "quality_profile": "quality-profile.json",
            "measurement": MEASUREMENT,
            "samples": elapsed_ms.len(),
            "first_shader_phase_ms": previous_phase + PHASE_STEP_MS,
            "shader_phase_step_ms": PHASE_STEP_MS,
            "forced_offscreen_frame_wall_ms": elapsed_ms.as_slice(),
            "wall_percentiles_ms": { "p50": p50, "p95": p95, "p99": p99 },
            "process_memory": { "before": before, "after": after },
        }))?,
    )?;
    println!(
        "Fluid Glass extended: {EXTENDED_SAMPLES} warmed offscreen samples with readback, p50 {p50:.2} ms, p95 {p95:.2} ms, p99 {p99:.2} ms"
    );
    Ok(())
}

fn process_memory() -> Value {
    let (working_set, private, dedicated_gpu) = MainView::process_memory_for_capture();
    json!({
        "working_set_bytes": working_set,
        "private_bytes": private,
        "dedicated_gpu_bytes": dedicated_gpu,
    })
}

fn sample_frame_times<const N: usize>(
    window: WindowHandle<MainView>,
    scene: Scene,
    previous_phase_ms: u64,
    cx: &mut AsyncApp,
) -> gpui::Result<[f64; N]> {
    let mut elapsed_ms = [0.; N];
    for (index, elapsed) in elapsed_ms.iter_mut().enumerate() {
        let now = Instant::now();
        sample(
            window,
            scene,
            previous_phase_ms + (index + 1) as u64 * PHASE_STEP_MS,
            cx,
        )?;
        *elapsed = now.elapsed().as_secs_f64() * 1000.;
    }
    Ok(elapsed_ms)
}

fn sample(
    window: WindowHandle<MainView>,
    scene: Scene,
    phase_ms: u64,
    cx: &mut AsyncApp,
) -> gpui::Result<image::RgbaImage> {
    set_phase(window, phase_ms, cx)?;
    render_image(window.into(), scene, cx)
}

fn set_phase(window: WindowHandle<MainView>, phase_ms: u64, cx: &mut AsyncApp) -> gpui::Result<()> {
    window.update(cx, |view, _, cx| {
        view.sample_fluid_glass_for_capture(Duration::from_millis(phase_ms), cx);
    })
}
