use gpui::{App, Window};

#[derive(Clone, Copy)]
pub(super) enum Command {
    Minimize,
    ToggleMaximize,
}

#[cfg(windows)]
mod win32 {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{
                HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, PostMessageW, SC_MAXIMIZE, SC_MINIMIZE,
                SC_RESTORE, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SWP_NOACTIVATE,
                SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, SystemParametersInfoW, WM_SYSCOMMAND,
            },
        },
    };

    use super::{Command, Window};

    pub(super) fn hwnd(window: &Window) -> Option<HWND> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        Some(handle.hwnd.get() as HWND)
    }

    pub(super) fn dispatch(command: Command, window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        let operation = match command {
            Command::Minimize => SC_MINIMIZE,
            Command::ToggleMaximize if window.is_maximized() => SC_RESTORE,
            Command::ToggleMaximize => SC_MAXIMIZE,
        };
        // The HWND belongs to the live GPUI Window. Posting keeps Win32 window
        // callbacks out of the current GPUI update.
        unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, operation as usize, 0) };
    }

    pub(super) fn minimized(window: &Window) -> bool {
        hwnd(window).is_some_and(|handle| {
            // The handle is borrowed from the window for the duration of the query.
            unsafe { IsIconic(handle) != 0 }
        })
    }

    pub(super) fn topmost(window: &Window, enabled: bool) {
        let Some(handle) = hwnd(window) else { return };
        let insert_after = if enabled {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let _ = unsafe {
            SetWindowPos(
                handle,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }

    #[cfg(feature = "capture")]
    pub(super) fn topmost_for_capture(window: &Window) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongW, WS_EX_TOPMOST,
        };
        let Some(handle) = hwnd(window) else {
            return false;
        };
        let style = unsafe { GetWindowLongW(handle, GWL_EXSTYLE) };
        style & WS_EX_TOPMOST as i32 != 0
    }

    pub(super) fn reduced_motion() -> bool {
        let mut enabled = 1i32;
        // SPI_GETCLIENTAREAANIMATION writes a single BOOL to this local.
        let success = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            )
        };
        success != 0 && enabled == 0
    }

    pub(super) fn high_contrast() -> bool {
        let mut contrast = HIGHCONTRASTW {
            cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
            dwFlags: 0,
            lpszDefaultScheme: std::ptr::null_mut(),
        };
        // SPI_GETHIGHCONTRAST fills the initialized structure. Windows keeps
        // ownership of the returned scheme name; only the flags are needed.
        let success = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                (&mut contrast as *mut HIGHCONTRASTW).cast(),
                0,
            )
        };
        success != 0 && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    }
}

#[cfg(windows)]
pub(super) fn hide_window_border(window: &Window) -> i32 {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
    };

    let Some(handle) = win32::hwnd(window) else {
        return windows_sys::Win32::Foundation::E_HANDLE;
    };
    let color = DWMWA_COLOR_NONE;
    unsafe {
        DwmSetWindowAttribute(
            handle,
            DWMWA_BORDER_COLOR as u32,
            (&raw const color).cast(),
            std::mem::size_of_val(&color) as u32,
        )
    }
}

#[cfg(target_os = "linux")]
pub(super) fn hide_x11_frame(window: &Window) -> Option<()> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use x11rb::{
        protocol::xproto::{ConnectionExt, PropMode},
        wrapper::ConnectionExt as _,
        xcb_ffi::XCBConnection,
    };

    if !matches!(window.window_decorations(), gpui::Decorations::Server) {
        return None;
    }
    let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    let RawDisplayHandle::Xcb(display) = window.display_handle().ok()?.as_raw() else {
        return None;
    };
    let connection = unsafe {
        XCBConnection::from_raw_xcb_connection(display.connection?.as_ptr(), false).ok()?
    };
    let hints = connection
        .intern_atom(false, b"_MOTIF_WM_HINTS")
        .ok()?
        .reply()
        .ok()?
        .atom;
    const DECORATIONS: u32 = 1 << 1;
    connection
        .change_property32(
            PropMode::REPLACE,
            handle.window.get(),
            hints,
            hints,
            &[DECORATIONS, 0, 0, 0, 0],
        )
        .ok()?
        .check()
        .ok()
}

#[cfg(target_os = "macos")]
pub(super) fn hide_window_buttons(window: &Window) {
    use objc2_app_kit::{NSView, NSWindowButton};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    if let Some(window) = view.window() {
        for kind in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = window.standardWindowButton(kind) {
                button.setHidden(true);
            }
        }
    }
}

#[cfg(windows)]
pub(super) fn login_owner(window: &Window) -> isize {
    win32::hwnd(window).map_or(0, |handle| handle as isize)
}

#[cfg(not(windows))]
pub(super) fn login_owner(_: &Window) -> isize {
    0
}

pub(super) fn run(command: Command, window: &mut Window, _: &mut App) {
    #[cfg(windows)]
    win32::dispatch(command, window);

    #[cfg(not(windows))]
    match command {
        Command::Minimize => window.minimize_window(),
        Command::ToggleMaximize => window.zoom_window(),
    }
}

pub(super) fn minimized(window: &Window) -> bool {
    #[cfg(windows)]
    {
        win32::minimized(window)
    }
    #[cfg(not(windows))]
    {
        !window.is_visible()
    }
}

pub(super) fn topmost(window: &Window, enabled: bool) {
    #[cfg(windows)]
    {
        win32::topmost(window, enabled);
    }
    #[cfg(not(windows))]
    {
        let _ = (window, enabled);
    }
}

#[cfg(all(feature = "capture", windows))]
pub(super) fn topmost_for_capture(window: &Window) -> bool {
    win32::topmost_for_capture(window)
}

#[cfg(all(feature = "capture", not(windows)))]
pub(super) fn topmost_for_capture(window: &Window) -> bool {
    let _ = window;
    false
}

pub(super) fn reduced_motion() -> bool {
    #[cfg(windows)]
    {
        win32::reduced_motion()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(super) fn high_contrast() -> bool {
    #[cfg(windows)]
    {
        win32::high_contrast()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(all(test, windows))]
#[test]
fn repeated_high_contrast_queries_keep_the_windows_scheme_alive() {
    for _ in 0..32 {
        std::hint::black_box(high_contrast());
    }
}
