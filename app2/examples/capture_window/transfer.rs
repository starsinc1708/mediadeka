use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::{CaptureLayout, MainView};
use serde_json::Value;

use super::{
    Scene, draw, fail,
    home::activate_control,
    login_ux::key,
    native_dpi_change,
    sound::{accessibility, activate_accessibility, node},
};

const CANDIDATE: &str = "transfer-candidate-1-0";
const REVIEW: &str = "transfer-confirm-step";
const APPLY: &str = "transfer-apply";
const PARTIAL: &str = "transfer-report-partial";
const RESUME: &str = "transfer-resume";

pub(super) fn run(output: PathBuf, high_dpi: bool) -> gpui::Result<()> {
    fs::create_dir_all(&output)?;
    let profile = tempfile::tempdir()?;
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    let wide = env::var_os("MEDIADEKA_TRANSFER_WIDE").is_some();
    let scene = Scene {
        name: if high_dpi { "transfer-150" } else { "transfer" },
        width: if wide { 1280. } else { 800. },
        height: if wide { 800. } else { 400. },
        dpi: if high_dpi { 144 } else { 96 },
        reduced: true,
    };
    mediadeka::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            let window = mediadeka::open_capture_window_for_native_resize(
                cx,
                CaptureLayout {
                    width: scene.width,
                    height: scene.height,
                    reduced_motion: scene.reduced,
                },
            )
            .unwrap_or_else(|error| fail(error));
            cx.spawn(async move |cx| {
                if let Err(error) = exercise(window, scene, &output, cx).await {
                    fail(error);
                }
            })
            .detach();
        });
    Ok(())
}

async fn exercise(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    window.update(cx, |view, window, cx| {
        view.start_local_guest_for_capture(window, cx);
        view.open_transfer_fixture_for_capture(window, cx);
    })?;
    activate_accessibility(raw, cx)?;
    let capture = Capture { raw, scene, output };
    capture
        .wait("preview", cx, |tree| {
            node(tree, "transfer-unresolved").is_some()
                && node(tree, REVIEW).is_some_and(|control| !can_activate(control))
                && node(tree, CANDIDATE)
                    .is_some_and(|control| control["aria"]["role"] == "RadioButton")
                && node(tree, APPLY).is_none()
                && node(tree, PARTIAL).is_none()
        })
        .await?;

    activate_control(raw, CANDIDATE, cx)?;
    capture
        .wait("next-match", cx, |tree| {
            node(tree, "transfer-candidate-4-0").is_some()
                && focused(tree, "transfer-review-source-list")
        })
        .await?;
    key(raw, "end", cx)?;
    capture
        .wait("list-end", cx, |tree| {
            node(tree, "transfer-candidate-2034-0").is_some()
                && node(tree, "transfer-match-1").is_none()
        })
        .await?;
    key(raw, "home", cx)?;
    capture
        .wait("list-home", cx, |tree| {
            node(tree, CANDIDATE).is_some() && selected(tree)
        })
        .await?;
    key(raw, "down", cx)?;
    capture
        .wait("list-down", cx, |tree| {
            node(tree, "transfer-candidate-4-0").is_some()
        })
        .await?;
    activate_control(raw, "transfer-candidate-4-0", cx)?;
    key(raw, "home", cx)?;
    capture
        .wait("choice", cx, |tree| {
            selected(tree)
                && focused(tree, "transfer-review-source-list")
                && node(tree, REVIEW).is_some_and(can_activate)
        })
        .await?;
    activate_control(raw, REVIEW, cx)?;
    capture
        .wait("confirmation", cx, |tree| {
            node(tree, APPLY).is_some_and(can_activate)
                && focused(tree, "transfer-step")
                && node(tree, PARTIAL).is_none()
        })
        .await?;

    key(raw, "escape", cx)?;
    capture
        .wait("confirmation-back", cx, |tree| {
            selected(tree) && focused(tree, "transfer-step") && node(tree, APPLY).is_none()
        })
        .await?;

    activate_control(raw, REVIEW, cx)?;
    capture
        .wait("confirmation-second", cx, |tree| {
            node(tree, APPLY).is_some_and(can_activate)
        })
        .await?;
    activate_control(raw, APPLY, cx)?;
    capture
        .wait("partial", cx, |tree| {
            node(tree, PARTIAL).is_some_and(|report| report["aria"]["role"] == "Status")
                && node(tree, "transfer-item-error-0")
                    .is_some_and(|error| error["aria"]["role"] == "Alert")
                && node(tree, "transfer-report-complete").is_none()
                && node(tree, RESUME).is_some()
        })
        .await?;

    activate_control(raw, RESUME, cx)?;
    capture
        .wait("retry-progress", cx, |tree| {
            node(tree, "transfer-progress").is_some_and(|progress| {
                progress["aria"]["label"]
                    .as_str()
                    .is_some_and(|label| label.ends_with(" \u{438}\u{437} 4"))
            })
        })
        .await?;
    activate_control(raw, "home-settings", cx)?;
    capture
        .wait("running-away", cx, |tree| {
            node(tree, "transfer-step").is_none()
        })
        .await?;
    activate_control(raw, "workspace-transfer", cx)?;
    capture
        .wait("running-return", cx, |tree| {
            node(tree, "transfer-progress").is_some()
        })
        .await?;
    activate_control(raw, "transfer-cancel", cx)?;
    capture
        .wait("cancelled", cx, |tree| {
            node(tree, "transfer-paused").is_some()
                && node(tree, "transfer-progress").is_none()
                && node(tree, RESUME).is_some()
                && node(tree, APPLY).is_none()
                && node(tree, PARTIAL).is_none()
        })
        .await?;

    activate_control(raw, RESUME, cx)?;
    capture
        .wait("retry-preview", cx, |tree| {
            node(tree, CANDIDATE).is_some()
                && node(tree, PARTIAL).is_none()
                && focused(tree, "transfer-step")
                && node(tree, APPLY).is_none()
        })
        .await?;

    key(raw, "escape", cx)?;
    capture
        .wait("retry-back", cx, |tree| {
            node(tree, "transfer-preview").is_some()
                && node(tree, CANDIDATE).is_none()
                && focused(tree, "transfer-step")
        })
        .await?;
    activate_control(raw, "transfer-load-playlists", cx)?;
    capture
        .wait("playlists", cx, |tree| {
            node(tree, "transfer-select-all").is_some()
        })
        .await?;
    activate_control(raw, "transfer-tab-sync", cx)?;
    capture
        .wait("sync", cx, |tree| node(tree, "transfer-sync").is_some())
        .await?;
    activate_control(raw, "transfer-tab-history", cx)?;
    capture
        .wait("history", cx, |tree| {
            node(tree, "transfer-progress").is_none()
                && node(tree, "transfer-history-retry-0").is_some()
        })
        .await?;
    activate_control(raw, "home-settings", cx)?;
    capture
        .wait("away", cx, |tree| node(tree, "transfer-step").is_none())
        .await?;
    activate_control(raw, "workspace-transfer", cx)?;
    capture
        .wait("return", cx, |tree| {
            node(tree, "transfer-tab-history").is_some() && node(tree, "transfer-sync").is_none()
        })
        .await?;
    raw.update(cx, |_, window, _| window.remove_window())?;
    println!("Transfer fixture passed at {}%", scene.dpi * 100 / 96);
    Ok(())
}

struct Capture<'a> {
    raw: AnyWindowHandle,
    scene: Scene,
    output: &'a Path,
}

impl Capture<'_> {
    async fn wait(
        &self,
        stage: &str,
        cx: &mut AsyncApp,
        condition: impl Fn(&Value) -> bool,
    ) -> gpui::Result<()> {
        let path = self.output.join(format!("{stage}-a11y.json"));
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            self.raw
                .update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
            let tree = accessibility(self.raw, &path, cx)?;
            if condition(&tree) {
                return draw(
                    self.raw,
                    self.scene,
                    Some(&self.output.join(format!("{stage}.png"))),
                    cx,
                );
            }
            if Instant::now() >= deadline {
                return Err(
                    io::Error::other(format!("Transfer fixture did not reach {stage}")).into(),
                );
            }
            cx.background_executor()
                .timer(Duration::from_millis(32))
                .await;
        }
    }
}

fn can_activate(control: &Value) -> bool {
    control["aria"]["on_action"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
}

fn selected(tree: &Value) -> bool {
    node(tree, CANDIDATE).is_some_and(|control| control["aria"]["toggled"] == "True")
}

fn focused(tree: &Value, id: &str) -> bool {
    tree["gpui_focus"]
        .as_str()
        .is_some_and(|focus| tree["nodes"][focus]["element_id"] == format!("Name({id:?})"))
}
