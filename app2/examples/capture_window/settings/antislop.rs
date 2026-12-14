use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp};
use mediadeka::{CaptureLayout, MainView};
use serde_json::Value;

use super::{
    POLL, SETTINGS_SCENES, accessibility, activate_accessibility, activate_control, draw, fail,
    node, require_node, require_switch,
};

const REOPEN_PROFILE: &str = "MEDIADEKA_ANTISLOP_CAPTURE_PROFILE";
const ENABLED: &str = "settings-antislop-enabled";
const EXCLUSIONS: &str = "settings-antislop-exclusions";
const RESTORE: &str = "settings-antislop-restore-2417";

pub(crate) fn run(output: PathBuf) -> gpui::Result<()> {
    fs::create_dir_all(&output)?;
    if let Some(profile) = env::var_os(REOPEN_PROFILE).map(PathBuf::from) {
        unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", &profile) };
        run_window(output, true);
        return MainView::verify_antislop_restore_for_capture(&profile);
    }

    let profile = tempfile::tempdir()?;
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    run_window(output.clone(), false);
    MainView::seed_antislop_for_capture(profile.path())?;
    let reopened = output.join("reopened");
    fs::create_dir_all(&reopened)?;
    let result = Command::new(env::current_exe()?)
        .arg("--antislop-settings")
        .arg(&reopened)
        .env(REOPEN_PROFILE, profile.path())
        .output()?;
    fs::write(reopened.join("stdout.txt"), &result.stdout)?;
    fs::write(reopened.join("stderr.txt"), &result.stderr)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "Antislop restart verification failed: {}",
            String::from_utf8_lossy(&result.stderr),
        ))
        .into());
    }
    Ok(())
}

fn run_window(output: PathBuf, reopened: bool) {
    mediadeka::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                if let Err(error) = exercise(&output, reopened, cx).await {
                    fail(error);
                }
            })
            .detach();
        });
}

async fn exercise(output: &Path, reopened: bool, cx: &mut AsyncApp) -> gpui::Result<()> {
    let scene = SETTINGS_SCENES[usize::from(reopened)];
    let window = cx.update(|cx| {
        mediadeka::open_capture_window(
            cx,
            CaptureLayout {
                width: scene.width,
                height: scene.height,
                reduced_motion: scene.reduced,
            },
        )
    })?;
    let raw = AnyWindowHandle::from(window);
    raw.update(cx, |_, window, _| super::native_dpi_change(window, scene))??
        .apply();
    window.update(cx, |view, window, cx| {
        view.start_local_guest_for_capture(window, cx);
        view.show_settings_for_capture(window, cx);
    })?;
    activate_accessibility(raw, cx)?;
    draw(raw, scene, None, cx)?;
    super::open_section(raw, "settings-library-shortcut", cx)?;
    let frame = |name| output.join(format!("{name}-a11y.json"));
    let tree = wait_for(raw, &frame("initial"), cx, |tree| {
        require_switch(tree, ENABLED, reopened).is_ok()
    })
    .await?;
    if require_node(&tree, ENABLED)?["aria"]["label"] != "Антислоп" {
        return Err(io::Error::other("Missing the Russian Antislop switch name").into());
    }
    draw(raw, scene, Some(&output.join("initial.png")), cx)?;

    if reopened {
        activate_control(raw, EXCLUSIONS, cx)?;
        wait_for(raw, &frame("excluded"), cx, |tree| {
            node(tree, EXCLUSIONS).is_some_and(|control| control["aria"]["expanded"] == true)
                && node(tree, RESTORE).is_some_and(|row| {
                    row["aria"]["label"] == "Восстановить трек «Signal Garden» · Fixture Artist"
                })
        })
        .await?;
        draw(raw, scene, Some(&output.join("excluded.png")), cx)?;

        activate_control(raw, RESTORE, cx)?;
        wait_for(raw, &frame("restored"), cx, |tree| {
            node(tree, RESTORE).is_none()
                && node(tree, "settings-antislop-restored").is_some()
                && node(tree, "settings-antislop-empty").is_some()
                && tree["gpui_focus"].as_str().is_some_and(|focused| {
                    tree["nodes"][focused]["element_id"] == format!("Name({EXCLUSIONS:?})")
                })
        })
        .await?;
        draw(raw, scene, Some(&output.join("restored.png")), cx)?;
        super::open_section(raw, "settings-backup-shortcut", cx)?;
        activate_control(raw, "settings-language-en", cx)?;
        super::open_section(raw, "settings-library-shortcut", cx)?;
        wait_for(raw, &frame("english"), cx, |tree| {
            node(tree, ENABLED).is_some_and(|control| {
                control["aria"]["label"] == "Antislop"
                    && control["aria"]["description"]
                        .as_str()
                        .is_some_and(|description| {
                            description.contains("upcoming automatic queue entries")
                        })
            })
        })
        .await?;
        activate_control(raw, ENABLED, cx)?;
        wait_for(raw, &frame("disabled"), cx, |tree| {
            require_switch(tree, ENABLED, false).is_ok()
        })
        .await?;
        draw(raw, scene, Some(&output.join("disabled.png")), cx)?;
    } else {
        activate_control(raw, ENABLED, cx)?;
        wait_for(raw, &frame("enabled"), cx, |tree| {
            require_switch(tree, ENABLED, true).is_ok()
        })
        .await?;
        draw(raw, scene, Some(&output.join("enabled.png")), cx)?;
    }

    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn wait_for(
    raw: AnyWindowHandle,
    path: &Path,
    cx: &mut AsyncApp,
    condition: impl Fn(&Value) -> bool,
) -> gpui::Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let tree = accessibility(raw, path, cx)?;
        if condition(&tree) {
            return Ok(tree);
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("Missing Antislop state in {}", path.display())).into(),
            );
        }
        cx.background_executor().timer(POLL).await;
    }
}
