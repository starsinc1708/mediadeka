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

impl TrayCommand {
    fn label(&self) -> &'static str {
        match self {
            Self::TogglePlayback => crate::tr!("tray.play-pause"),
            Self::Previous => crate::tr!("player.label-previous"),
            Self::Next => crate::tr!("player.label-next"),
            Self::Open => crate::tr!("tray.open"),
            #[cfg(target_os = "linux")]
            Self::OpenWithToken(_) => crate::tr!("tray.open"),
            Self::Quit if cfg!(windows) => crate::tr!("tray.exit"),
            Self::Quit => crate::tr!("tray.quit"),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct TransportAvailability {
    pub(super) toggle: bool,
    pub(super) previous: bool,
    pub(super) next: bool,
}

impl TransportAvailability {
    pub(super) const ALL: Self = Self {
        toggle: true,
        previous: true,
        next: true,
    };

    fn allows(self, command: &TrayCommand) -> bool {
        match command {
            TrayCommand::TogglePlayback => self.toggle,
            TrayCommand::Previous => self.previous,
            TrayCommand::Next => self.next,
            _ => true,
        }
    }
}

pub(super) struct Tray {
    platform: PlatformTray,
}

impl Tray {
    pub(super) fn new(
        window: &Window,
        availability: TransportAvailability,
    ) -> Result<(Self, Receiver<TrayCommand>), String> {
        let (commands, receiver) = async_channel::bounded(16);
        #[cfg(windows)]
        let platform = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};

            let handle =
                HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return Err("Не удалось получить окно Mediadeka для системного трея.".into());
            };
            PlatformTray::new(handle.hwnd.get() as _, commands, availability)?
        };
        #[cfg(not(windows))]
        let platform = {
            let _ = window;
            PlatformTray::new(commands, availability)?
        };
        Ok((Self { platform }, receiver))
    }

    pub(super) fn set_transport_availability(&self, availability: TransportAvailability) {
        self.platform.set_transport_availability(availability);
    }
}
