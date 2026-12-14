use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use chrono::NaiveDate;
use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use mediadeka::{CaptureLayout, MainView};
use serde_json::Value;

use super::{
    Scene, draw, fail,
    home::activate_control,
    login_ux::key,
    native_dpi_change,
    silent_player::ensure_hidden,
    sound::{accessibility, activate_accessibility, node, node_label},
    studio::fixture::write_wave,
};

const COMPACT: Scene = Scene {
    name: "localization-compact",
    width: 800.,
    height: 400.,
    dpi: 96,
    reduced: true,
};
const DESKTOP: Scene = Scene {
    name: "localization-desktop",
    width: 1920.,
    height: 1080.,
    ..COMPACT
};
const COMPACT_HIGH_DPI: Scene = Scene {
    name: "localization-compact-150",
    dpi: 144,
    ..COMPACT
};

pub(super) fn run(case: &OsStr, mut args: impl Iterator<Item = OsString>) -> gpui::Result<()> {
    let scene = match case.to_str() {
        Some("--localization") => COMPACT,
        Some("--localization-desktop") => DESKTOP,
        Some("--localization-150") => COMPACT_HIGH_DPI,
        _ => return Err(io::Error::other("Unknown localization capture layout").into()),
    };
    let output = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("Missing localization capture output directory"))?;
    fs::create_dir_all(&output)?;
    if let Some(stage) = args.next() {
        let playlist = args
            .next()
            .and_then(|id| id.into_string().ok())
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| io::Error::other("Missing capture playlist ID"))?;
        if args.next().is_some() || env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref() != Ok("1")
        {
            return Err(io::Error::other("Invalid localization capture child arguments").into());
        }
        let stage = match stage.to_str() {
            Some("ru") => Stage::Russian,
            Some("en") => Stage::English,
            Some("reopen-ru") => Stage::ReopenRussian,
            _ => return Err(io::Error::other("Unknown localization capture stage").into()),
        };
        return run_child(stage, scene, output, playlist);
    }

    let profile = tempfile::tempdir()?;
    let audio = profile.path().join("Localization fixture.wav");
    write_wave(&audio, 0., 45)?;
    let playlist = mediadeka::seed_playlist_capture(profile.path(), &[audio])?.to_string();
    let executable = env::current_exe()?;
    for stage in ["ru", "en", "reopen-ru"] {
        let status = Command::new(&executable)
            .arg(case)
            .arg(output.join(stage))
            .arg(stage)
            .arg(&playlist)
            .env("MEDIADEKA_PROFILE_DIR", profile.path())
            .env("MEDIADEKA_LOCALIZATION_CAPTURE", "1")
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "Localization capture {stage} exited with {status}"
            ))
            .into());
        }
    }
    println!("Localization capture passed: ru, en, reopen-ru");
    Ok(())
}

#[derive(Clone, Copy)]
enum Stage {
    Russian,
    English,
    ReopenRussian,
}

impl Stage {
    fn labels(self) -> Labels {
        match self {
            Self::Russian | Self::ReopenRussian => Labels {
                guest: "Гостевой вход",
                jellyfin_error: "Проверьте данные подключения и повторите попытку.",
                home: "Главная",
                for_you: "Для вас",
                library: "Медиатека",
                tracks: "Треки",
                library_sections: "Разделы медиатеки",
                library_count: "1 трек",
                date_format: "%d.%m.%Y",
                settings: "Настройки",
                play: "Слушать",
                pause: "Пауза",
                language: "Язык интерфейса",
                intensity: "Интенсивность в процентах",
            },
            Self::English => Labels {
                guest: "Continue as guest",
                jellyfin_error: "Check the connection details and try again.",
                home: "Home",
                for_you: "For you",
                library: "Library",
                tracks: "Tracks",
                library_sections: "Library sections",
                library_count: "1 track",
                date_format: "%m/%d/%Y",
                settings: "Settings",
                play: "Play",
                pause: "Pause",
                language: "Interface language",
                intensity: "Intensity in percent",
            },
        }
    }
}

struct Labels {
    guest: &'static str,
    jellyfin_error: &'static str,
    home: &'static str,
    for_you: &'static str,
    library: &'static str,
    tracks: &'static str,
    library_sections: &'static str,
    library_count: &'static str,
    date_format: &'static str,
    settings: &'static str,
    play: &'static str,
    pause: &'static str,
    language: &'static str,
    intensity: &'static str,
}

fn run_child(stage: Stage, scene: Scene, output: PathBuf, playlist: i64) -> gpui::Result<()> {
    mediadeka::application().run(move |cx| {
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
            let raw = AnyWindowHandle::from(window);
            let result = capture(stage, scene, window, &output, playlist, cx).await;
            if let Err(error) = result {
                fail(error);
            }
            let _ = raw.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

async fn capture(
    stage: Stage,
    scene: Scene,
    window: WindowHandle<MainView>,
    output: &Path,
    playlist: i64,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    let capture = Capture { raw, scene, output };
    let labels = stage.labels();
    let desktop = scene.width == DESKTOP.width;
    let library_link = if desktop {
        labels.tracks
    } else {
        labels.library
    };
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    cx.background_executor()
        .timer(Duration::from_millis(150))
        .await;
    activate_accessibility(raw, cx)?;
    window.update(cx, |view, window, cx| {
        view.reset_player_probe_focus_for_capture(window, cx);
    })?;
    capture
        .frame("welcome", cx, |tree| button(tree, "guest", labels.guest))
        .await?;
    if matches!(stage, Stage::ReopenRussian) {
        return Ok(());
    }

    activate_control(raw, "jellyfin", cx)?;
    capture
        .frame("jellyfin-form", cx, |tree| {
            node(tree, "jellyfin-submit").is_some()
        })
        .await?;
    activate_control(raw, "jellyfin-submit", cx)?;
    capture
        .frame("jellyfin-error", cx, |tree| {
            node(tree, "login-error").is_some_and(|error| {
                error["aria"]["role"] == "Alert" && error["aria"]["label"] == labels.jellyfin_error
            })
        })
        .await?;
    key(raw, "escape", cx)?;
    capture
        .frame("dismissed-error", cx, |tree| {
            node(tree, "login-error").is_none() && button(tree, "guest", labels.guest)
        })
        .await?;
    activate_control(raw, "guest", cx)?;
    capture
        .frame("guest", cx, |tree| {
            node(tree, "guest").is_none()
                && button(tree, "home-page", labels.home)
                && button(tree, "studio-library", library_link)
                && button(tree, "home-settings", labels.settings)
        })
        .await?;
    activate_control(raw, "home-page", cx)?;
    capture
        .frame("home", cx, |tree| {
            node_label(tree, "home-title") == Some(labels.home)
                && node_label(tree, "home-editorial-wave-title") == Some("Mediadeka Wave")
        })
        .await?;

    activate_control(raw, "studio-library", cx)?;
    capture
        .frame("library", cx, |tree| {
            let navigation = if desktop {
                node_label(tree, "studio-library-links") == Some(labels.library)
            } else {
                node_label(tree, "library-tabs") == Some(labels.library_sections)
            };
            let fixture_row = node_label(tree, "library-row-0").is_some_and(|label| {
                let mut fields = label.split(" · ");
                fields.any(|field| field == "Localization fixture")
                    && fields
                        .any(|field| NaiveDate::parse_from_str(field, labels.date_format).is_ok())
            });
            navigation
                && node_label(tree, "library-counts") == Some(labels.library_count)
                && fixture_row
                && node(tree, "studio-library")
                    .is_some_and(|library| library["aria"]["toggled"] == "True")
        })
        .await?;
    activate_control(raw, "home-playlists", cx)?;
    let card = format!("local-playlist-{playlist}");
    capture
        .frame("playlists", cx, |tree| node(tree, &card).is_some())
        .await?;
    activate_control(raw, &card, cx)?;
    capture
        .frame("playlist", cx, |tree| {
            button(tree, "playlist-play", labels.play)
        })
        .await?;
    activate_control(raw, "playlist-play", cx)?;
    capture
        .frame("playing", cx, |tree| {
            button(tree, "player-play", labels.pause)
                && node(tree, "player-progress").is_some_and(|progress| {
                    progress["aria"]["numeric_value"]
                        .as_f64()
                        .is_some_and(|position| position > 0.)
                })
        })
        .await?;
    let (_, index, transport, _) =
        window.update(cx, |view, _, cx| view.playlist_state_for_capture(cx))?;
    if index != Some(0) || transport != "playing" {
        return Err(io::Error::other(format!(
            "Unexpected fixture playback: {index:?}, {transport}"
        ))
        .into());
    }
    activate_control(raw, "home-page", cx)?;
    capture
        .frame("home-with-library", cx, |tree| {
            node_label(tree, "home-title") == Some(labels.home)
                && node(tree, "home-open-for-you").is_some()
        })
        .await?;
    activate_control(raw, "home-open-for-you", cx)?;
    capture
        .frame("home-for-you", cx, |tree| {
            node_label(tree, "home-title") == Some(labels.for_you)
                && node(tree, "home-personalization-toggle").is_some()
        })
        .await?;
    activate_control(raw, "home-settings", cx)?;
    capture
        .frame("settings", cx, |tree| {
            node_label(tree, "settings-title") == Some(labels.settings)
                && node(tree, "settings-backup-shortcut").is_some()
                && button(tree, "player-play", labels.pause)
        })
        .await?;
    super::settings::open_section(raw, "settings-appearance-shortcut", cx)?;
    activate_control(raw, "settings-show-advanced", cx)?;
    capture
        .frame("appearance", cx, |tree| {
            intensity_value(tree, labels.intensity).is_some()
        })
        .await?;
    let appearance = capture.snapshot(cx)?;
    let intensity = intensity_value(&appearance, labels.intensity)
        .ok_or_else(|| io::Error::other("Appearance intensity input is unavailable"))?;
    window.update(cx, |view, _, cx| {
        view.set_home_scroll_offset_for_capture(0., cx)
    })?;
    super::settings::open_section(raw, "settings-backup-shortcut", cx)?;
    let (current, choice, endonym, next) = match stage {
        Stage::Russian => (
            "settings-language-ru",
            "settings-language-en",
            "English",
            Stage::English,
        ),
        Stage::English => (
            "settings-language-en",
            "settings-language-ru",
            "Русский",
            Stage::Russian,
        ),
        Stage::ReopenRussian => unreachable!(),
    };
    capture
        .frame("language-choices", cx, |tree| {
            node_label(tree, "settings-language") == Some(labels.language)
                && button(tree, choice, endonym)
                && selected_language(tree, current)
        })
        .await?;
    activate_control(raw, choice, cx)?;
    capture
        .frame("language-changed", cx, |tree| {
            selected_language(tree, choice)
                && node(tree, "settings-language-error").is_none()
                && button(tree, "player-play", next.labels().pause)
        })
        .await?;
    super::settings::open_section(raw, "settings-appearance-shortcut", cx)?;
    activate_control(raw, "settings-show-advanced", cx)?;
    capture
        .frame("appearance-language-changed", cx, |tree| {
            intensity_value(tree, next.labels().intensity) == Some(intensity)
        })
        .await
}

struct Capture<'a> {
    raw: AnyWindowHandle,
    scene: Scene,
    output: &'a Path,
}

impl Capture<'_> {
    fn snapshot(&self, cx: &mut AsyncApp) -> gpui::Result<Value> {
        let tree = self
            .raw
            .update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json()
            })?
            .ok_or_else(|| io::Error::other("Missing GPUI accessibility tree"))?;
        Ok(serde_json::from_str(&tree)?)
    }

    async fn frame(
        &self,
        name: &str,
        cx: &mut AsyncApp,
        expected: impl Fn(&Value) -> bool,
    ) -> gpui::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let ready = expected(&self.snapshot(cx)?);
            if ready || Instant::now() >= deadline {
                ensure_hidden(self.raw, cx)?;
                draw(
                    self.raw,
                    self.scene,
                    Some(&self.output.join(format!("{name}.png"))),
                    cx,
                )?;
                accessibility(self.raw, &self.output.join(format!("{name}-a11y.json")), cx)?;
                return if ready {
                    Ok(())
                } else {
                    Err(io::Error::other(format!("Localized UI did not reach {name}")).into())
                };
            }
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
        }
    }
}

fn button(tree: &Value, id: &str, label: &str) -> bool {
    node(tree, id).is_some_and(|node| {
        node["aria"]["label"] == label
            && node["aria"]["on_action"]
                .as_array()
                .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
    })
}

fn selected_language(tree: &Value, id: &str) -> bool {
    node(tree, id).is_some_and(|node| {
        node["aria"]["role"] == "RadioButton" && node["aria"]["selected"] == true
    })
}

fn intensity_value(tree: &Value, label: &str) -> Option<u8> {
    let node = node(tree, "appearance-intensity-input")
        .filter(|node| node["aria"]["role"] == "TextInput" && node["aria"]["label"] == label)?;
    node["aria"]["value"].as_str()?.parse().ok()
}
