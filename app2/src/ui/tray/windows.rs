use std::{
    cell::Cell,
    io::{self, Write},
    mem::size_of,
    ptr::null_mut,
    rc::Rc,
};

use async_channel::Sender;
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
            RECT, SetLastError, WPARAM,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETFOCUS,
                NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyMenu, DestroyWindow, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GWLP_USERDATA,
                GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, HMENU, IMAGE_ICON, IsIconic,
                IsWindow, LR_SHARED, LoadImageW, MF_GRAYED, MF_STRING, PostMessageW,
                RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
                SM_MENUDROPALIGNMENT, SW_RESTORE, SW_SHOW, SetForegroundWindow, SetMenuDefaultItem,
                SetWindowLongPtrW, ShowWindowAsync, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
                TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TPM_VERTICAL, TPMPARAMS, TrackPopupMenuEx, WM_APP,
                WM_CONTEXTMENU, WM_NCCREATE, WM_NCDESTROY, WM_NULL, WNDCLASSW, WS_EX_TOOLWINDOW,
                WS_POPUP,
            },
        },
    },
    core::PCWSTR,
    w,
};

use super::{TransportAvailability, TrayCommand};

const CLASS: PCWSTR = w!("Mediadeka.Tray");
const ICON_ID: u32 = 1;
const ICON_RESOURCE: PCWSTR = std::ptr::without_provenance(1);
const ICON_MESSAGE: u32 = WM_APP + 1;
const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;
const MENU_ITEMS: [(TrayCommand, PCWSTR); 5] = [
    (TrayCommand::Open, w!("Открыть Mediadeka")),
    (TrayCommand::TogglePlayback, w!("Воспроизвести / пауза")),
    (TrayCommand::Previous, w!("Предыдущий трек")),
    (TrayCommand::Next, w!("Следующий трек")),
    (TrayCommand::Quit, w!("Выход")),
];

pub(super) struct Tray {
    window: HWND,
    state: Rc<TrayWindow>,
}

struct TrayWindow {
    main: HWND,
    module: HINSTANCE,
    taskbar_created: u32,
    commands: Sender<TrayCommand>,
    availability: Cell<TransportAvailability>,
    registered: Cell<bool>,
    menu_open: Cell<bool>,
    alive: Cell<bool>,
}

impl Tray {
    pub(super) fn new(
        main: HWND,
        commands: Sender<TrayCommand>,
        availability: TransportAvailability,
    ) -> Result<Self, String> {
        let module = unsafe { GetModuleHandleW(PCWSTR::default()) };
        if module.is_null() {
            return Err(system_error("Не удалось найти ресурсы системного трея"));
        }
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if taskbar_created == 0 {
            return Err(system_error(
                "Не удалось подписаться на перезапуск панели задач",
            ));
        }
        register_class(module)?;
        let state = Rc::new(TrayWindow {
            main,
            module,
            taskbar_created,
            commands,
            availability: Cell::new(availability),
            registered: Cell::new(false),
            menu_open: Cell::new(false),
            alive: Cell::new(true),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                w!("Mediadeka"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                Rc::as_ptr(&state).cast(),
            )
        };
        if window.is_null() {
            return Err(system_error("Не удалось создать окно системного трея"));
        }
        let tray = Self { window, state };
        tray.state.add_icon(window)?;
        Ok(tray)
    }

    pub(super) fn set_transport_availability(&self, availability: TransportAvailability) {
        self.state.availability.set(availability);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.state.commands.close();
        if self.state.alive.get() {
            unsafe { DestroyWindow(self.window) };
        }
    }
}

impl TrayWindow {
    fn add_icon(&self, window: HWND) -> Result<(), String> {
        let icon = unsafe {
            LoadImageW(
                self.module,
                ICON_RESOURCE,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            )
        };
        if icon.is_null() {
            return Err(system_error("Не удалось загрузить значок Mediadeka"));
        }
        let mut data = icon_data(window);
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = ICON_MESSAGE;
        data.hIcon = icon;
        for (target, unit) in data.szTip.iter_mut().zip("Mediadeka".encode_utf16()) {
            *target = unit;
        }
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
            return Err("Windows не показала значок Mediadeka в системном трее.".into());
        }
        self.registered.set(true);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) } == 0 {
            self.remove_icon(window);
            return Err("Windows не подтвердила меню системного трея.".into());
        }
        Ok(())
    }

    fn remove_icon(&self, window: HWND) {
        if self.registered.replace(false) {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(window)) };
        }
    }

    fn dispatch(&self, command: TrayCommand) {
        if !self.alive.get()
            || self.commands.is_closed()
            || !self.availability.get().allows(&command)
        {
            return;
        }
        if command == TrayCommand::Open {
            restore(self.main);
        }
        if matches!(
            self.commands.try_send(command),
            Err(async_channel::TrySendError::Full(_))
        ) {
            let _ = writeln!(
                io::stderr().lock(),
                "Очередь команд системного трея Mediadeka занята."
            );
        }
    }

    fn show_menu(&self, window: HWND) {
        if self.menu_open.replace(true) {
            return;
        }
        let command = popup_command(window, self.availability.get());
        self.menu_open.set(false);
        if !self.alive.get() {
            return;
        }
        unsafe { PostMessageW(window, WM_NULL, 0, 0) };
        if let Some(command) = command {
            self.dispatch(command);
        } else {
            unsafe { Shell_NotifyIconW(NIM_SETFOCUS, &icon_data(window)) };
        }
    }
}

fn system_error(reason: &str) -> String {
    format!("{reason}. {}", io::Error::last_os_error())
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn register_class(module: HINSTANCE) -> Result<(), String> {
    let class = WNDCLASSW {
        hInstance: module,
        lpfnWndProc: Some(window_proc),
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(system_error(
            "Не удалось зарегистрировать окно системного трея",
        ));
    }
    Ok(())
}

fn bind_window(window: HWND, create: &CREATESTRUCTW) -> LRESULT {
    let state = create.lpCreateParams.cast::<TrayWindow>();
    if state.is_null() {
        return 0;
    }
    unsafe {
        SetLastError(0);
        if SetWindowLongPtrW(window, GWLP_USERDATA, state as isize) == 0 && GetLastError() != 0 {
            return 0;
        }
        Rc::increment_strong_count(state);
    }
    1
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        return bind_window(window, unsafe { &*(lparam as *const CREATESTRUCTW) });
    }
    let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const TrayWindow;
    if pointer.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    let state = unsafe {
        Rc::increment_strong_count(pointer);
        Rc::from_raw(pointer)
    };
    if message == WM_NCDESTROY {
        state.alive.set(false);
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            Rc::decrement_strong_count(pointer);
        }
        state.remove_icon(window);
    } else if message == state.taskbar_created {
        state.remove_icon(window);
        if let Err(error) = state.add_icon(window) {
            let _ = writeln!(io::stderr().lock(), "{error}");
        }
        return 0;
    } else if message == ICON_MESSAGE && state.registered.get() {
        let event = lparam as u32;
        if event >> 16 == ICON_ID {
            match event & 0xFFFF {
                WM_CONTEXTMENU => state.show_menu(window),
                NIN_SELECT | KEY_SELECT => state.dispatch(TrayCommand::Open),
                _ => {}
            }
        }
        return 0;
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

struct PopupMenu(HMENU);

impl Drop for PopupMenu {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DestroyMenu(self.0) };
        }
    }
}

fn popup_command(window: HWND, availability: TransportAvailability) -> Option<TrayCommand> {
    let menu = PopupMenu(unsafe { CreatePopupMenu() });
    if menu.0.is_null() {
        return None;
    }
    for (index, (command, label)) in MENU_ITEMS.iter().enumerate() {
        let flags = if availability.allows(command) {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        if unsafe { AppendMenuW(menu.0, flags, index + 1, *label) } == 0 {
            return None;
        }
    }
    unsafe { SetMenuDefaultItem(menu.0, 1, 0) };
    let identifier = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    };
    let mut bounds = RECT::default();
    let mut params = TPMPARAMS {
        cbSize: size_of::<TPMPARAMS>() as u32,
        ..Default::default()
    };
    let mut point = POINT::default();
    let align_right = unsafe { GetSystemMetrics(SM_MENUDROPALIGNMENT) } != 0;
    let exclusion: *const TPMPARAMS =
        if unsafe { Shell_NotifyIconGetRect(&identifier, &mut bounds) } >= 0 {
            point.x = if align_right {
                bounds.right
            } else {
                bounds.left
            };
            point.y = bounds.top;
            params.rcExclude = bounds;
            &params
        } else if unsafe { GetCursorPos(&mut point) } != 0 {
            std::ptr::null()
        } else {
            return None;
        };
    unsafe { SetForegroundWindow(window) };
    let alignment = if align_right {
        TPM_RIGHTALIGN
    } else {
        TPM_LEFTALIGN
    };
    let selected = unsafe {
        TrackPopupMenuEx(
            menu.0,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_VERTICAL | alignment,
            point.x,
            point.y,
            window,
            exclusion,
        )
    };
    MENU_ITEMS
        .get((selected as usize).checked_sub(1)?)
        .map(|(command, _)| *command)
}

fn restore(window: HWND) {
    if unsafe { IsWindow(window) } == 0 {
        return;
    }
    let show = if unsafe { IsIconic(window) } != 0 {
        SW_RESTORE
    } else {
        SW_SHOW
    };
    unsafe { ShowWindowAsync(window, show) };
    if unsafe { SetForegroundWindow(window) } == 0 {
        let flash = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd: window,
            dwFlags: FLASHW_TRAY,
            uCount: 3,
            dwTimeout: 0,
        };
        unsafe { FlashWindowEx(&flash) };
    }
}
