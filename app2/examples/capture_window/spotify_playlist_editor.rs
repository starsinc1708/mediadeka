use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::{AnyWindowHandle, AsyncApp, Bounds, Pixels, WindowHandle};
use mediadeka::{CaptureLayout, MainView};
use serde_json::{Value, json};

use super::{
    Scene, draw, fail,
    home::activate_control,
    native_dpi_change,
    sound::{accessibility, activate_accessibility, node},
};

const COMPACT: Scene = Scene {
    name: "800x400",
    width: 800.,
    height: 400.,
    dpi: 96,
    reduced: true,
};
const SCENES: [Scene; 2] = [
    COMPACT,
    Scene {
        name: "800x400-150pct",
        dpi: 144,
        ..COMPACT
    },
];

pub(super) fn run(mut args: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let output = args.next().map(PathBuf::from).ok_or_else(usage)?;
    let locale = args.next().map_or_else(
        || Ok(String::from("ru")),
        |locale| locale.into_string().map_err(|_| usage()),
    )?;
    if args.next().is_some() {
        return Err(usage().into());
    }
    let (title, description) = match locale.as_str() {
        "ru" => (
            "Длинная подборка для ночных поездок, ранних прогулок и спокойной работы дома",
            "Любимые записи для дороги и тихих вечеров. Собраны вместе, чтобы быстро вернуться к подборке после длинного рабочего дня.",
        ),
        "en" => (
            "A long playlist for late night drives, early walks and quiet afternoons working at home",
            "Favorite recordings for long journeys and quiet evenings. Kept together so the playlist is easy to find after a busy workday.",
        ),
        _ => return Err(usage().into()),
    };
    let profile = tempfile::tempdir()?;
    MainView::seed_spotify_playlist_editor_for_capture(profile.path(), &locale)?;
    unsafe {
        env::set_var("MEDIADEKA_PROFILE_DIR", profile.path());
        env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        env::set_var("HTTP_PROXY", "http://127.0.0.1:9");
    }
    mediadeka::application().run(move |cx| {
        let view = mediadeka::open_capture_window(
            cx,
            CaptureLayout {
                width: SCENES[0].width,
                height: SCENES[0].height,
                reduced_motion: true,
            },
        )
        .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            let run: gpui::Result<()> = async {
                let raw = AnyWindowHandle::from(view);
                activate_accessibility(raw, cx)?;
                view.update(cx, |view, window, cx| {
                    view.open_spotify_playlist_editor_for_capture(
                        profile.path().to_owned(),
                        title,
                        description,
                        window,
                        cx,
                    )
                })?
                .await?;
                for scene in SCENES {
                    capture(
                        view,
                        raw,
                        scene,
                        &output.join(scene.name),
                        title,
                        description,
                        cx,
                    )
                    .await?;
                }
                activate_control(raw, "spotify-playlist-cancel", cx)?;
                let last = SCENES[1];
                draw(raw, last, None, cx)?;
                let dismissed =
                    accessibility(raw, &output.join(last.name).join("cancelled-a11y.json"), cx)?;
                if node(&dismissed, "spotify-playlist-confirm").is_some() {
                    return Err(io::Error::other(
                        "Spotify editor remained open after keyboard cancellation",
                    )
                    .into());
                }
                raw.update(cx, |_, window, _| window.remove_window())?;
                Ok(())
            }
            .await;
            if let Err(error) = run {
                fail(error);
            }
        })
        .detach();
    });
    Ok(())
}

fn usage() -> io::Error {
    io::Error::other("--spotify-playlist-editor <output directory> [ru|en]")
}

async fn capture(
    view: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    title: &str,
    description: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    fs::create_dir_all(output)?;
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    draw(raw, scene, Some(&output.join("create.png")), cx)?;
    let tree = accessibility(raw, &output.join("create-a11y.json"), cx)?;
    let (bounds, player, gpu) = view.update(cx, |view, window, cx| {
        (
            view.spotify_playlist_editor_geometry_for_capture(window),
            view.player_layout_for_capture(cx).0,
            window.gpu_specs().map(|spec| format!("{spec:?}")),
        )
    })?;
    let [panel, controls] =
        bounds.ok_or_else(|| io::Error::other("Missing Spotify editor layout"))?;
    fs::write(
        output.join("create-geometry.json"),
        serde_json::to_string_pretty(&json!({
            "viewport_dip": [scene.width, scene.height],
            "dpi": scene.dpi,
            "gpu": gpu,
            "editor": geometry(panel),
            "actions": geometry(controls),
            "player": geometry(player),
        }))?,
    )?;
    if !fits(panel, scene)
        || !fits(controls, scene)
        || panel.bottom().max(controls.bottom()) > player.top()
    {
        return Err(io::Error::other(format!(
            "Spotify editor or actions outside the workspace: {panel:?}, {controls:?}, player {player:?}"
        ))
        .into());
    }
    if !node(&tree, "spotify-playlist-name").is_some_and(|node| node["aria"]["value"] == title)
        || !node(&tree, "spotify-playlist-description").is_some_and(|node| {
            node["aria"]["role"] == "MultilineTextInput" && node["aria"]["value"] == description
        })
        || !["spotify-playlist-confirm", "spotify-playlist-cancel"]
            .into_iter()
            .all(|id| node(&tree, id).is_some())
    {
        return Err(io::Error::other(
            "Spotify editor controls or test title missing from the accessibility tree",
        )
        .into());
    }
    Ok(())
}

fn geometry(bounds: Bounds<Pixels>) -> Value {
    json!({
        "left": f32::from(bounds.left()),
        "top": f32::from(bounds.top()),
        "width": f32::from(bounds.size.width),
        "height": f32::from(bounds.size.height),
    })
}

fn fits(bounds: Bounds<Pixels>, scene: Scene) -> bool {
    f32::from(bounds.left()) >= 0.
        && f32::from(bounds.top()) >= 0.
        && f32::from(bounds.right()) <= scene.width
        && f32::from(bounds.bottom()) <= scene.height
        && f32::from(bounds.size.width) > 0.
        && f32::from(bounds.size.height) > 0.
}
