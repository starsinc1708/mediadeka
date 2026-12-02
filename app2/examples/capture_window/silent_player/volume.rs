use std::{fs, io, path::Path};

use gpui::{AnyWindowHandle, AsyncApp, Bounds, Pixels, point, px};
use serde_json::{Value, json};

use super::super::{
    render_image,
    studio::{
        control_feedback::{events, mouse_down, mouse_move, mouse_up, pixels},
        focus, focused, key, luminance, named,
    },
};
use super::{Scene, accessibility, ensure_hidden, node, node_label};

const VOLUME: &str = "player-volume";
const COMMANDS: [f64; 6] = [0.65, 0.60, 0.25, 0.72, 1.0, 0.85];

pub(super) fn verify(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    fs::create_dir_all(output)?;
    let id = named(VOLUME);
    focus(raw, &id, cx)?;
    let baseline = record(raw, scene, output, "keyboard-baseline", &[], cx)?;
    key(raw, "right", cx)?;
    let raised = record(raw, scene, output, "keyboard-raised", &COMMANDS[..1], cx)?;
    key(raw, "left", cx)?;
    let restored = record(raw, scene, output, "keyboard-restored", &COMMANDS[..2], cx)?;

    let bounds = baseline.bounds;
    let x = |fraction: f32| bounds.left() + bounds.size.width * fraction;
    let start = point(x(0.25), bounds.center().y);
    let moved = point(x(0.72), start.y);
    let outside = point(bounds.right() + px(12.), bounds.top() - px(25.));
    let release = point(x(0.85), outside.y);
    if bounds.contains(&outside) || outside.x >= px(scene.width) || outside.y <= px(0.) {
        return Err(io::Error::other("No safe pointer position outside volume track").into());
    }

    events(raw, [mouse_move(start, false), mouse_down(start)], cx)?;
    let held = record(raw, scene, output, "drag-held", &COMMANDS[..3], cx)?;
    events(raw, [mouse_move(moved, true)], cx)?;
    let dragged = record(raw, scene, output, "drag-moved", &COMMANDS[..4], cx)?;
    events(raw, [mouse_move(outside, true)], cx)?;
    let clamped = record(raw, scene, output, "drag-clamped", &COMMANDS[..5], cx)?;
    events(raw, [mouse_up(release)], cx)?;
    let released = record(raw, scene, output, "drag-released", &COMMANDS, cx)?;
    events(raw, [mouse_move(point(x(0.40), outside.y), false)], cx)?;
    let after = record(raw, scene, output, "after-release-move", &COMMANDS, cx)?;

    let samples = [
        ("keyboard-baseline", &baseline),
        ("keyboard-raised", &raised),
        ("keyboard-restored", &restored),
        ("drag-held", &held),
        ("drag-moved", &dragged),
        ("drag-clamped", &clamped),
        ("drag-released", &released),
        ("after-release-move", &after),
    ];
    let passed = samples.iter().all(|(_, sample)| sample.bounds == bounds)
        && [&baseline, &raised, &restored]
            .iter()
            .all(|sample| sample.focus.as_deref() == Some(id.as_str()))
        && baseline.empty.is_some()
        && held.empty.is_some()
        && samples.iter().all(|(_, sample)| {
            sample.filled.is_some_and(|rail| rail.min_luma > 0.55)
                && sample.empty.is_none_or(|rail| rail.max_luma < 0.25)
        })
        && raised.thumb_last_x > baseline.thumb_last_x
        && restored.thumb_last_x == baseline.thumb_last_x
        && held.thumb_last_x < restored.thumb_last_x
        && dragged.thumb_last_x > held.thumb_last_x
        && clamped.thumb_last_x > dragged.thumb_last_x
        && clamped.thumb_last_x + 2 >= clamped.thumb_roi[2]
        && released.thumb_last_x < clamped.thumb_last_x
        && released.thumb_last_x > dragged.thumb_last_x
        && after.thumb_last_x == released.thumb_last_x;
    fs::write(
        output.join("volume-feedback.json"),
        serde_json::to_vec_pretty(&json!({
            "passed": passed,
            "response": "synthetic-volume",
            "samples": samples.map(|(phase, frame)| frame.report(phase)),
        }))?,
    )?;
    if !passed {
        return Err(
            io::Error::other("Volume rail, thumb, bounds or keyboard focus did not match").into(),
        );
    }
    Ok(())
}

struct Frame {
    bounds: Bounds<Pixels>,
    thumb_roi: [u32; 4],
    thumb_last_x: u32,
    filled: Option<RailSample>,
    empty: Option<RailSample>,
    focus: Option<String>,
    aria_value: f64,
    volume: f64,
    commands: Vec<f64>,
    pause_attempts: u64,
}

impl Frame {
    fn report(&self, phase: &str) -> Value {
        json!({
            "phase": phase,
            "thumb_roi_px": self.thumb_roi,
            "thumb_last_x_px": self.thumb_last_x,
            "filled_rail": self.filled.map(RailSample::report),
            "empty_rail": self.empty.map(RailSample::report),
            "gpui_focus": self.focus,
            "aria_value": self.aria_value,
            "synthetic_volume": self.volume,
            "volume_commands": self.commands,
            "pause_attempts": self.pause_attempts,
        })
    }
}

fn record(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    phase: &str,
    expected: &[f64],
    cx: &mut AsyncApp,
) -> gpui::Result<Frame> {
    ensure_hidden(raw, cx)?;
    let image = render_image(raw, scene, cx)?;
    ensure_hidden(raw, cx)?;
    image.save(output.join(format!("{phase}.png")))?;
    let tree = accessibility(raw, &output.join(format!("{phase}-a11y.json")), cx)?;
    let probe = raw
        .update(cx, |root, _, cx| {
            mediadeka::silent_player_capture_probe(root, cx)
        })?
        .ok_or_else(|| io::Error::other("Missing silent player probe"))?;
    let slider = node(&tree, VOLUME)
        .map(|node| &node["aria"])
        .ok_or_else(|| io::Error::other("Missing volume slider"))?;
    let aria_value = slider["numeric_value"]
        .as_f64()
        .ok_or_else(|| io::Error::other("Missing numeric volume"))?;
    let target = expected.last().copied().unwrap_or(0.60);
    let near = |observed: f64, target: f64| (observed - target).abs() <= 0.0001;
    if slider["role"] != "Slider"
        || slider["min_numeric_value"].as_f64() != Some(0.)
        || slider["max_numeric_value"].as_f64() != Some(1.)
        || !near(aria_value, target)
        || !near(probe.volume, target)
        || probe.volume_commands.len() != expected.len()
        || !probe
            .volume_commands
            .iter()
            .zip(expected)
            .all(|(&actual, &expected)| near(actual, expected))
        || probe.pause_attempts != 0
        || node_label(&tree, "player-play") != Some("Воспроизвести")
        || node(&tree, "player-progress").and_then(|node| node["aria"]["numeric_value"].as_f64())
            != Some(90.)
    {
        return Err(io::Error::other(format!(
            "{phase}: expected volume {target}, commands {expected:?}; got aria {aria_value}, volume {}, commands {:?}, Pause attempts {}",
            probe.volume, probe.volume_commands, probe.pause_attempts
        )).into());
    }

    let bounds = probe.volume_bounds;
    if bounds.size.width < px(20.)
        || bounds.size.height < px(3.)
        || bounds.left() < px(0.)
        || bounds.top() < px(2.)
        || bounds.right() > px(image.width() as f32)
        || bounds.bottom() > px(image.height() as f32)
    {
        return Err(io::Error::other("Volume track bounds are outside the 96 DPI readback").into());
    }
    let y = f32::from(bounds.center().y).floor() as u32;
    let thumb_y = f32::from(bounds.top()).floor() as u32 - 1;
    let left = f32::from(bounds.left());
    let right = f32::from(bounds.right());
    let thumb_center = left + (right - left) * target as f32;
    let cap_clearance = 2.5;
    let thumb_clearance = 6.;
    let filled = rail_sample(
        &image,
        left + cap_clearance,
        thumb_center - thumb_clearance,
        y,
    );
    let empty = rail_sample(
        &image,
        thumb_center + thumb_clearance,
        right - cap_clearance,
        y,
    );
    let thumb_roi = [
        left.ceil() as u32,
        thumb_y,
        right.floor() as u32,
        thumb_y + 1,
    ];
    let thumb_last_x = pixels(&image, thumb_roi)
        .filter(|&(_, _, rgb)| luminance(rgb) > 0.45)
        .map(|(x, _, _)| x)
        .max()
        .ok_or_else(|| io::Error::other("No visible volume thumb above the rail"))?;
    Ok(Frame {
        bounds,
        thumb_roi,
        thumb_last_x,
        filled,
        empty,
        focus: focused(&tree).map(str::to_owned),
        aria_value,
        volume: probe.volume,
        commands: probe.volume_commands,
        pause_attempts: probe.pause_attempts,
    })
}

#[derive(Clone, Copy)]
struct RailSample {
    roi: [u32; 4],
    min_luma: f64,
    max_luma: f64,
}

impl RailSample {
    fn report(self) -> Value {
        json!({
            "roi_px": self.roi,
            "min_luminance": self.min_luma,
            "max_luminance": self.max_luma,
        })
    }
}

fn rail_sample(image: &image::RgbaImage, left: f32, right: f32, y: u32) -> Option<RailSample> {
    let left = left.ceil() as u32;
    let right = right.floor() as u32;
    if right.saturating_sub(left) < 2 {
        return None;
    }
    let roi = [left, y, right, y + 1];
    let (min_luma, max_luma) = pixels(image, roi)
        .map(|(_, _, rgb)| luminance(rgb))
        .fold((1.0_f64, 0.0_f64), |(min, max), value| {
            (min.min(value), max.max(value))
        });
    Some(RailSample {
        roi,
        min_luma,
        max_luma,
    })
}
