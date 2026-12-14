use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::MainView;

use super::{
    Scene, activate, activate_accessibility, fail, frame, layout, native_dpi_change, node_label,
    require_absent, require_label, snapshot, wait, wait_node,
};

const SCENE: Scene = Scene {
    name: "downloads-preview",
    width: 800.,
    height: 400.,
    dpi: 96,
    reduced: true,
};

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let output = args
        .next()
        .map(PathBuf::from)
        .filter(|_| args.next().is_none())
        .ok_or_else(|| io::Error::other("--downloads-preview <каталог кадров>"))?;
    let runner = PathBuf::from(
        env::var_os("RUNNER_TEMP")
            .ok_or_else(|| io::Error::other("Expected an isolated Windows runner."))?,
    )
    .canonicalize()?;
    let name = fs::read_to_string(runner.join("mediadeka-downloads-preview.txt"))?;
    if !name.starts_with("mediadeka-preview-owned-")
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err(io::Error::other("Invalid preview fixture reference.").into());
    }
    let profile = runner.join(name).canonicalize()?;
    if profile.parent() != Some(runner.as_path()) {
        return Err(io::Error::other(
            "Expected an authored fixture inside the runner temp directory.",
        )
        .into());
    }
    let (id, title): (i64, String) =
        serde_json::from_slice(&fs::read(profile.join("preview-imported-job.json"))?)?;
    fs::create_dir_all(&output)?;
    unsafe {
        env::set_var("MEDIADEKA_PROFILE_DIR", &profile);
        env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        env::set_var("HTTP_PROXY", "http://127.0.0.1:9");
    }
    mediadeka::application().run(move |cx| {
        let view = mediadeka::open_capture_window(cx, layout(SCENE)).unwrap_or_else(|e| fail(e));
        cx.spawn(async move |cx| {
            capture(view, &output, id, &title, cx)
                .await
                .unwrap_or_else(|e| fail(e));
            let _ = view.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

async fn capture(
    view: WindowHandle<MainView>,
    output: &Path,
    id: i64,
    title: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(view);
    raw.update(cx, |_, window, _| native_dpi_change(window, SCENE))??
        .apply();
    activate_accessibility(raw, cx)?;
    view.update(cx, |view, window, cx| {
        view.start_home_for_capture(false, window, cx)
    })?;
    wait(cx, |cx| {
        view.update(cx, |view, _, _| view.home_status_for_capture().is_some())
    })
    .await?;
    wait_node(raw, "home-page", cx).await?;
    activate(raw, "home-page", cx)?;
    wait_node(raw, "home-settings", cx).await?;
    activate(raw, "home-settings", cx)?;
    crate::settings::open_section(raw, "settings-downloads-shortcut", cx)?;
    let status = format!("acq-download-{id}");
    let play = format!("acq-play-{id}");
    wait(cx, |cx| {
        Ok(node_label(&snapshot(raw, cx)?, &status) == Some("В медиатеке"))
    })
    .await?;
    view.update(cx, |view, _, cx| {
        view.reveal_sound_downloads_for_capture(cx);
        let after = -view.home_scroll_offset_for_capture();
        let height = f32::from(view.home_scroll_bounds_for_capture().size.height);
        view.set_home_scroll_offset_for_capture(after - height + 40., cx);
    })?;
    let tree = frame(raw, SCENE, output, "downloads-imported", cx)?;
    require_label(&tree, &status, "В медиатеке")?;
    require_label(&tree, &play, &format!("Слушать с диска: {title}"))?;
    require_absent(&tree, "acq-download-state")?;
    Ok(())
}
