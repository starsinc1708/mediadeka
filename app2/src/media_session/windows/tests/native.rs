use std::{
    io,
    num::NonZeroIsize,
    ptr::null_mut,
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime},
};

use raw_window_handle::Win32WindowHandle;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, MSG, PostThreadMessageW,
        TranslateMessage, WM_QUIT, WS_OVERLAPPEDWINDOW,
    },
};

use super::{super::Apartment, MediaCommand, MediaSnapshot, MediaState, snapshot, ticks};
use crate::media_session::{
    MediaSession,
    acceptance::{media_properties, playback_status, session_for},
};

const TIMEOUT: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(50);

#[test]
#[ignore = "uses the Windows desktop media session broker and a hidden HWND, with no audio"]
fn windows_media_panel_publishes_paused_snapshots_without_audio() {
    let _apartment = Apartment::initialize().unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(check_paused_panel());
}

async fn check_paused_panel() {
    let mut window = HiddenSession::new().unwrap();
    let mut track = snapshot(MediaState::Paused, 7.5, Some(99.));
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let first = format!("Mediadeka SMTC A {}-{stamp}", std::process::id());
    let second = format!("Mediadeka SMTC B {}-{stamp}", std::process::id());
    track.title = first.clone();

    window.media.update(Some(track.clone()));
    let session = tokio::time::timeout(TIMEOUT, wait_for_snapshot(&track))
        .await
        .expect("Windows did not enumerate the first paused snapshot");
    assert_eq!(
        media_properties(&session).await.unwrap(),
        (first.clone(), track.artist.clone())
    );
    let commands = window.media.commands();
    assert!(
        tokio::time::timeout(TIMEOUT, session.TrySkipNextAsync().unwrap())
            .await
            .unwrap()
            .unwrap()
    );
    assert_eq!(
        tokio::time::timeout(TIMEOUT, commands.recv())
            .await
            .unwrap(),
        Ok(MediaCommand::Next)
    );

    window.media.update(None);
    tokio::time::timeout(TIMEOUT, wait_for_clear(&first))
        .await
        .expect("Windows kept the cleared snapshot");
    track.title = second.clone();
    track.generation += 1;
    window.media.update(Some(track.clone()));
    tokio::time::timeout(TIMEOUT, wait_for_snapshot(&track))
        .await
        .expect("Windows did not enumerate the replacement paused snapshot");

    let finished = window.media.shutdown().unwrap();
    assert!(commands.is_closed());
    assert!(
        tokio::time::timeout(TIMEOUT, finished.recv())
            .await
            .unwrap()
            .is_err()
    );
    tokio::time::timeout(TIMEOUT, wait_for_clear(&second))
        .await
        .expect("Windows kept the snapshot after the worker stopped");
}

async fn wait_for_snapshot(track: &MediaSnapshot) -> GlobalSystemMediaTransportControlsSession {
    loop {
        if let Some(session) = session_for(&track.title).await.unwrap()
            && playback_status(&session).unwrap()
                == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused
            && session
                .GetTimelineProperties()
                .unwrap()
                .Position()
                .unwrap()
                .Duration
                == ticks(track.position)
        {
            return session;
        }
        tokio::time::sleep(POLL).await;
    }
}

async fn wait_for_clear(title: &str) {
    while session_for(title).await.unwrap().is_some() {
        tokio::time::sleep(POLL).await;
    }
}

struct HiddenSession {
    media: MediaSession,
    owner: u32,
    thread: Option<thread::JoinHandle<()>>,
}

impl HiddenSession {
    fn new() -> io::Result<Self> {
        let (ready, opened) = mpsc::channel();
        let thread = thread::spawn(move || {
            let raw = unsafe {
                CreateWindowExW(
                    0,
                    windows_sys::w!("STATIC"),
                    windows_sys::w!("Mediadeka SMTC test"),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    64,
                    64,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            let Some(hwnd) = NonZeroIsize::new(raw as isize) else {
                let _ = ready.send(Err(io::Error::last_os_error()));
                return;
            };
            let owner = unsafe { GetCurrentThreadId() };
            if ready
                .send(Ok((owner, Win32WindowHandle::new(hwnd))))
                .is_ok()
            {
                let mut message = MSG::default();
                while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
            unsafe { DestroyWindow(raw) };
        });
        let (owner, window) = opened.recv_timeout(TIMEOUT).map_err(io::Error::other)??;
        Ok(Self {
            media: MediaSession::new(Some(window.into())),
            owner,
            thread: Some(thread),
        })
    }
}

impl Drop for HiddenSession {
    fn drop(&mut self) {
        let finished = self.media.shutdown().unwrap();
        let expire = Instant::now() + TIMEOUT;
        while !finished.is_closed() && Instant::now() < expire {
            thread::sleep(POLL);
        }
        if finished.is_closed()
            && unsafe { PostThreadMessageW(self.owner, WM_QUIT, 0, 0) } != 0
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}
