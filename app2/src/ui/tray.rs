use async_channel::Receiver;
use gpui::Window;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux::Tray as PlatformTray;
#[cfg(target_os = "macos")]
use macos::Tray as PlatformTray;
#[cfg(windows)]
use windows::Tray as PlatformTray;

#[derive(Clone)]
#[cfg_attr(not(target_os = "linux"), derive(Copy, Eq, PartialEq))]
pub(super) enum TrayCommand {
    TogglePlayback,
    Previous,
    Next,
    Open,
    #[cfg(target_os = "linux")]
    OpenWithToken(String),
    Quit,
}

pub(super) struct Tray {
    _platform: PlatformTray,
}

impl Tray {
    pub(super) fn new(window: &Window) -> Result<(Self, Receiver<TrayCommand>), String> {
        let (commands, receiver) = async_channel::bounded(16);
        #[cfg(windows)]
        let platform = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};

            let handle =
                HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return Err("Не удалось получить окно Mediadeka для системного трея.".into());
            };
            PlatformTray::new(handle.hwnd.get() as _, commands)?
        };
        #[cfg(not(windows))]
        let platform = {
            let _ = window;
            PlatformTray::new(commands)?
        };
        Ok((
            Self {
                _platform: platform,
            },
            receiver,
        ))
    }
}
