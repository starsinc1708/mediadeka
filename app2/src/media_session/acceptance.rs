//! Manual Windows 11 acceptance for the system media panel.
//!
//! Run with a disposable profile and a visible window:
//!
//! `MEDIADEKA_PROFILE_DIR=<temp dir> cargo test --locked --features capture --lib -- --ignored --nocapture media_session`
//!
//! The test drives the real player and reads the panel through the same
//! WinRT session manager the Windows shell uses. It also sends media keys
//! after minimizing the window. Windows 11 can filter synthetic media keys;
//! in that case the test falls back to the shell's WM_APPCOMMAND route,
//! which reaches the same button handler as a physical media key.

use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AsyncApp, BackgroundExecutor, WindowHandle};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    },
    Storage::Streams::{DataReader, IInputStream},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
                KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput, VIRTUAL_KEY,
                VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
            },
            WindowsAndMessaging::{SendMessageW, WM_APPCOMMAND},
        },
    },
    core::Interface as _,
};

use crate::ui::{
    CaptureLayout, MainView, application, open_capture_window_visible, seed_playlist_capture,
};

const ARTIST: &str = "Mediadeka";
const APPCOMMAND_MEDIA_NEXTTRACK: usize = 11;
const APPCOMMAND_MEDIA_PREVIOUSTRACK: usize = 12;
const APPCOMMAND_MEDIA_PLAY_PAUSE: usize = 14;
const APPCOMMAND_MEDIA_PAUSE: usize = 47;
const ARTWORK_A: &str = "https://i1.sndcdn.com/artworks-000321524016-jw118f-large.jpg";
const ARTWORK_B: &str = "https://i1.sndcdn.com/artworks-000308141235-7ep8lo-large.jpg";

#[test]
#[ignore = "requires Windows 11, WASAPI, an isolated MEDIADEKA_PROFILE_DIR and network for artwork"]
fn windows_media_panel_follows_the_player() {
    let profile =
        PathBuf::from(env::var_os("MEDIADEKA_PROFILE_DIR").expect("disposable profile directory"));
    let fixtures = profile.join("smtc-acceptance");
    fs::create_dir_all(&fixtures).unwrap();
    let first = fixtures.join("smtc-first.wav");
    let second = fixtures.join("smtc-second.wav");
    // Unique titles keep a session left by an earlier run from answering
    // for this one.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let titles = (
        format!("SMTC Marker A {}-{stamp}", std::process::id()),
        format!("SMTC Marker B {}-{stamp}", std::process::id()),
    );
    write_wave(&first, &titles.0, ARTIST);
    write_wave(&second, &titles.1, ARTIST);
    let playlist = seed_playlist_capture(&profile, &[first, second]).unwrap();

    let result: Arc<Mutex<Option<Result<(), String>>>> = Arc::new(Mutex::new(None));
    let destination = Arc::clone(&result);
    application().run(move |cx| {
        let window = open_capture_window_visible(
            cx,
            CaptureLayout {
                width: 1100.,
                height: 700.,
                reduced_motion: true,
            },
        )
        .unwrap();
        cx.spawn(async move |cx| {
            let check = run(window, playlist, titles, cx).await;
            *destination.lock().unwrap() = Some(check);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    result.lock().unwrap().take().unwrap().unwrap();
}

async fn run(
    view: WindowHandle<MainView>,
    playlist: i64,
    titles: (String, String),
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let executor = cx.background_executor().clone();
    executor.timer(Duration::from_millis(300)).await;
    view.update(cx, |view, window, cx| {
        view.open_local_playlist_for_capture(playlist, window, cx);
    })
    .map_err(|error| error.to_string())?;
    let start = Instant::now();
    loop {
        let status = view
            .update(cx, |view, _, _| view.playlist_status_for_capture())
            .map_err(|error| error.to_string())?;
        if matches!(status, Some(Ok(2))) {
            break;
        }
        if start.elapsed() > Duration::from_secs(10) {
            return Err(format!("плейлист не открылся: {status:?}"));
        }
        executor.timer(Duration::from_millis(100)).await;
    }

    // Two local tracks with different public covers, played through the same
    // queue command the playlist rows use.
    play_both(view, cx, playlist)?;
    let start = Instant::now();
    loop {
        let state = view
            .update(cx, |view, _, cx| {
                let (_, index, status, position) = view.playlist_state_for_capture(cx);
                (index, status, position)
            })
            .map_err(|error| error.to_string())?;
        if state.1 == "playing" {
            break;
        }
        if start.elapsed() > Duration::from_secs(15) {
            return Err(format!("воспроизведение не началось: {state:?}"));
        }
        executor.timer(Duration::from_millis(100)).await;
    }

    let session = wait_session(&titles.0, &executor, Duration::from_secs(10)).await?;
    assert_status(
        &session,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
    )
    .await?;
    let properties = media_properties(&session).await?;
    assert_eq!(properties.0, titles.0);
    assert_eq!(properties.1, ARTIST);
    let first_art = wait_thumbnail(&session, &executor, Duration::from_secs(20)).await?;
    assert!(is_image(&first_art), "панель отдала не изображение");

    // Pause and resume from the panel itself.
    if !session
        .TryPauseAsync()
        .map_err(debug)?
        .await
        .map_err(debug)?
    {
        return Err("панель не приняла команду паузы".into());
    }
    wait_for(
        view,
        cx,
        "пауза из панели",
        Duration::from_secs(5),
        |view, cx| view.playlist_state_for_capture(cx).2 == "paused",
    )
    .await?;
    wait_status(
        &session,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused,
        &executor,
        Duration::from_secs(5),
    )
    .await?;
    if !session
        .TryPlayAsync()
        .map_err(debug)?
        .await
        .map_err(debug)?
    {
        return Err("панель не приняла команду воспроизведения".into());
    }
    wait_for(
        view,
        cx,
        "воспроизведение из панели",
        Duration::from_secs(5),
        |view, cx| view.playlist_state_for_capture(cx).2 == "playing",
    )
    .await?;
    wait_status(
        &session,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        &executor,
        Duration::from_secs(5),
    )
    .await?;

    // The panel and the media keys must keep working while the window is
    // minimized.
    view.update(cx, |_, window, _| window.minimize_window())
        .map_err(|error| error.to_string())?;
    executor.timer(Duration::from_millis(500)).await;

    if !session
        .TrySkipNextAsync()
        .map_err(debug)?
        .await
        .map_err(debug)?
    {
        return Err("панель не приняла следующий трек".into());
    }
    wait_for(
        view,
        cx,
        "следующий трек из панели",
        Duration::from_secs(10),
        |view, cx| {
            view.playlist_state_for_capture(cx).1 == Some(1)
                && view.playlist_state_for_capture(cx).2 == "playing"
        },
    )
    .await?;
    let panel_next = wait_session(&titles.1, &executor, Duration::from_secs(10)).await?;
    wait_status(
        &panel_next,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        &executor,
        Duration::from_secs(5),
    )
    .await?;
    if !session
        .TrySkipPreviousAsync()
        .map_err(debug)?
        .await
        .map_err(debug)?
    {
        return Err("панель не приняла предыдущий трек".into());
    }
    wait_for(
        view,
        cx,
        "предыдущий трек из панели",
        Duration::from_secs(10),
        |view, cx| {
            view.playlist_state_for_capture(cx).1 == Some(0)
                && view.playlist_state_for_capture(cx).2 == "playing"
        },
    )
    .await?;
    let panel_previous = wait_session(&titles.0, &executor, Duration::from_secs(10)).await?;
    wait_status(
        &panel_previous,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        &executor,
        Duration::from_secs(5),
    )
    .await?;

    let hwnd = window_handle(view, cx)?;
    let path = press_until_paused(&session, &executor, hwnd).await?;
    eprintln!("медиаклавиша сработала через {path:?}");
    wait_for(
        view,
        cx,
        "медиаклавиша паузы",
        Duration::from_secs(5),
        |view, cx| view.playlist_state_for_capture(cx).2 == "paused",
    )
    .await?;
    wait_status(
        &session,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused,
        &executor,
        Duration::from_secs(5),
    )
    .await?;
    press_key(path, hwnd, VK_MEDIA_PLAY_PAUSE, APPCOMMAND_MEDIA_PLAY_PAUSE);
    wait_for(
        view,
        cx,
        "медиаклавиша воспроизведения",
        Duration::from_secs(5),
        |view, cx| view.playlist_state_for_capture(cx).2 == "playing",
    )
    .await?;

    // A media key switches the track; the panel must follow with new metadata
    // and the second cover.
    press_key(path, hwnd, VK_MEDIA_NEXT_TRACK, APPCOMMAND_MEDIA_NEXTTRACK);
    wait_for(
        view,
        cx,
        "следующий трек с медиаклавиши",
        Duration::from_secs(10),
        |view, cx| {
            view.playlist_state_for_capture(cx).1 == Some(1)
                && view.playlist_state_for_capture(cx).2 == "playing"
        },
    )
    .await?;
    let session_b = wait_session(&titles.1, &executor, Duration::from_secs(10)).await?;
    wait_status(
        &session_b,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        &executor,
        Duration::from_secs(5),
    )
    .await?;
    let second_art = wait_thumbnail(&session_b, &executor, Duration::from_secs(20)).await?;
    assert!(is_image(&second_art), "вторая обложка не дошла до панели");
    assert_ne!(first_art, second_art, "обложки треков не различаются");
    let controls = session_b
        .GetPlaybackInfo()
        .map_err(debug)?
        .Controls()
        .map_err(debug)?;
    assert!(
        !controls.IsNextEnabled().map_err(debug)?,
        "следующий трек не должен быть доступен на последней записи"
    );

    // The previous-track media key returns to the first entry.
    press_key(
        path,
        hwnd,
        VK_MEDIA_PREV_TRACK,
        APPCOMMAND_MEDIA_PREVIOUSTRACK,
    );
    wait_for(
        view,
        cx,
        "предыдущий трек с медиаклавиши",
        Duration::from_secs(10),
        |view, cx| {
            view.playlist_state_for_capture(cx).1 == Some(0)
                && view.playlist_state_for_capture(cx).2 == "playing"
        },
    )
    .await?;
    let restored = wait_session(&titles.0, &executor, Duration::from_secs(10)).await?;
    wait_status(
        &restored,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        &executor,
        Duration::from_secs(5),
    )
    .await?;

    // A switch made inside the app updates the panel as well.
    view.update(cx, |view, _, cx| {
        view.play_playlist_track_for_capture(1, cx)
    })
    .map_err(|error| error.to_string())?;
    wait_for(
        view,
        cx,
        "переключение из приложения",
        Duration::from_secs(10),
        |view, cx| {
            view.playlist_state_for_capture(cx).1 == Some(1)
                && view.playlist_state_for_capture(cx).2 == "playing"
        },
    )
    .await?;
    let switched = wait_session(&titles.1, &executor, Duration::from_secs(10)).await?;
    wait_status(
        &switched,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing,
        &executor,
        Duration::from_secs(5),
    )
    .await?;
    Ok(())
}

fn play_both(view: WindowHandle<MainView>, cx: &mut AsyncApp, playlist: i64) -> Result<(), String> {
    view.update(cx, |view, _, cx| {
        view.play_fluid_glass_transition_fixture_for_capture(playlist, ARTWORK_A, ARTWORK_B, cx)
    })
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

async fn wait_for(
    view: WindowHandle<MainView>,
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut ready: impl FnMut(&MainView, &gpui::App) -> bool,
) -> Result<(), String> {
    let executor = cx.background_executor().clone();
    let start = Instant::now();
    loop {
        let done = view
            .update(cx, |view, _, cx| ready(view, cx))
            .map_err(|error| error.to_string())?;
        if done {
            return Ok(());
        }
        if start.elapsed() > timeout {
            return Err(format!("{label}: плеер не пришёл в ожидаемое состояние"));
        }
        executor.timer(Duration::from_millis(25)).await;
    }
}

async fn wait_session(
    title: &str,
    executor: &BackgroundExecutor,
    timeout: Duration,
) -> Result<GlobalSystemMediaTransportControlsSession, String> {
    let start = Instant::now();
    loop {
        if let Ok(Some(session)) = session_for(title).await {
            return Ok(session);
        }
        if start.elapsed() > timeout {
            return Err(format!("панель Windows не показала трек «{title}»"));
        }
        executor.timer(Duration::from_millis(100)).await;
    }
}

pub(super) async fn session_for(
    title: &str,
) -> windows::core::Result<Option<GlobalSystemMediaTransportControlsSession>> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.await?;
    let sessions = manager.GetSessions()?;
    for index in 0..sessions.Size()? {
        let session = sessions.GetAt(index)?;
        let Ok(operation) = session.TryGetMediaPropertiesAsync() else {
            continue;
        };
        let Ok(properties) = operation.await else {
            continue;
        };
        if properties.Title().is_ok_and(|current| current == title) {
            return Ok(Some(session));
        }
    }
    Ok(None)
}

pub(super) async fn media_properties(
    session: &GlobalSystemMediaTransportControlsSession,
) -> Result<(String, String), String> {
    let properties = session
        .TryGetMediaPropertiesAsync()
        .map_err(debug)?
        .await
        .map_err(debug)?;
    Ok((
        properties.Title().map_err(debug)?.to_string(),
        properties.Artist().map_err(debug)?.to_string(),
    ))
}

async fn wait_status(
    session: &GlobalSystemMediaTransportControlsSession,
    expected: GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    executor: &BackgroundExecutor,
    timeout: Duration,
) -> Result<(), String> {
    let start = Instant::now();
    loop {
        if playback_status(session)? == expected {
            return Ok(());
        }
        if start.elapsed() > timeout {
            return Err(format!(
                "панель не перешла в статус {expected:?} за {timeout:?}"
            ));
        }
        executor.timer(Duration::from_millis(100)).await;
    }
}

async fn assert_status(
    session: &GlobalSystemMediaTransportControlsSession,
    expected: GlobalSystemMediaTransportControlsSessionPlaybackStatus,
) -> Result<(), String> {
    let actual = session
        .GetPlaybackInfo()
        .map_err(debug)?
        .PlaybackStatus()
        .map_err(debug)?;
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "панель сообщила статус {actual:?} вместо {expected:?}"
        ))
    }
}

async fn wait_thumbnail(
    session: &GlobalSystemMediaTransportControlsSession,
    executor: &BackgroundExecutor,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let start = Instant::now();
    loop {
        if let Some(bytes) = thumbnail(session).await
            && !bytes.is_empty()
        {
            return Ok(bytes);
        }
        if start.elapsed() > timeout {
            return Err("обложка не появилась в панели Windows".into());
        }
        executor.timer(Duration::from_millis(250)).await;
    }
}

async fn thumbnail(session: &GlobalSystemMediaTransportControlsSession) -> Option<Vec<u8>> {
    let properties = session.TryGetMediaPropertiesAsync().ok()?.await.ok()?;
    let reference = properties.Thumbnail().ok()?;
    let stream = reference.OpenReadAsync().ok()?.await.ok()?;
    let size = stream.Size().ok()?.min(8 << 20) as u32;
    if size == 0 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.cast::<IInputStream>().ok()?).ok()?;
    reader.LoadAsync(size).ok()?.await.ok()?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

async fn current_session_title() -> String {
    let Ok(operation) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return "нет менеджера".into();
    };
    let Ok(manager) = operation.await else {
        return "менеджер недоступен".into();
    };
    match manager.GetCurrentSession() {
        Ok(session) => match session.TryGetMediaPropertiesAsync() {
            Ok(operation) => operation
                .await
                .ok()
                .and_then(|properties| properties.Title().ok())
                .map(|title| title.to_string())
                .unwrap_or_default(),
            Err(_) => String::new(),
        },
        Err(_) => "нет".into(),
    }
}

async fn session_dump() -> String {
    let Ok(manager) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return "нет менеджера".into();
    };
    let Ok(manager) = manager.await else {
        return "менеджер недоступен".into();
    };
    let Ok(sessions) = manager.GetSessions() else {
        return "нет списка".into();
    };
    let mut lines = Vec::new();
    for index in 0..sessions.Size().unwrap_or(0) {
        let Ok(session) = sessions.GetAt(index) else {
            continue;
        };
        let title = match session.TryGetMediaPropertiesAsync() {
            Ok(operation) => operation
                .await
                .ok()
                .and_then(|properties| properties.Title().ok())
                .map(|title| title.to_string())
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        let status = session
            .GetPlaybackInfo()
            .ok()
            .and_then(|info| info.PlaybackStatus().ok())
            .map(|status| format!("{status:?}"))
            .unwrap_or_default();
        lines.push(format!("«{title}» {status}"));
    }
    lines.join("; ")
}

fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

fn press_media_key(key: VIRTUAL_KEY, variant: usize) {
    let scan = if key == VK_MEDIA_PLAY_PAUSE {
        0x22
    } else if key == VK_MEDIA_NEXT_TRACK {
        0x19
    } else {
        0
    };
    let (vk, scan, flags) = match variant {
        0 => (key, scan, KEYBD_EVENT_FLAGS(0)),
        1 => (key, scan, KEYEVENTF_EXTENDEDKEY),
        2 => (VIRTUAL_KEY(0), scan, KEYEVENTF_SCANCODE),
        3 => (
            VIRTUAL_KEY(0),
            scan,
            KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY,
        ),
        4 => (VIRTUAL_KEY(0), 0xE0 | scan, KEYEVENTF_SCANCODE),
        _ => (key, 0, KEYBD_EVENT_FLAGS(0)),
    };
    unsafe {
        SendInput(
            &[media_key_input(vk, scan, flags)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
    // Windows 11 can drop a media key whose release arrives in the same
    // input batch.
    std::thread::sleep(Duration::from_millis(40));
    unsafe {
        SendInput(
            &[media_key_input(vk, scan, flags | KEYEVENTF_KEYUP)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum KeyPath {
    Input(usize),
    AppCommand,
}

fn press_key(path: KeyPath, hwnd: isize, key: VIRTUAL_KEY, command: usize) {
    match path {
        KeyPath::Input(variant) => press_media_key(key, variant),
        KeyPath::AppCommand => send_appcommand(hwnd, command),
    }
}

async fn press_until_paused(
    session: &GlobalSystemMediaTransportControlsSession,
    executor: &BackgroundExecutor,
    hwnd: isize,
) -> Result<KeyPath, String> {
    for variant in 0..6 {
        press_media_key(VK_MEDIA_PLAY_PAUSE, variant);
        executor.timer(Duration::from_millis(700)).await;
        if playback_status(session)?
            == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
        {
            return Ok(KeyPath::Input(variant));
        }
    }
    send_appcommand(hwnd, APPCOMMAND_MEDIA_PAUSE);
    executor.timer(Duration::from_millis(700)).await;
    if playback_status(session)? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
    {
        return Ok(KeyPath::AppCommand);
    }
    Err(format!(
        "синтетическая медиаклавиша не сработала; сессии: {}; текущая: {}",
        session_dump().await,
        current_session_title().await
    ))
}

pub(super) fn playback_status(
    session: &GlobalSystemMediaTransportControlsSession,
) -> Result<GlobalSystemMediaTransportControlsSessionPlaybackStatus, String> {
    session
        .GetPlaybackInfo()
        .map_err(debug)?
        .PlaybackStatus()
        .map_err(debug)
}

fn window_handle(view: WindowHandle<MainView>, cx: &mut AsyncApp) -> Result<isize, String> {
    view.update(cx, |_, window, _| {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    })
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "у окна нет Win32-дескриптора".into())
}

fn send_appcommand(hwnd: isize, command: usize) {
    unsafe {
        SendMessageW(
            HWND(hwnd as *mut _),
            WM_APPCOMMAND,
            Some(WPARAM(hwnd as usize)),
            Some(LPARAM((command as isize) << 16)),
        );
    }
}

fn media_key_input(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn debug(error: windows::core::Error) -> String {
    error.message()
}

fn write_wave(path: &Path, title: &str, artist: &str) {
    let rate = 8_000u32;
    let samples = rate * 120;
    let data_bytes = samples * 2;
    let mut list = b"INFO".to_vec();
    for (id, value) in [(b"INAM", title), (b"IART", artist)] {
        let mut bytes = value.as_bytes().to_vec();
        bytes.push(0);
        let size = bytes.len() as u32;
        list.extend(id);
        list.extend(size.to_le_bytes());
        list.extend(&bytes);
        if size % 2 == 1 {
            list.push(0);
        }
    }
    let mut wave = b"RIFF".to_vec();
    wave.extend((36 + data_bytes + 8 + list.len() as u32).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(rate.to_le_bytes());
    wave.extend((rate * 2).to_le_bytes());
    wave.extend(2u16.to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(data_bytes.to_le_bytes());
    wave.extend((0..samples).flat_map(|sample| {
        let phase = f64::from(sample) * 220. * std::f64::consts::TAU / f64::from(rate);
        ((phase.sin() * 3_000.) as i16).to_le_bytes()
    }));
    wave.extend(b"LIST");
    wave.extend((list.len() as u32).to_le_bytes());
    wave.extend(list);
    fs::write(path, wave).unwrap();
}
