#[path = "settings/antislop.rs"]
mod antislop;
#[path = "settings/backup.rs"]
mod backup;
#[path = "settings/eq.rs"]
mod eq;

pub(super) use antislop::run as run_antislop;
pub(super) use backup::run as run_backup;
pub(super) use eq::run as run_equalizer;

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::{
    AnyWindowHandle, AsyncApp, InputEvent as _, KeyUpEvent, Keystroke, MouseButton, WindowHandle,
};
use mediadeka::{
    CaptureLayout, MainView, PatternId, PatternSelection, VisualFlags, providers::ProviderId,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    Scene, draw, fail,
    home::{activate_control, click, focus_control},
    login_ux::{check_invalid_youtube, submit_invalid_youtube},
    native_dpi_change,
    silent_player::ensure_hidden,
    sound::{accessibility, activate_accessibility, node},
};

const SETTINGS_SCENES: [Scene; 3] = [
    Scene {
        name: "wide",
        width: 1920.,
        height: 1080.,
        dpi: 96,
        reduced: true,
    },
    Scene {
        name: "minimum",
        width: 800.,
        height: 400.,
        dpi: 96,
        reduced: true,
    },
    Scene {
        name: "minimum-150",
        width: 800.,
        height: 400.,
        dpi: 144,
        reduced: true,
    },
];
const HOME_TIMEOUT: Duration = Duration::from_secs(32);
const POLL: Duration = Duration::from_millis(40);
const DISCORD: &str = "settings-discord-enabled";
const DISCORD_BUILT_IN_ID: &str = "1578340186385940491";
const LASTFM: &str = "settings-lastfm-enabled";
const LISTENBRAINZ: &str = "settings-listenbrainz-enabled";
const LISTENBRAINZ_GET_TOKEN: &str = "settings-listenbrainz-get-token";
const LYRICS_PROFILE: &str = "MEDIADEKA_SETTINGS_LYRICS_REOPEN_PROFILE";
const LYRICS_FONTS: [&str; 3] = ["default", "system-sans", "serif"];
const LYRICS_SIZES: [&str; 3] = ["small", "standard", "large"];
const UNCENSORED_PROFILE: &str = "MEDIADEKA_SETTINGS_UNCENSORED_REOPEN_PROFILE";
const UNCENSORED_SWITCH: &str = "settings-prefer-uncensored";
const SAVE_FAILED: &str = "settings-save-failed";
const SAVE_RETRY: &str = "settings-save-retry";
const SAVE_SAVED: &str = "settings-save-saved";
const SAVE_SAVING: &str = "settings-save-saving";
const SAVE_PROFILE_PREFIX: &str = "mediadeka-settings-save-";
const SAVE_REOPEN_PROFILE: &str = "MEDIADEKA_SETTINGS_SAVE_REOPEN_PROFILE";

pub(super) fn host_sonora_gallery() -> gpui::Result<()> {
    let profile = tempfile::tempdir()?;
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    mediadeka::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(|cx| {
            let anchor = mediadeka::open_capture_window(
                cx,
                CaptureLayout {
                    width: 1500.,
                    height: 850.,
                    reduced_motion: true,
                },
            )
            .unwrap_or_else(|error| fail(error));
            anchor
                .update(cx, |view, _, cx| {
                    view.enable_settings_diagnostics_for_capture(cx);
                    view.show_combined_home_for_capture(cx);
                })
                .unwrap_or_else(|error| fail(error));
        });
    Ok(())
}

pub(super) fn run(output: PathBuf, high_contrast: bool, layout_only: bool) -> gpui::Result<()> {
    fs::create_dir_all(&output)?;
    if let Some(profile) = env::var_os(LYRICS_PROFILE) {
        return reopen_lyrics_settings(PathBuf::from(profile), output, high_contrast);
    }
    let profile = tempfile::tempdir()?;
    // The example owns the process. Isolate the profile before starting GPUI workers.
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    mediadeka::application().run(move |cx| {
        // Keep the event loop alive between windows while testing both client sizes.
        let anchor = mediadeka::open_capture_window(
            cx,
            CaptureLayout {
                width: 800.,
                height: 400.,
                reduced_motion: true,
            },
        )
        .unwrap_or_else(|error| fail(error));
        cx.spawn(async move |cx| {
            if layout_only {
                if let Err(error) = capture_layout(&output, high_contrast, cx).await {
                    fail(error);
                }
                if let Err(error) =
                    capture_profile_actions(&output, profile.path(), high_contrast, cx).await
                {
                    fail(error);
                }
                let _ = anchor.update(cx, |_, window, _| window.remove_window());
                return;
            }
            for (index, scene) in SETTINGS_SCENES.into_iter().enumerate() {
                if let Err(error) =
                    capture(scene, &output, index > 0, high_contrast, profile.path(), cx).await
                {
                    fail(error);
                }
            }
            if let Err(error) = restart_lyrics_settings(profile.path(), &output, high_contrast) {
                fail(error);
            }
            let _ = anchor.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    });
    Ok(())
}

pub(super) fn run_save_retry(output: PathBuf) -> gpui::Result<()> {
    fs::create_dir_all(&output)?;
    if let Some(profile) = env::var_os(SAVE_REOPEN_PROFILE) {
        let profile = fs::canonicalize(profile)?;
        let temp = fs::canonicalize(env::temp_dir())?;
        if profile.parent() != Some(temp.as_path())
            || !profile.join("mediadeka.sqlite3").is_file()
            || !profile
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(SAVE_PROFILE_PREFIX))
        {
            return Err(io::Error::other("Ожидался временный профиль проверки сохранения.").into());
        }
        run_save_retry_window(output, profile, true);
        return Ok(());
    }
    let profile = tempfile::Builder::new()
        .prefix(SAVE_PROFILE_PREFIX)
        .tempdir()?;
    run_save_retry_window(output.clone(), profile.path().to_owned(), false);
    let reopened = output.join("reopened");
    fs::create_dir_all(&reopened)?;
    let result = Command::new(env::current_exe()?)
        .arg("--settings-save")
        .arg(&reopened)
        .env(SAVE_REOPEN_PROFILE, profile.path())
        .output()?;
    fs::write(reopened.join("stdout.txt"), &result.stdout)?;
    fs::write(reopened.join("stderr.txt"), &result.stderr)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "Перезапуск проверки настроек завершился с {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        ))
        .into());
    }
    Ok(())
}

fn run_save_retry_window(output: PathBuf, profile: PathBuf, reopened: bool) {
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", &profile) };
    mediadeka::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                let result = if reopened {
                    capture_reopened_settings(&output, cx).await
                } else {
                    capture_save_retry(&output, &profile, cx).await
                };
                if let Err(error) = result {
                    fail(error);
                }
            })
            .detach();
        });
}

async fn capture_reopened_settings(output: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let scene = SETTINGS_SCENES[0];
    let window = open_settings(scene, true, false, cx).await?;
    let raw = AnyWindowHandle::from(window);
    ensure_hidden(raw, cx)?;
    window.update(cx, |view, _, cx| {
        view.load_listening_integrations_for_capture(cx)
    })?;
    wait_for_preferences(window, cx).await?;
    open_section(raw, "settings-connections-shortcut", cx)?;
    draw(
        raw,
        scene,
        Some(&output.join("settings-save-reopened.png")),
        cx,
    )?;
    let tree = accessibility(raw, &output.join("settings-save-reopened-a11y.json"), cx)?;
    require_discord_id(&tree, "44")?;
    open_section(raw, "settings-backup-shortcut", cx)?;
    let tree = route_tree(raw, cx)?;
    if require_node(&tree, "settings-backup")?["aria"]["label"] != "Profile"
        || require_node(&tree, "settings-language-en")?["aria"]["selected"] != true
        || [SAVE_FAILED, SAVE_RETRY, SAVE_SAVING]
            .into_iter()
            .any(|id| node(&tree, id).is_some())
    {
        return Err(io::Error::other("GPUI: язык или статус после перезапуска неверен.").into());
    }
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn capture_save_retry(output: &Path, profile: &Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    const REJECT_PREFERENCES: &str = "
        CREATE TRIGGER reject_preferences BEFORE INSERT ON listening_preferences
        BEGIN SELECT RAISE(ABORT, 'capture preferences rejection'); END;";
    let scene = SETTINGS_SCENES[0];
    let window = open_settings(scene, false, false, cx).await?;
    let raw = AnyWindowHandle::from(window);
    ensure_hidden(raw, cx)?;
    window.update(cx, |view, _, cx| {
        view.load_listening_integrations_for_capture(cx)
    })?;
    wait_for_preferences(window, cx).await?;
    let database = rusqlite::Connection::open(profile.join("mediadeka.sqlite3"))?;

    submit_discord_id(window, scene, "41", cx).await?;
    require_saved_discord_id(&database, "41")?;
    database.execute_batch(REJECT_PREFERENCES)?;
    submit_discord_id(window, scene, "42", cx).await?;
    require_saved_discord_id(&database, "41")?;
    submit_discord_id(window, scene, "invalid", cx).await?;
    settings_save_frame(window, scene, output, SAVE_FAILED, SAVE_FAILED, cx).await?;
    let errors = integration_frame(
        window,
        scene,
        output,
        "validation-and-storage",
        "settings-discord",
        cx,
    )?;
    require_node(&errors, "settings-discord-id-error")?;
    require_node(&errors, "settings-integrations-error")?;

    window.update(cx, |view, _, cx| {
        view.set_home_scroll_offset_for_capture(0., cx)
    })?;
    database.execute_batch(
        "CREATE TRIGGER reject_language BEFORE INSERT ON interface_language
         BEGIN SELECT RAISE(ABORT, 'capture language rejection'); END;",
    )?;
    open_section(raw, "settings-backup-shortcut", cx)?;
    activate_control(raw, "settings-language-en", cx)?;
    let failed = settings_save_frame(
        window,
        scene,
        output,
        "settings-save-both-failed",
        SAVE_FAILED,
        cx,
    )
    .await?;
    require_node(&failed, "settings-language-error")?;

    database.execute_batch("DROP TRIGGER reject_preferences;")?;
    let release = window.update(cx, |view, _, _| view.hold_next_language_save_for_capture())?;
    activate_control(raw, SAVE_RETRY, cx)?;
    wait_for_preferences(window, cx).await?;
    require_saved_discord_id(&database, "42")?;
    require_language_rejections(&database, 1)?;
    let saving = settings_save_frame(window, scene, output, SAVE_SAVING, SAVE_SAVING, cx).await?;
    if require_node(&saving, SAVE_SAVING)?["aria"]["label"] != "Сохраняется…" {
        return Err(io::Error::other("GPUI: неверная подпись состояния записи языка.").into());
    }
    release.try_send(())?;
    let partial = settings_save_frame(
        window,
        scene,
        output,
        "settings-save-partial",
        SAVE_FAILED,
        cx,
    )
    .await?;
    require_node(&partial, "settings-language-error")?;
    open_section(raw, "settings-connections-shortcut", cx)?;
    let partial = route_tree(raw, cx)?;
    require_node(&partial, "settings-discord-id-error")?;
    if node(&partial, "settings-integrations-error").is_some() {
        return Err(io::Error::other("GPUI: повтор не снял ошибку записи интеграций.").into());
    }
    require_saved_discord_id(&database, "42")?;
    require_language_rejections(&database, 2)?;

    database.execute_batch(REJECT_PREFERENCES)?;
    submit_discord_id(window, scene, "43", cx).await?;
    require_saved_discord_id(&database, "42")?;
    database.execute_batch("DROP TRIGGER reject_preferences;")?;
    submit_discord_id(window, scene, "42", cx).await?;
    activate_control(raw, SAVE_RETRY, cx)?;
    settings_save_frame(
        window,
        scene,
        output,
        "settings-save-retry-keeps-confirmed-id",
        SAVE_FAILED,
        cx,
    )
    .await?;
    require_saved_discord_id(&database, "42")?;
    require_language_rejections(&database, 3)?;

    database.execute_batch(REJECT_PREFERENCES)?;
    submit_discord_id(window, scene, "43", cx).await?;
    require_saved_discord_id(&database, "42")?;
    database.execute_batch("DROP TRIGGER reject_preferences; DROP TRIGGER reject_language;")?;
    submit_discord_id(window, scene, "44", cx).await?;
    require_saved_discord_id(&database, "44")?;
    activate_control(raw, SAVE_RETRY, cx)?;
    let saved = settings_save_frame(window, scene, output, SAVE_SAVED, SAVE_SAVED, cx).await?;
    require_discord_id(&saved, "44")?;
    require_saved_discord_id(&database, "44")?;
    let language: String =
        database.query_row("SELECT language_tag FROM interface_language", [], |row| {
            row.get(0)
        })?;
    if language != "en" {
        return Err(io::Error::other("Общий повтор не сохранил выбранный язык.").into());
    }
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn settings_save_frame(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    artifact: &str,
    expected: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, _, cx| {
        view.set_home_scroll_offset_for_capture(0., cx)
    })?;
    let path = output.join(format!("{artifact}-a11y.json"));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        let tree = accessibility(raw, &path, cx)?;
        let rejected = expected == SAVE_FAILED;
        if expected == SAVE_SAVING && node(&tree, SAVE_SAVED).is_some() {
            return Err(
                io::Error::other("GPUI: показано «Сохранено» во время записи языка.").into(),
            );
        }
        if let Some(status) = node(&tree, expected) {
            let role = if rejected { "Alert" } else { "Status" };
            if status["aria"]["role"] != role
                || node(&tree, SAVE_RETRY).is_some() != rejected
                || [SAVE_FAILED, SAVE_SAVED, SAVE_SAVING]
                    .into_iter()
                    .any(|id| id != expected && node(&tree, id).is_some())
            {
                return Err(io::Error::other("GPUI: конфликт общих состояний сохранения.").into());
            }
            draw(
                raw,
                scene,
                Some(&output.join(format!("{artifact}.png"))),
                cx,
            )?;
            return accessibility(raw, &path, cx);
        }
        if Instant::now() >= deadline {
            return Err(
                io::Error::other(format!("GPUI: не появилось состояние {expected}.")).into(),
            );
        }
        cx.background_executor().timer(POLL).await;
    }
}

fn require_language_rejections(database: &rusqlite::Connection, expected: u32) -> gpui::Result<()> {
    let actual: u32 = database.query_row(
        "SELECT count(*) FROM invalid_local_change WHERE json_extract(payload, '$.change') = 'interface-language'",
        [],
        |row| row.get(0),
    )?;
    if actual != expected {
        return Err(io::Error::other(format!(
            "SQLite: отказов записи языка {actual}, ожидалось {expected}."
        ))
        .into());
    }
    Ok(())
}

fn require_saved_discord_id(database: &rusqlite::Connection, expected: &str) -> gpui::Result<()> {
    let actual: String = database.query_row(
        "SELECT json_extract(payload, '$.discord_application_id') FROM listening_preferences",
        [],
        |row| row.get(0),
    )?;
    if actual != expected {
        return Err(io::Error::other(format!(
            "SQLite: сохранён ID Discord {actual}, ожидался {expected}."
        ))
        .into());
    }
    Ok(())
}

pub(super) fn run_uncensored(output: PathBuf) -> gpui::Result<()> {
    fs::create_dir_all(&output)?;
    if let Some(profile) = env::var_os(UNCENSORED_PROFILE) {
        unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile) };
        run_uncensored_window(output, true);
        return Ok(());
    }

    let profile = tempfile::tempdir()?;
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile.path()) };
    run_uncensored_window(output.clone(), false);
    let reopened = output.join("reopened");
    fs::create_dir_all(&reopened)?;
    let result = Command::new(env::current_exe()?)
        .arg("--uncensored-settings")
        .arg(&reopened)
        .env(UNCENSORED_PROFILE, profile.path())
        .output()?;
    fs::write(reopened.join("stdout.txt"), &result.stdout)?;
    fs::write(reopened.join("stderr.txt"), &result.stderr)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "Проверка настройки после перезапуска завершилась с {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr),
        ))
        .into());
    }
    Ok(())
}

fn run_uncensored_window(output: PathBuf, reopened: bool) {
    mediadeka::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx| {
            cx.spawn(async move |cx| {
                if let Err(error) = capture_uncensored(&output, reopened, cx).await {
                    fail(error);
                }
            })
            .detach();
        });
}

async fn capture_uncensored(output: &Path, reopened: bool, cx: &mut AsyncApp) -> gpui::Result<()> {
    let scene = SETTINGS_SCENES[0];
    let window = open_settings(scene, reopened, false, cx).await?;
    let raw = AnyWindowHandle::from(window);
    window.update(cx, |view, _, cx| view.load_sound_settings_for_capture(cx))?;
    wait_for_uncensored_preference(window, reopened, cx).await?;
    open_section(raw, "settings-sound-shortcut", cx)?;
    let state = if reopened { "restored" } else { "default" };
    draw(raw, scene, Some(&output.join(format!("{state}.png"))), cx)?;
    let tree = accessibility(raw, &output.join(format!("{state}-a11y.json")), cx)?;
    require_switch(&tree, UNCENSORED_SWITCH, reopened)?;

    if !reopened {
        activate_control(raw, UNCENSORED_SWITCH, cx)?;
        wait_for_uncensored_preference(window, true, cx).await?;
        draw(raw, scene, Some(&output.join("enabled.png")), cx)?;
        let tree = accessibility(raw, &output.join("enabled-a11y.json"), cx)?;
        require_switch(&tree, UNCENSORED_SWITCH, true)?;
    }
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn wait_for_uncensored_preference(
    window: WindowHandle<MainView>,
    expected: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let current = window.update(cx, |view, _, _| view.prefer_uncensored_for_capture())?;
        if current == Some(expected) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "GPUI: считано предпочтение {current:?}, ожидалось {expected}."
            ))
            .into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

async fn open_settings(
    scene: Scene,
    restore: bool,
    high_contrast: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<WindowHandle<MainView>> {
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
    raw.update(cx, |_, window, _| native_dpi_change(window, scene))??
        .apply();
    window.update(cx, |view, window, cx| {
        if high_contrast {
            view.set_fluid_high_contrast_for_capture(true, cx);
        }
        view.start_home_for_capture(restore, window, cx);
    })?;
    let deadline = Instant::now() + HOME_TIMEOUT;
    while window
        .update(cx, |view, _, _| view.home_status_for_capture())?
        .is_none()
    {
        if Instant::now() >= deadline {
            return Err(io::Error::other("GPUI: не открылась гостевая оболочка.").into());
        }
        cx.background_executor().timer(POLL).await;
    }

    let settings_open = window.update(cx, |view, window, cx| {
        view.show_settings_for_capture(window, cx);
        view.is_settings_for_capture()
    })?;
    if !settings_open {
        return Err(io::Error::other("GPUI: не открылись настройки подключений.").into());
    }
    activate_accessibility(raw, cx)?;
    wait_for_page_settings(raw, cx).await?;
    Ok(window)
}

async fn capture(
    scene: Scene,
    output: &Path,
    restore: bool,
    high_contrast: bool,
    profile_directory: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let window = open_settings(scene, restore, high_contrast, cx).await?;
    let raw = AnyWindowHandle::from(window);
    capture_index(raw, scene, output, cx)?;
    capture_appearance(window, scene, output, cx)?;
    capture_artwork_clear(window, raw, scene, output, cx).await?;
    capture_lyrics_typography(window, raw, scene, output, profile_directory, cx).await?;

    let profile = window.update(cx, |view, _, _| view.active_profile_for_capture())?;
    for (provider, keys, method) in [
        (ProviderId::Jellyfin, &["shift-tab", "enter"][..], "кнопка"),
        (ProviderId::SoundCloud, &["escape"][..], "Esc"),
        (ProviderId::YouTubeMusic, &["escape"][..], "Esc"),
    ] {
        let modal_open = window.update(cx, |view, window, cx| {
            view.open_settings_login_for_capture(provider, window, cx);
            view.is_settings_for_capture() && view.is_settings_login_for_capture()
        })?;
        if !modal_open {
            return Err(io::Error::other(format!(
                "GPUI: вход {} открылся вне настроек.",
                provider.display_name()
            ))
            .into());
        }
        let modal_path = output.join(format!("settings-{}-{}.png", scene.name, provider.as_str()));
        draw(raw, scene, Some(&modal_path), cx)?;
        if provider == ProviderId::YouTubeMusic {
            submit_invalid_youtube(window, cx).await?;
            let stem = format!("settings-{}-youtube-invalid", scene.name);
            draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
            let error = accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
            require_node(&error, "settings-login-modal")?;
            check_invalid_youtube(&error, true)?;
        }

        for key in keys {
            let key = Keystroke::parse(key)?;
            raw.update(cx, |_, window, cx| {
                window.dispatch_keystroke(key.clone(), cx);
                window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
            })?;
            draw(raw, scene, None, cx)?;
        }
        let returned = window.update(cx, |view, window, _| {
            view.is_settings_for_capture()
                && !view.is_settings_login_for_capture()
                && view.has_settings_provider_focus_for_capture(provider, window)
                && view.active_profile_for_capture() == profile
        })?;
        if !returned {
            return Err(io::Error::other(format!(
                "GPUI: {method} не восстановил настройки, источник и фокус {}.",
                provider.display_name()
            ))
            .into());
        }
        println!(
            "GPUI: {method} закрыл вход {}, сохранил настройки и источник, вернул фокус ({})",
            provider.display_name(),
            scene.name
        );
    }
    capture_section_jump(window, raw, scene, output, cx).await?;
    capture_listening_settings(window, scene, output, restore, cx).await?;
    capture_connection_tab_order(window, raw, scene, output, cx)?;
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

fn capture_connection_tab_order(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let order = [
        "settings-sign-out-spotify",
        "settings-soloist",
        "settings-primary-youtube-music",
        "settings-sign-out-youtube-music",
        "settings-primary-yandex-music",
        "settings-sign-out-yandex-music",
        "settings-primary-soundcloud",
        "settings-sign-out-soundcloud",
        "settings-primary-jellyfin",
        "settings-sign-out-jellyfin",
        "settings-sign-in-opensubsonic",
    ];
    window.update(cx, |view, _, cx| {
        view.show_combined_home_for_capture(cx);
        view.set_home_scroll_offset_for_capture(0., cx);
    })?;
    draw(raw, scene, None, cx)?;
    open_section(raw, "settings-connections-shortcut", cx)?;
    draw(raw, scene, None, cx)?;
    let start = window.update(cx, |view, _, _| view.home_scroll_offset_for_capture())?;
    let steps = order.iter().map(|id| ("tab", id)).chain(
        order[..order.len() - 1]
            .iter()
            .rev()
            .map(|id| ("shift-tab", id)),
    );
    for (key, id) in steps {
        let keystroke = Keystroke::parse(key)?;
        raw.update(cx, |_, window, cx| {
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        })?;
        draw(raw, scene, None, cx)?;
        let json = raw.update(cx, |_, window, _| window.debug_a11y_tree_json())?;
        let tree: Value = serde_json::from_str(json.as_deref().unwrap_or("null"))?;
        let actual = tree["gpui_focus"]
            .as_str()
            .and_then(|focus| tree["nodes"][focus]["element_id"].as_str());
        if actual != Some(format!("Name({id:?})").as_str()) {
            return Err(io::Error::other(format!(
                "GPUI: {key}: ожидался фокус {id}, получен {actual:?} ({})",
                scene.name,
            ))
            .into());
        }
        if scene.height < 500. && *id == "settings-sign-in-opensubsonic" {
            draw(raw, scene, None, cx)?;
            let offset = window.update(cx, |view, _, _| view.home_scroll_offset_for_capture())?;
            if offset >= start - 1. {
                return Err(io::Error::other(
                    "Tab не прокрутил компактные настройки к OpenSubsonic.",
                )
                .into());
            }
        }
    }
    let stem = format!("settings-{}-connection-tab", scene.name);
    draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
    accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
    Ok(())
}

async fn capture_lyrics_typography(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    profile: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    open_section(raw, "settings-appearance-shortcut", cx)?;
    draw(raw, scene, None, cx)?;
    if !window.update(cx, |view, window, cx| {
        view.reveal_lyrics_typography_for_capture(window, cx)
    })? {
        return Err(io::Error::other(
            "Не найдена секция оформления текстов в настройках внешнего вида.",
        )
        .into());
    }
    draw(raw, scene, None, cx)?;
    let stem = format!("settings-lyrics-{}", scene.name);
    let before = accessibility(raw, &output.join(format!("{stem}-default.json")), cx)?;
    require_lyrics_choices(&before, "default", "standard")?;
    let font = alternate_lyrics_font(&before)?;
    let size = if scene.name == "minimum" {
        "small"
    } else {
        "large"
    };
    for (group, value) in [("font", font), ("size", size)] {
        activate_control(raw, &format!("settings-lyrics-{group}-{value}"), cx)?;
    }
    draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
    let chosen = accessibility(raw, &output.join(format!("{stem}.json")), cx)?;
    require_lyrics_choices(&chosen, font, size)?;

    let connection = rusqlite::Connection::open(profile.join("mediadeka.sqlite3"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let saved: (String, String) = connection.query_row(
            "SELECT lyrics_font, lyrics_size FROM appearance WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if (saved.0.as_str(), saved.1.as_str()) == (font, size) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Выбранные настройки текста не сохранились.").into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

fn alternate_lyrics_font(tree: &Value) -> gpui::Result<&'static str> {
    ["serif", "system-sans"]
        .into_iter()
        .find(|font| node(tree, &format!("settings-lyrics-font-{font}")).is_some())
        .ok_or_else(|| io::Error::other("GPUI не нашла дополнительный доступный шрифт.").into())
}

fn require_lyrics_choices(tree: &Value, font: &str, size: &str) -> gpui::Result<()> {
    for (group, values, selected, label) in [
        ("font", LYRICS_FONTS, font, "Шрифт"),
        ("size", LYRICS_SIZES, size, "Размер"),
    ] {
        let group_id = format!("settings-lyrics-{group}");
        let aria = &require_node(tree, &group_id)?["aria"];
        if aria["role"] != "RadioGroup" || aria["label"] != label {
            return Err(io::Error::other(format!("GPUI: отсутствует группа «{label}».")).into());
        }
        for value in values {
            let id = format!("{group_id}-{value}");
            if group == "font"
                && value != "default"
                && value != selected
                && node(tree, &id).is_none()
            {
                continue;
            }
            let aria = &require_node(tree, &id)?["aria"];
            let expected = value == selected;
            if aria["role"] != "RadioButton"
                || aria["selected"] != expected
                || aria["toggled"] != if expected { "True" } else { "False" }
                || aria["label"].as_str().is_none_or(str::is_empty)
            {
                return Err(io::Error::other(format!("GPUI: неверное состояние {id}.")).into());
            }
        }
    }
    Ok(())
}

fn restart_lyrics_settings(profile: &Path, output: &Path, high_contrast: bool) -> gpui::Result<()> {
    let directory = output.join("reopen-lyrics");
    fs::create_dir_all(&directory)?;
    let mut command = Command::new(env::current_exe()?);
    command
        .arg("--settings")
        .arg(&directory)
        .env(LYRICS_PROFILE, profile);
    if high_contrast {
        command.arg("--high-contrast");
    }
    let result = command.output()?;
    fs::write(directory.join("stdout.txt"), &result.stdout)?;
    fs::write(directory.join("stderr.txt"), &result.stderr)?;
    if !result.status.success() {
        return Err(io::Error::other(format!(
            "Перезапуск настроек текста завершился с {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr),
        ))
        .into());
    }
    Ok(())
}

fn reopen_lyrics_settings(
    profile: PathBuf,
    output: PathBuf,
    high_contrast: bool,
) -> gpui::Result<()> {
    unsafe { env::set_var("MEDIADEKA_PROFILE_DIR", profile) };
    mediadeka::application().run(move |cx| {
        cx.spawn(async move |cx| {
            let scene = SETTINGS_SCENES[2];
            let window = open_settings(scene, true, high_contrast, cx)
                .await
                .unwrap_or_else(|error| fail(error));
            let raw = AnyWindowHandle::from(window);
            let result = (|| -> gpui::Result<()> {
                open_section(raw, "settings-appearance-shortcut", cx)?;
                draw(raw, scene, None, cx)?;
                if !window.update(cx, |view, window, cx| {
                    view.reveal_lyrics_typography_for_capture(window, cx)
                })? {
                    return Err(io::Error::other(
                        "Не найдена сохранённая секция оформления текстов.",
                    )
                    .into());
                }
                draw(raw, scene, None, cx)?;
                let tree = accessibility(raw, &output.join("settings-lyrics-restored.json"), cx)?;
                require_lyrics_choices(&tree, alternate_lyrics_font(&tree)?, "large")?;
                Ok(())
            })();
            if let Err(error) = result {
                fail(error);
            }
            raw.update(cx, |_, window, _| window.remove_window())
                .unwrap_or_else(|error| fail(error));
        })
        .detach();
    });
    Ok(())
}

fn capture_appearance(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    const GALLERY: &str = "appearance-gallery-toggle";
    const LIQUID_METAL: &str = "appearance-gallery-liquid-metal";
    let raw = AnyWindowHandle::from(window);
    open_section(raw, "settings-appearance-shortcut", cx)?;
    let stem = format!("settings-appearance-{}", scene.name);
    draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
    let tree = accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
    require_node(&tree, "settings-appearance")?;
    require_ordinary_settings(&tree)?;

    {
        activate_control(raw, "settings-show-advanced", cx)?;
        let tree = route_tree(raw, cx)?;
        require_ordinary_settings(&tree)?;
        for id in [
            "appearance-palette-auto",
            "appearance-density-standard",
            "appearance-column-album",
        ] {
            if node(&tree, id).is_some() {
                return Err(io::Error::other(format!(
                    "Main appearance control {id} is duplicated"
                ))
                .into());
            }
        }
        for id in [
            "appearance-pattern-auto",
            "appearance-pattern-liquid-metal",
            "appearance-intensity-slider",
            "appearance-speed-slider",
            "appearance-effects-group",
            "appearance-effect-16",
            "appearance-quality-select",
            "fluid-glass-live-preview-card",
            "appearance-copy-preset",
        ] {
            require_node(&tree, id)?;
        }
        capture_effect_dependency(window, scene, output, cx)?;
        activate_control(raw, GALLERY, cx)?;
        raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        activate_control(raw, LIQUID_METAL, cx)?;
        if window.update(cx, |view, _, _| view.visual_for_capture().pattern)?
            != PatternSelection::Fixed(PatternId::LiquidMetal)
        {
            return Err(
                io::Error::other("Галерея шейдеров не применила выбранный паттерн.").into(),
            );
        }
        window.update(cx, |view, _, cx| {
            view.set_home_scroll_offset_for_capture(100_000., cx)
        })?;
        let stem = format!("settings-shader-gallery-{}", scene.name);
        draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
        let gallery = accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
        require_node(&gallery, "appearance-gallery-grid")?;
        require_node(&gallery, LIQUID_METAL)?;
        require_ordinary_settings(&gallery)?;
        activate_control(raw, GALLERY, cx)?;
        activate_control(raw, "appearance-pattern-auto", cx)?;
    }
    println!(
        "GPUI: обычные настройки скрывают демонстрации и сохраняют рабочие разделы ({})",
        scene.name
    );
    Ok(())
}

fn require_ordinary_settings(tree: &Value) -> gpui::Result<()> {
    for id in [
        "appearance-icon-gallery",
        "editorial-menu-trigger",
        "shader-debug-toggle",
        "appearance-effect-1",
        "appearance-effect-8",
        "appearance-effect-32",
        "appearance-effect-64",
    ] {
        if node(tree, id).is_some() {
            return Err(
                io::Error::other(format!("В обычных настройках присутствует {id}.")).into(),
            );
        }
    }
    Ok(())
}

fn capture_effect_dependency(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    const REFRACTION: &str = "appearance-effect-2";
    const DISPERSION: &str = "appearance-effect-4";
    const DEPENDENCY: &str = "Доступна при включённом преломлении";
    let raw = AnyWindowHandle::from(window);
    let original = window.update(cx, |view, _, _| view.visual_for_capture().effects)?;
    let refraction_enabled = original.enabled(VisualFlags::REFRACTION);
    for enabled in [!refraction_enabled, refraction_enabled] {
        activate_control(raw, REFRACTION, cx)?;
        if scene.width == 800.
            && !window.update(cx, |view, window, cx| {
                // Effects are directly above the audio section. Use its measured
                // position so the captured row is visible at both compact scales.
                view.reveal_audio_controls_for_capture(window, cx)
            })?
        {
            return Err(io::Error::other("Не измерена позиция строки эффектов.").into());
        }
        let state = if enabled { "on" } else { "off" };
        let stem = format!("settings-effects-{}-refraction-{state}", scene.name);
        draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
        let tree = accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
        require_switch(&tree, REFRACTION, enabled)?;
        require_switch(
            &tree,
            DISPERSION,
            enabled && original.enabled(VisualFlags::DISPERSION),
        )?;
        require_switch(
            &tree,
            "appearance-effect-16",
            original.enabled(VisualFlags::BLOOM),
        )?;
        let dispersion = &require_node(&tree, DISPERSION)?["aria"];
        let clickable = dispersion["on_action"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == "Click"));
        if clickable != enabled
            || dispersion["description"].as_str() != (!enabled).then_some(DEPENDENCY)
        {
            return Err(io::Error::other(
                "Дисперсия должна быть доступна только при включённом преломлении.",
            )
            .into());
        }
        let mut expected = original;
        expected.set(VisualFlags::REFRACTION, enabled);
        if window.update(cx, |view, _, _| view.visual_for_capture().effects)? != expected {
            return Err(io::Error::other("Преломление изменило настройки других эффектов.").into());
        }
    }
    println!(
        "GPUI: зависимость дисперсии и настройки эффектов сохранены ({})",
        scene.name
    );
    Ok(())
}

async fn answer_artwork_prompt(
    raw: AnyWindowHandle,
    clear: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            BM_CLICK, EnumChildWindows, GW_OWNER, GetClassNameW, GetLastActivePopup, GetWindow,
            GetWindowTextW, IsWindow, PostMessageW,
        },
    };

    #[derive(Default)]
    struct Buttons {
        cancel: Option<HWND>,
        confirm: Option<HWND>,
    }

    unsafe extern "system" fn find_button(child: HWND, data: isize) -> i32 {
        let mut class = [0; 32];
        let length = unsafe { GetClassNameW(child, class.as_mut_ptr(), class.len() as i32) };
        if !class[..length as usize]
            .iter()
            .copied()
            .eq("Button".encode_utf16())
        {
            return 1;
        }
        let mut title = [0; 128];
        let length = unsafe { GetWindowTextW(child, title.as_mut_ptr(), title.len() as i32) };
        let buttons = unsafe { &mut *(data as *mut Buttons) };
        match String::from_utf16_lossy(&title[..length as usize]).as_str() {
            "Очистить кэш обложек" => buttons.confirm = Some(child),
            "Отменить" => buttons.cancel = Some(child),
            _ => {}
        }
        1
    }

    let owner = raw.update(cx, |_, window, _| super::live_motion::hwnd(window))??;
    let deadline = Instant::now() + Duration::from_secs(5);
    let dialog = loop {
        let popup = unsafe { GetLastActivePopup(owner) };
        if !popup.is_null() && popup != owner && unsafe { GetWindow(popup, GW_OWNER) } == owner {
            let mut buttons = Buttons::default();
            unsafe { EnumChildWindows(popup, Some(find_button), (&raw mut buttons) as isize) };
            if let (Some(confirm), Some(cancel)) = (buttons.confirm, buttons.cancel) {
                let button = if clear { confirm } else { cancel };
                if unsafe { PostMessageW(button, BM_CLICK, 0, 0) } == 0 {
                    return Err(io::Error::other("Не удалось ответить на подтверждение.").into());
                }
                break popup;
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Подтверждение очистки обложек не появилось.").into());
        }
        cx.background_executor().timer(POLL).await;
    };
    while unsafe { IsWindow(dialog) } != 0 {
        if Instant::now() >= deadline {
            return Err(io::Error::other("Подтверждение очистки обложек не закрылось.").into());
        }
        cx.background_executor().timer(POLL).await;
    }
    Ok(())
}

async fn capture_artwork_clear(
    window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    const ACTION: &str = "settings-clear-artwork";
    const STATUS: &str = "settings-clear-artwork-status";
    const URL: &str = "https://i.scdn.co/image/artwork-clear-acceptance";
    let profile = PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").unwrap());
    let mut cover = vec![2];
    STANDARD.decode_vec(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAEElEQVR4AQEFAPr/AP8AAP8FAAH/+lyI0QAAAABJRU5ErkJggg==",
        &mut cover,
    )?;
    MainView::seed_artwork_bytes_for_capture(profile.clone(), URL, cover).await?;
    let entry = profile
        .join("artwork/spotify")
        .join(format!("{:x}.cover", Sha256::digest(URL)));
    if !entry.is_file() {
        return Err(io::Error::other("Для проверки не сохранена обложка.").into());
    }
    let before = window.update(cx, |view, _, cx| {
        (
            view.active_profile_for_capture(),
            view.queue_order_for_capture(cx),
        )
    })?;
    open_section(raw, "settings-library-shortcut", cx)?;
    let library = accessibility(
        raw,
        &output.join(format!("settings-library-{}-a11y.json", scene.name)),
        cx,
    )?;
    require_node(&library, "settings-connect-folder")?;
    activate_control(raw, "settings-show-advanced", cx)?;
    draw(
        raw,
        scene,
        Some(&output.join(format!("artwork-cache-{}-before.png", scene.name))),
        cx,
    )?;
    activate_control(raw, ACTION, cx)?;
    answer_artwork_prompt(raw, false, cx).await?;
    if !entry.is_file() {
        return Err(io::Error::other("Отмена очистки удалила обложку.").into());
    }
    activate_control(raw, ACTION, cx)?;
    answer_artwork_prompt(raw, true, cx).await?;
    let tree_path = output.join(format!("artwork-cache-{}-a11y.json", scene.name));
    let deadline = Instant::now() + Duration::from_secs(5);
    let tree = loop {
        draw(raw, scene, None, cx)?;
        let tree = accessibility(raw, &tree_path, cx)?;
        if node(&tree, STATUS).is_some_and(|node| node["aria"]["label"] == "Кэш обложек очищен.")
        {
            break tree;
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Очистка обложек не подтвердилась в настройках.").into());
        }
        cx.background_executor().timer(POLL).await;
    };
    let focused = tree["gpui_focus"]
        .as_str()
        .is_some_and(|focus| tree["nodes"][focus]["element_id"] == format!("Name({ACTION:?})"));
    let after = window.update(cx, |view, _, cx| {
        (
            view.active_profile_for_capture(),
            view.queue_order_for_capture(cx),
        )
    })?;
    if entry.exists() || !focused || before != after {
        return Err(io::Error::other(
            "Очистка обложек изменила фокус, очередь или профиль либо оставила файл.",
        )
        .into());
    }
    draw(
        raw,
        scene,
        Some(&output.join(format!("artwork-cache-{}-after.png", scene.name))),
        cx,
    )?;
    println!(
        "GPUI: очистка обложек сохранила фокус, очередь и профиль ({})",
        scene.name
    );
    Ok(())
}

const ROUTES: [(&str, &str, &str); 7] = [
    (
        "profile",
        "settings-backup",
        "settings-profile-display-name",
    ),
    (
        "appearance",
        "settings-appearance",
        "settings-theme-dynamic",
    ),
    (
        "playback",
        "settings-sound",
        "settings-playback-quality-auto",
    ),
    ("library", "settings-library", "settings-connect-folder"),
    (
        "downloads",
        "settings-downloads",
        "settings-downloads-folder",
    ),
    (
        "services",
        "settings-connections",
        "settings-sign-in-opensubsonic",
    ),
    (
        "about",
        "settings-updates-heading",
        "settings-updates-check",
    ),
];

fn route_tree(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<Value> {
    let json = raw.update(cx, |_, window, cx| {
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    })?;
    Ok(serde_json::from_str(json.as_deref().unwrap_or("null"))?)
}

pub(super) fn open_section(
    raw: AnyWindowHandle,
    shortcut: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for _ in 0..=2 {
        let tree = route_tree(raw, cx)?;
        if node(&tree, shortcut).is_some() {
            activate_control(raw, shortcut, cx)?;
            return raw.update(cx, |_, window, cx| window.draw(cx).clear(cx));
        }
        if shortcut
            .strip_suffix("-shortcut")
            .is_some_and(|heading| node(&tree, heading).is_some())
        {
            return Ok(());
        }
        activate_control(raw, "settings-back", cx)?;
    }
    Err(io::Error::other(format!("Settings section is unavailable: {shortcut}")).into())
}

fn require_settings_focus(tree: &Value, id: &str) -> gpui::Result<()> {
    let actual = tree["gpui_focus"]
        .as_str()
        .and_then(|focus| tree["nodes"][focus]["element_id"].as_str());
    if actual != Some(format!("Name({id:?})").as_str()) {
        return Err(io::Error::other(format!("Expected focus on {id}, found {actual:?}")).into());
    }
    Ok(())
}

async fn capture_layout(output: &Path, high_contrast: bool, cx: &mut AsyncApp) -> gpui::Result<()> {
    for language in ["ru", "en"] {
        let directory = output.join(language);
        fs::create_dir_all(&directory)?;
        for (index, scene) in SETTINGS_SCENES.into_iter().enumerate() {
            let window =
                open_settings(scene, index > 0 || language == "en", high_contrast, cx).await?;
            let raw = AnyWindowHandle::from(window);
            let entry = capture_index(raw, scene, &directory, cx)?;
            let title = if language == "ru" {
                "Настройки"
            } else {
                "Settings"
            };
            if require_node(&entry, "settings-title")?["aria"]["label"] != title {
                return Err(
                    io::Error::other(format!("Settings did not reopen in {language}")).into(),
                );
            }
            for (name, heading, action) in ROUTES {
                let shortcut = format!("{heading}-shortcut");
                open_section(raw, &shortcut, cx)?;
                let deadline = Instant::now() + HOME_TIMEOUT;
                while node(&route_tree(raw, cx)?, action).is_none() {
                    if Instant::now() >= deadline {
                        let stem = format!("settings-{}-{name}-missing-control", scene.name);
                        draw(raw, scene, Some(&directory.join(format!("{stem}.png"))), cx)?;
                        accessibility(raw, &directory.join(format!("{stem}-a11y.json")), cx)?;
                        return Err(io::Error::other(format!("Missing {action} in {name}")).into());
                    }
                    cx.background_executor().timer(POLL).await;
                }
                let stem = format!("settings-{}-{name}", scene.name);
                draw(raw, scene, Some(&directory.join(format!("{stem}.png"))), cx)?;
                let tree = accessibility(raw, &directory.join(format!("{stem}-a11y.json")), cx)?;
                require_settings_focus(&tree, heading)?;
                require_node(&tree, action)?;
                if node(&tree, "settings-shortcuts").is_some() {
                    return Err(
                        io::Error::other("Settings index is still mounted in the section").into(),
                    );
                }
                if name == "playback" {
                    require_node(&tree, "settings-show-advanced")?;
                    if node(&tree, "sound-playback-prefetch").is_some()
                        || node(&tree, "settings-playback-fallback").is_some()
                    {
                        return Err(io::Error::other(
                            "Technical playback policies are in the main section",
                        )
                        .into());
                    }
                    activate_control(raw, "settings-show-advanced", cx)?;
                    let advanced = route_tree(raw, cx)?;
                    require_node(&advanced, "sound-playback-prefetch")?;
                    require_node(&advanced, "settings-playback-fallback")?;
                    activate_control(raw, "settings-back", cx)?;
                    require_settings_focus(&route_tree(raw, cx)?, "settings-show-advanced")?;
                }
                if name == "downloads" && scene.height < 500.0 {
                    verify_download_tab_order(raw, cx)?;
                }
                activate_control(raw, "settings-back", cx)?;
                draw(raw, scene, None, cx)?;
                require_settings_focus(&route_tree(raw, cx)?, &shortcut)?;
            }
            let focus = accessibility(
                raw,
                &directory.join(format!("settings-{}-keyboard-a11y.json", scene.name)),
                cx,
            )?;
            require_settings_focus(&focus, "settings-updates-heading-shortcut")?;
            draw(
                raw,
                scene,
                Some(&directory.join(format!("settings-{}-keyboard.png", scene.name))),
                cx,
            )?;
            for (_, heading, _) in ROUTES[..ROUTES.len() - 1].iter().rev() {
                let key = Keystroke::parse("shift-tab")?;
                raw.update(cx, |_, window, cx| {
                    window.dispatch_keystroke(key.clone(), cx);
                    window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
                })?;
                require_settings_focus(&route_tree(raw, cx)?, &format!("{heading}-shortcut"))?;
            }
            if language == "ru" && index + 1 == SETTINGS_SCENES.len() {
                select_english_from_profile(raw, cx).await?;
            }
            raw.update(cx, |_, window, _| window.remove_window())?;
        }
    }
    Ok(())
}

fn capture_index(
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let stem = format!("settings-{}-index", scene.name);
    draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
    let tree = accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
    require_node(&tree, "settings-title")?;
    for (_, heading, _) in ROUTES {
        let shortcut = require_node(&tree, &format!("{heading}-shortcut"))?;
        if shortcut["aria"]["role"] != "Button"
            || shortcut["aria"]["label"].as_str().is_none_or(str::is_empty)
        {
            return Err(io::Error::other(format!(
                "No accessible name or button role for {heading}"
            ))
            .into());
        }
    }
    Ok(tree)
}

async fn open_profile_for_capture(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<Value> {
    open_section(raw, "settings-backup-shortcut", cx)?;
    let deadline = Instant::now() + HOME_TIMEOUT;
    loop {
        let tree = route_tree(raw, cx)?;
        if node(&tree, "settings-profile-display-name").is_some()
            && node(&tree, "settings-language-en").is_some()
        {
            require_settings_focus(&tree, "settings-backup")?;
            return Ok(tree);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Profile settings did not finish opening").into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

async fn select_english_from_profile(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<()> {
    let english = "settings-language-en";
    open_profile_for_capture(raw, cx).await?;
    activate_control(raw, english, cx)?;
    let deadline = Instant::now() + HOME_TIMEOUT;
    loop {
        let tree = route_tree(raw, cx)?;
        if node(&tree, english).is_some_and(|choice| choice["aria"]["selected"] == true)
            && require_node(&tree, "settings-backup")?["aria"]["label"] == "Profile"
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("Could not switch settings to English").into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

async fn activate_ready_setting(
    raw: AnyWindowHandle,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    wait_for_ready_setting(raw, id, cx).await?;
    activate_control(raw, id, cx)
}

async fn wait_for_ready_setting(
    raw: AnyWindowHandle,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + HOME_TIMEOUT;
    loop {
        let tree = route_tree(raw, cx)?;
        if node(&tree, id)
            .and_then(|control| control["aria"]["on_action"].as_array())
            .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!("Setting did not become available: {id}")).into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

async fn submit_profile_name(
    raw: AnyWindowHandle,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let input = "settings-profile-display-name";
    open_profile_for_capture(raw, cx).await?;
    activate_control(raw, input, cx)?;
    require_settings_focus(&route_tree(raw, cx)?, input)?;
    let select_all = Keystroke::parse("ctrl-a")?;
    raw.update(cx, |_, window, cx| {
        window.dispatch_keystroke(select_all, cx);
        for character in name.chars() {
            let character = character.to_string();
            window.dispatch_keystroke(
                Keystroke {
                    key: character.clone(),
                    key_char: Some(character),
                    ..Default::default()
                },
                cx,
            );
        }
    })?;
    let tree = route_tree(raw, cx)?;
    let value = &require_node(&tree, input)?["aria"]["value"];
    if value != name {
        return Err(
            io::Error::other(format!("Expected profile draft {name:?}, found {value}")).into(),
        );
    }
    activate_ready_setting(raw, "settings-profile-save-name", cx).await
}

fn verify_download_tab_order(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<()> {
    let order = [
        "settings-downloads-folder",
        "settings-download-rate-0",
        "settings-download-rate-1",
        "settings-download-rate-4",
        "acq-quality-preference-0",
        "settings-audio-download-jellyfin",
        "settings-audio-download-soundcloud",
    ];
    let order = order.map(|id| format!("Name({id:?})"));
    let mut next = 0;
    let tree = route_tree(raw, cx)?;
    let tab_stops = tree["frame"]["tab_stop_count"].as_u64().unwrap_or(64);
    for _ in 0..tab_stops {
        let key = Keystroke::parse("tab")?;
        raw.update(cx, |_, window, cx| {
            window.dispatch_keystroke(key.clone(), cx);
            window.dispatch_event(KeyUpEvent { keystroke: key }.to_platform_input(), cx);
        })?;
        let tree = route_tree(raw, cx)?;
        let current = tree["gpui_focus"]
            .as_str()
            .and_then(|focus| tree["nodes"][focus]["element_id"].as_str());
        if current == Some(order[next].as_str()) {
            next += 1;
            if next == order.len() {
                return Ok(());
            }
        } else if current.is_some_and(|current| order.iter().any(|id| id == current)) {
            return Err(io::Error::other(format!(
                "Download Tab order reached {current:?} before {}",
                order[next]
            ))
            .into());
        }
    }
    Err(io::Error::other(format!("Cannot reach {} with Tab", order[next])).into())
}

async fn capture_profile_actions(
    output: &Path,
    profile_directory: &Path,
    high_contrast: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let scene = SETTINGS_SCENES[0];
    let window = open_settings(scene, true, high_contrast, cx).await?;
    let raw = AnyWindowHandle::from(window);
    submit_profile_name(raw, "studio", cx).await?;
    let updated = settings_save_frame(
        window,
        scene,
        output,
        "settings-profile-edit",
        SAVE_SAVED,
        cx,
    )
    .await?;
    require_settings_focus(&updated, "settings-profile-display-name")?;
    for (shortcut, action, artifact) in [
        (
            "settings-appearance-shortcut",
            "settings-interface-large",
            "settings-interface-large",
        ),
        (
            "settings-library-shortcut",
            "settings-library-auto-refresh",
            "settings-library-manual",
        ),
        (
            "settings-downloads-shortcut",
            "settings-download-rate-1",
            "settings-download-speed",
        ),
    ] {
        open_section(raw, shortcut, cx)?;
        activate_ready_setting(raw, action, cx).await?;
        settings_save_frame(window, scene, output, artifact, SAVE_SAVED, cx).await?;
    }
    let database = rusqlite::Connection::open(profile_directory.join("mediadeka.sqlite3"))?;
    let saved: (String, bool, u8, u8) = database.query_row(
        "SELECT display_name, auto_refresh, download_mib_per_second, interface_size FROM profile_preferences",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    if saved != ("studio".into(), false, 1, 115) {
        return Err(io::Error::other(format!("Unexpected saved preferences: {saved:?}")).into());
    }
    database.execute_batch(
        "CREATE TRIGGER reject_rate BEFORE UPDATE OF download_mib_per_second ON profile_preferences
         BEGIN SELECT RAISE(ABORT, 'rate write rejected'); END;
         CREATE TRIGGER reject_name BEFORE UPDATE OF display_name ON profile_preferences
         BEGIN SELECT RAISE(ABORT, 'name write rejected'); END;",
    )?;
    activate_ready_setting(raw, "settings-download-rate-4", cx).await?;
    settings_save_frame(
        window,
        scene,
        output,
        "settings-profile-rate-rejected",
        SAVE_FAILED,
        cx,
    )
    .await?;
    open_section(raw, "settings-appearance-shortcut", cx)?;
    activate_ready_setting(raw, "settings-interface-small", cx).await?;
    settings_save_frame(
        window,
        scene,
        output,
        "settings-profile-partial-write",
        SAVE_FAILED,
        cx,
    )
    .await?;
    let size: u8 = database.query_row(
        "SELECT interface_size FROM profile_preferences",
        [],
        |row| row.get(0),
    )?;
    if size != 90 {
        return Err(io::Error::other(
            "A failed download setting prevented an independent preference from saving",
        )
        .into());
    }
    submit_profile_name(raw, "mix", cx).await?;
    settings_save_frame(
        window,
        scene,
        output,
        "settings-profile-name-rejected",
        SAVE_FAILED,
        cx,
    )
    .await?;
    activate_control(raw, "home-page", cx)?;
    activate_control(raw, "home-settings", cx)?;
    let reopened = open_profile_for_capture(raw, cx).await?;
    if require_node(&reopened, "settings-profile-display-name")?["aria"]["value"] != "mix" {
        return Err(io::Error::other(
            "The failed profile name draft was lost on reopening settings",
        )
        .into());
    }
    database.execute_batch("DROP TRIGGER reject_rate; DROP TRIGGER reject_name;")?;
    activate_ready_setting(raw, SAVE_RETRY, cx).await?;
    let restored = settings_save_frame(
        window,
        scene,
        output,
        "settings-profile-retry",
        SAVE_SAVED,
        cx,
    )
    .await?;
    require_settings_focus(&restored, "settings-backup")?;
    let retried: (String, u8, u8) = database.query_row(
        "SELECT display_name, download_mib_per_second, interface_size FROM profile_preferences",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if retried != ("mix".into(), 4, 90) {
        return Err(io::Error::other(format!("Retry lost a preference: {retried:?}")).into());
    }
    open_section(raw, "settings-updates-heading-shortcut", cx)?;
    activate_control(raw, "settings-show-diagnostics", cx)?;
    let stem = "settings-diagnostics-route";
    draw(raw, scene, Some(&output.join(format!("{stem}.png"))), cx)?;
    let tree = accessibility(raw, &output.join(format!("{stem}-a11y.json")), cx)?;
    require_settings_focus(&tree, "settings-advanced-heading")?;
    require_node(&tree, "settings-open-diagnostics")?;
    activate_control(raw, "home-page", cx)?;
    activate_control(raw, "home-downloads", cx)?;
    require_node(&route_tree(raw, cx)?, "settings-downloads")?;
    activate_control(raw, "workspace-back", cx)?;
    require_node(&route_tree(raw, cx)?, "home-title")?;
    raw.update(cx, |_, window, _| window.remove_window())?;
    capture_compact_retry(output, &database, high_contrast, cx).await
}

async fn capture_compact_retry(
    output: &Path,
    database: &rusqlite::Connection,
    high_contrast: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let scene = SETTINGS_SCENES[1];
    let window = open_settings(scene, true, high_contrast, cx).await?;
    let raw = AnyWindowHandle::from(window);
    database.execute_batch(
        "CREATE TRIGGER reject_compact_name BEFORE UPDATE OF display_name ON profile_preferences
         BEGIN SELECT RAISE(ABORT, 'compact name write rejected'); END;",
    )?;
    submit_profile_name(raw, "compact", cx).await?;
    let error = "settings-profile-compact-error";
    settings_save_frame(window, scene, output, error, SAVE_FAILED, cx).await?;
    wait_for_ready_setting(raw, SAVE_RETRY, cx).await?;
    focus_control(raw, SAVE_RETRY, cx)?;
    draw(raw, scene, Some(&output.join(format!("{error}.png"))), cx)?;
    let tree = accessibility(raw, &output.join(format!("{error}-a11y.json")), cx)?;
    require_settings_focus(&tree, SAVE_RETRY)?;
    let position = window.update(cx, |view, _, _| {
        let target = view.settings_retry_bounds_for_capture();
        let viewport = view.home_scroll_bounds_for_capture();
        viewport.contains(&target.center()).then(|| target.center())
    })?;
    let position =
        position.ok_or_else(|| io::Error::other("Retry is outside the compact viewport"))?;
    database.execute_batch("DROP TRIGGER reject_compact_name;")?;
    click(raw, MouseButton::Left, position, cx)?;
    let saved = settings_save_frame(
        window,
        scene,
        output,
        "settings-profile-compact-retry",
        SAVE_SAVED,
        cx,
    )
    .await?;
    require_settings_focus(&saved, "settings-backup")?;
    let name: String = database.query_row(
        "SELECT display_name FROM profile_preferences WHERE id = 1",
        [],
        |row| row.get(0),
    )?;
    if name != "compact" {
        return Err(io::Error::other(format!(
            "Compact retry did not persist the edited name: {name:?}"
        ))
        .into());
    }
    raw.update(cx, |_, window, _| window.remove_window())?;
    Ok(())
}

async fn capture_section_jump(
    _window: WindowHandle<MainView>,
    raw: AnyWindowHandle,
    scene: Scene,
    output: &Path,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for (heading, capture) in [
        ("settings-updates-heading", "updates-jump"),
        ("settings-connections", "jump"),
    ] {
        open_section(raw, &format!("{heading}-shortcut"), cx)?;
        let prefix = format!("settings-{}-{capture}", scene.name);
        draw(raw, scene, Some(&output.join(format!("{prefix}.png"))), cx)?;
        let tree = accessibility(raw, &output.join(format!("{prefix}.json")), cx)?;
        require_settings_focus(&tree, heading)?;
    }
    Ok(())
}

async fn wait_for_page_settings(raw: AnyWindowHandle, cx: &mut AsyncApp) -> gpui::Result<()> {
    let deadline = Instant::now() + HOME_TIMEOUT;
    loop {
        let tree = raw
            .update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json()
            })?
            .ok_or_else(|| io::Error::other("GPUI не построил дерево настроек."))?;
        let tree: Value = serde_json::from_str(&tree)?;
        if node(&tree, "settings-sound-download-loading").is_none()
            && node(&tree, "settings-genius-loading").is_none()
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("GPUI не завершил чтение настроек страницы.").into());
        }
        cx.background_executor().timer(POLL).await;
    }
}

async fn capture_listening_settings(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    restore: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    activate_accessibility(raw, cx)?;
    window.update(cx, |view, _, cx| {
        view.load_listening_integrations_for_capture(cx)
    })?;
    wait_for_preferences(window, cx).await?;
    open_section(raw, "settings-connections-shortcut", cx)?;
    draw(raw, scene, None, cx)?;

    if !restore {
        let tree = integration_frame(window, scene, output, "default", "settings-discord", cx)?;
        require_discord_id(&tree, DISCORD_BUILT_IN_ID)?;
        for id in [DISCORD, LASTFM, LISTENBRAINZ] {
            require_switch(&tree, id, false)?;
        }

        activate_control(raw, DISCORD, cx)?;
        wait_for_preferences(window, cx).await?;
        let tree = integration_frame(
            window,
            scene,
            output,
            "discord-enabled",
            "settings-discord",
            cx,
        )?;
        require_switch(&tree, DISCORD, true)?;
        require_discord_id(&tree, DISCORD_BUILT_IN_ID)?;

        submit_discord_id(window, scene, "42", cx).await?;
        let tree = integration_frame(
            window,
            scene,
            output,
            "discord-override",
            "settings-discord",
            cx,
        )?;
        require_discord_id(&tree, "42")?;
        activate_control(raw, "settings-discord-use-default", cx)?;
        wait_for_preferences(window, cx).await?;
        let tree = integration_frame(
            window,
            scene,
            output,
            "discord-reset",
            "settings-discord",
            cx,
        )?;
        require_switch(&tree, DISCORD, true)?;
        require_discord_id(&tree, DISCORD_BUILT_IN_ID)?;
        let field = require_node(&tree, "settings-discord-application-id")?;
        if !tree["gpui_focus"]
            .as_str()
            .is_some_and(|focus| tree["nodes"][focus]["element_id"] == field["element_id"])
        {
            return Err(io::Error::other("GPUI: сброс ID Discord не вернул фокус в поле.").into());
        }
        submit_discord_id(window, scene, "42", cx).await?;

        activate_control(raw, LASTFM, cx)?;
        wait_for_preferences(window, cx).await?;
        let tree = integration_frame(
            window,
            scene,
            output,
            "lastfm-enabled",
            "settings-lastfm",
            cx,
        )?;
        require_switch(&tree, DISCORD, true)?;
        require_switch(&tree, LASTFM, true)?;
        require_switch(&tree, LISTENBRAINZ, false)?;

        for id in [
            LISTENBRAINZ,
            LASTFM,
            "settings-discord-paused",
            "settings-discord-private",
        ] {
            activate_control(raw, id, cx)?;
            wait_for_preferences(window, cx).await?;
            draw(raw, scene, None, cx)?;
        }
    }

    let tree = integration_frame(window, scene, output, "configured", "settings-discord", cx)?;
    require_discord_id(&tree, "42")?;
    require_switch(&tree, LASTFM, false)?;
    for id in [
        DISCORD,
        LISTENBRAINZ,
        "settings-discord-paused",
        "settings-discord-private",
    ] {
        require_switch(&tree, id, true)?;
    }
    if !require_node(&tree, "settings-listenbrainz-status")?["aria"]["label"]
        .as_str()
        .is_some_and(|label| label.contains("Отправка истории включится после подключения"))
    {
        return Err(io::Error::other("ListenBrainz не объясняет ожидание подключения.").into());
    }
    if scene.height < 500. {
        integration_frame(window, scene, output, "discord", "settings-discord", cx)?;
    }

    const MASKED_DRAFT: &str = "draft-mask-check";
    for (service, fields) in [
        ("lastfm", &["key", "secret"][..]),
        ("listenbrainz", &["token"][..]),
    ] {
        activate_control(raw, &format!("settings-{service}-connect"), cx)?;
        window.update(cx, |view, _, cx| {
            view.enter_scrobble_drafts_for_capture(MASKED_DRAFT, cx)
        })?;
        draw(raw, scene, None, cx)?;
        let target = format!("settings-{service}-form");
        let tree = integration_frame(
            window,
            scene,
            output,
            &format!("{service}-form"),
            &target,
            cx,
        )?;
        if service == "listenbrainz" {
            let aria = &require_node(&tree, LISTENBRAINZ_GET_TOKEN)?["aria"];
            if aria["role"] != "Button" || aria["disabled"] == true {
                return Err(io::Error::other("GPUI: кнопка получения токена недоступна.").into());
            }
        } else if node(&tree, LISTENBRAINZ_GET_TOKEN).is_some() {
            return Err(
                io::Error::other("GPUI: ссылка ListenBrainz видна в форме Last.fm.").into(),
            );
        }
        for field in fields {
            let id = format!("settings-{service}-{field}");
            let aria = &require_node(&tree, &id)?["aria"];
            if aria["role"] != "PasswordInput"
                || aria["value"].as_str().is_some_and(|v| !v.is_empty())
            {
                return Err(io::Error::other(format!("Не замаскировано поле {id}.")).into());
            }
        }
        activate_control(raw, &format!("settings-{service}-cancel"), cx)?;
        draw(raw, scene, None, cx)?;
        let tree = raw.update(cx, |_, window, _| window.debug_a11y_tree_json())?;
        let tree: Value = serde_json::from_str(
            tree.as_deref()
                .ok_or_else(|| io::Error::other("Дерево GPUI отсутствует."))?,
        )?;
        if node(&tree, LISTENBRAINZ_GET_TOKEN).is_some() {
            return Err(
                io::Error::other("GPUI: ссылка ListenBrainz осталась после отмены.").into(),
            );
        }
        let focus = tree["gpui_focus"].as_str();
        let expected = format!("Name(\"settings-{service}-connect\")");
        if !focus.is_some_and(|id| tree["nodes"][id]["element_id"] == expected) {
            return Err(
                io::Error::other(format!("GPUI: отмена {service} не вернула фокус.")).into(),
            );
        }
    }
    println!(
        "GPUI: настройки Discord и два независимых скробблера, скрытые поля доступа ({})",
        scene.name
    );
    Ok(())
}

async fn submit_discord_id(
    window: WindowHandle<MainView>,
    scene: Scene,
    id: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let raw = AnyWindowHandle::from(window);
    open_section(raw, "settings-connections-shortcut", cx)?;
    window.update(cx, |view, window, cx| {
        view.enter_discord_id_for_capture(id, window, cx)
    })?;
    draw(raw, scene, None, cx)?;
    activate_control(raw, "settings-discord-save", cx)?;
    wait_for_preferences(window, cx).await?;
    draw(raw, scene, None, cx)
}

fn require_discord_id(tree: &Value, id: &str) -> gpui::Result<()> {
    let aria = &require_node(tree, "settings-discord-active-id")?["aria"];
    if !aria["label"]
        .as_str()
        .is_some_and(|label| label.ends_with(id))
        || node(tree, "settings-discord-use-default").is_some() != (id != DISCORD_BUILT_IN_ID)
    {
        return Err(io::Error::other(format!("GPUI: активный ID Discord не равен {id}.")).into());
    }
    Ok(())
}

async fn wait_for_preferences(
    window: WindowHandle<MainView>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let deadline = Instant::now() + HOME_TIMEOUT;
    while window.update(cx, |view, _, cx| {
        view.listening_integrations_busy_for_capture(cx)
    })? {
        if Instant::now() >= deadline {
            return Err(io::Error::other("GPUI: параметры интеграций не применились.").into());
        }
        cx.background_executor().timer(POLL).await;
    }
    Ok(())
}

fn integration_frame(
    window: WindowHandle<MainView>,
    scene: Scene,
    output: &Path,
    state: &str,
    target: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<Value> {
    let raw = AnyWindowHandle::from(window);
    draw(raw, scene, None, cx)?;
    let revealed = window.update(cx, |view, window, cx| {
        view.reveal_listening_integrations_for_capture(target, window, cx)
    })?;
    if !revealed {
        return Err(io::Error::other(format!("Не измерена область интеграции {target}.")).into());
    }
    draw(raw, scene, None, cx)?;
    let tree = raw
        .update(cx, |_, window, _| window.debug_a11y_tree_json())?
        .ok_or_else(|| io::Error::other("GPUI не построил дерево интеграций."))?;
    let tree: Value = serde_json::from_str(&tree)?;
    let fields: &[(&str, &str)] = match target {
        "settings-discord" => &[("settings-discord-application-id", "TextInput")],
        "settings-lastfm" => &[(LASTFM, "Switch")],
        "settings-listenbrainz" => &[(LISTENBRAINZ, "Switch")],
        "settings-lastfm-form" => &[
            ("settings-lastfm-key", "PasswordInput"),
            ("settings-lastfm-secret", "PasswordInput"),
        ],
        "settings-listenbrainz-form" => &[("settings-listenbrainz-token", "PasswordInput")],
        _ => {
            return Err(
                io::Error::other(format!("Неизвестная область интеграции {target}.")).into(),
            );
        }
    };
    let viewport = window.update(cx, |view, _, _| view.home_scroll_bounds_for_capture())?;
    let mut geometry = Vec::new();
    for &(id, role) in fields {
        let field = require_node(&tree, id)?;
        if field["aria"]["role"] != role {
            return Err(io::Error::other(format!("Неверная роль поля {id}: {field}.")).into());
        }
        let measured = if role == "Switch" { target } else { id };
        let bounds = window
            .update(cx, |view, window, _| {
                view.listening_integration_bounds_for_capture(measured, window)
            })?
            .ok_or_else(|| io::Error::other(format!("Не измерено поле {id}.")))?;
        if bounds.size.width <= gpui::px(0.)
            || bounds.size.height <= gpui::px(0.)
            || bounds.left() < viewport.left()
            || bounds.right() > viewport.right()
            || bounds.top() < viewport.top()
            || bounds.bottom() > viewport.bottom()
        {
            return Err(io::Error::other(format!(
                "Поле {id} вне области настроек над плеером: {bounds:?}, viewport {viewport:?}."
            ))
            .into());
        }
        geometry.push(serde_json::json!({
            "id": id,
            "role": role,
            "measured_target": measured,
            "bounds": [
                f32::from(bounds.left()), f32::from(bounds.top()),
                f32::from(bounds.right()), f32::from(bounds.bottom()),
            ],
        }));
    }
    let name = format!("integrations-{}-{state}", scene.name);
    draw(raw, scene, Some(&output.join(format!("{name}.png"))), cx)?;
    let path = output.join(format!("{name}-a11y.json"));
    let mut tree = accessibility(raw, &path, cx)?;
    tree["capture_geometry"] = serde_json::json!({
        "target": target,
        "viewport": [
            f32::from(viewport.left()), f32::from(viewport.top()),
            f32::from(viewport.right()), f32::from(viewport.bottom()),
        ],
        "fields": geometry,
    });
    fs::write(path, serde_json::to_vec_pretty(&tree)?)?;
    Ok(tree)
}

fn require_node<'a>(tree: &'a Value, id: &str) -> gpui::Result<&'a Value> {
    node(tree, id)
        .ok_or_else(|| io::Error::other(format!("В дереве GPUI отсутствует {id}.")).into())
}

fn require_switch(tree: &Value, id: &str, enabled: bool) -> gpui::Result<()> {
    let aria = &require_node(tree, id)?["aria"];
    let expected = if enabled { "True" } else { "False" };
    if aria["role"] != "Switch" || aria["toggled"] != expected {
        return Err(io::Error::other(format!("GPUI: состояние {id} не равно {expected}.")).into());
    }
    Ok(())
}
