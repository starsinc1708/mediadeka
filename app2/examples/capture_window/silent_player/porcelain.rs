use std::{fs, io, path::Path, time::Duration};

use gpui::{AnyWindowHandle, AsyncApp, Bounds, Pixels, point, px};
use serde_json::{Value, json};

use super::super::{
    render_image,
    studio::{
        control_feedback::{events, mouse_down, mouse_move, mouse_up, pixels},
        focus, focused, key, luminance, named, snapshot,
    },
};
use super::{Scene, accessibility, ensure_hidden, node, node_label};

const PLAY: &str = "player-play";

pub(super) async fn verify(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    fs::create_dir_all(output)?;
    let outside = point(px(16.), px(16.));
    events(raw, [mouse_move(outside, false)], cx)?;
    let rest = record(raw, scene, output, "rest", cx)?;
    let target = rest.bounds.center();
    if rest.bounds.contains(&outside) {
        return Err(io::Error::other("Outside pointer is inside the play button").into());
    }

    events(raw, [mouse_move(target, false)], cx)?;
    settle(cx).await;
    let hover = record(raw, scene, output, "hover", cx)?;
    events(raw, [mouse_down(target)], cx)?;
    settle(cx).await;
    let pressed = record(raw, scene, output, "pressed", cx)?;
    events(raw, [mouse_move(outside, true), mouse_up(outside)], cx)?;
    settle(cx).await;
    let cancelled = record(raw, scene, output, "release-outside", cx)?;

    let play_id = named(PLAY);
    if focused(&snapshot(raw, cx)?) == Some(play_id.as_str()) {
        key(raw, "tab", cx)?;
    }
    let before_focus = record(raw, scene, output, "before-keyboard-focus", cx)?;
    if before_focus.focus.as_deref() == Some(play_id.as_str()) {
        return Err(io::Error::other("Play was already focused before keyboard navigation").into());
    }
    focus(raw, &play_id, cx)?;
    let keyboard = record(raw, scene, output, "keyboard-focus", cx)?;

    let samples = [
        ("rest", &rest),
        ("hover", &hover),
        ("pressed", &pressed),
        ("release-outside", &cancelled),
        ("before-keyboard-focus", &before_focus),
        ("keyboard-focus", &keyboard),
    ];
    let fixed_bounds = samples
        .iter()
        .all(|(_, sample)| sample.bounds == rest.bounds);
    let focus_edge_pixels = before_focus
        .edge
        .iter()
        .zip(&keyboard.edge)
        .filter(|(before, after)| before != after)
        .count();
    let passed = fixed_bounds
        && hover.luma() > rest.luma() + 0.005
        && pressed.luma() < rest.luma() - 0.005
        && cancelled.fill == rest.fill
        && before_focus.fill == rest.fill
        && keyboard.fill == rest.fill
        && keyboard.focus.as_deref() == Some(play_id.as_str())
        && focus_edge_pixels >= 4;
    fs::write(
        output.join("control-feedback.json"),
        serde_json::to_vec_pretty(&json!({
            "passed": passed,
            "fixed_bounds": fixed_bounds,
            "focus_edge_pixels_changed": focus_edge_pixels,
            "samples": samples.map(|(phase, frame)| frame.report(phase)),
        }))?,
    )?;
    if !passed {
        return Err(io::Error::other(
            "Porcelain tone, cancellation or keyboard focus did not match",
        )
        .into());
    }
    Ok(())
}

async fn settle(cx: &AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(180))
        .await;
}

struct Frame {
    bounds: Bounds<Pixels>,
    fill_region: [u32; 4],
    edge_region: [u32; 4],
    fill: Vec<[u8; 3]>,
    edge: Vec<[u8; 3]>,
    focus: Option<String>,
    pause_attempts: u64,
}

impl Frame {
    fn luma(&self) -> f64 {
        self.fill.iter().copied().map(luminance).sum::<f64>() / self.fill.len() as f64
    }

    fn report(&self, phase: &str) -> Value {
        let bounds_dip = [
            self.bounds.left(),
            self.bounds.top(),
            self.bounds.right(),
            self.bounds.bottom(),
        ]
        .map(f32::from);
        json!({
            "phase": phase,
            "bounds_dip": bounds_dip,
            "fill_region_px": self.fill_region,
            "focus_edge_region_px": self.edge_region,
            "fill_luminance": self.luma(),
            "gpui_focus": self.focus,
            "pause_attempts": self.pause_attempts,
        })
    }
}

fn record(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    phase: &str,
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
    let bounds = probe.play_bounds;
    let pause_attempts = probe.pause_attempts;
    let available = node(&tree, PLAY).is_some_and(|button| {
        button["aria"]["role"] == "Button"
            && button["aria"]["on_action"]
                .as_array()
                .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
    });
    if !available
        || node_label(&tree, PLAY) != Some("Воспроизвести")
        || node(&tree, "player-progress")
            .and_then(|slider| slider["aria"]["numeric_value"].as_f64())
            != Some(90.)
        || pause_attempts != 0
    {
        return Err(io::Error::other(format!(
            "{phase}: paused fixture changed, {pause_attempts} Pause attempts"
        ))
        .into());
    }
    if bounds.size.width < px(20.)
        || bounds.size.height < px(20.)
        || bounds.left() < px(0.)
        || bounds.top() < px(0.)
        || bounds.right() > px(image.width() as f32)
        || bounds.bottom() > px(image.height() as f32)
    {
        return Err(io::Error::other("Play bounds are outside the 96 DPI readback").into());
    }
    let x = |fraction: f32| f32::from(bounds.left() + bounds.size.width * fraction).round() as u32;
    let y = |fraction: f32| f32::from(bounds.top() + bounds.size.height * fraction).round() as u32;
    let fill_region = [x(0.20), y(0.42), x(0.28), y(0.58)];
    let edge_region = [x(0.40), y(0.), x(0.60), y(0.09)];
    let fill = pixels(&image, fill_region).map(|(_, _, rgb)| rgb).collect();
    let edge = pixels(&image, edge_region).map(|(_, _, rgb)| rgb).collect();
    Ok(Frame {
        bounds,
        fill_region,
        edge_region,
        fill,
        edge,
        focus: focused(&tree).map(str::to_owned),
        pause_attempts,
    })
}
