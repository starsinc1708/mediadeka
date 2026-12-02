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
        && raised.fill_last_x > baseline.fill_last_x
        && restored.fill_last_x == baseline.fill_last_x
        && held.fill_last_x < restored.fill_last_x
        && dragged.fill_last_x > held.fill_last_x
        && clamped.fill_last_x > dragged.fill_last_x
        && clamped.fill_last_x + 2 >= clamped.roi[2]
        && released.fill_last_x < clamped.fill_last_x
        && released.fill_last_x > dragged.fill_last_x
        && after.fill_last_x == released.fill_last_x;
    fs::write(
        output.join("volume-feedback.json"),
        serde_json::to_vec_pretty(&json!({
            "passed": passed,
            "response": "synthetic-volume",
            "samples": samples.map(|(phase, frame)| frame.report(phase)),
        }))?,
    )?;
    if !passed {
        return Err(io::Error::other("Volume fill, bounds or keyboard focus did not match").into());
    }
    Ok(())
}

struct Frame {
    bounds: Bounds<Pixels>,
    roi: [u32; 4],
    fill_last_x: u32,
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
            "rail_roi_px": self.roi,
            "fill_last_x_px": self.fill_last_x,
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
        || bounds.top() < px(0.)
        || bounds.right() > px(image.width() as f32)
        || bounds.bottom() > px(image.height() as f32)
    {
        return Err(io::Error::other("Volume track bounds are outside the 96 DPI readback").into());
    }
    let y = f32::from(bounds.center().y).floor() as u32;
    let roi = [
        f32::from(bounds.left()).ceil() as u32,
        y,
        f32::from(bounds.right()).floor() as u32,
        y + 1,
    ];
    let fill_last_x = pixels(&image, roi)
        .filter(|&(_, _, rgb)| luminance(rgb) > 0.45)
        .map(|(x, _, _)| x)
        .max()
        .ok_or_else(|| io::Error::other("Volume track had no visible fill"))?;
    Ok(Frame {
        bounds,
        roi,
        fill_last_x,
        focus: focused(&tree).map(str::to_owned),
        aria_value,
        volume: probe.volume,
        commands: probe.volume_commands,
        pause_attempts: probe.pause_attempts,
    })
}
