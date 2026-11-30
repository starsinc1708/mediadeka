#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process;

fn main() {
    #[cfg(target_os = "linux")]
    {
        let mut arguments = std::env::args_os().skip(1);
        if arguments.next().as_deref() == Some(std::ffi::OsStr::new("--soundcloud-browser-helper"))
            && arguments.next().is_none()
        {
            if mediadeka::run_linux_soundcloud_browser_helper().is_err() {
                eprintln!("Не удалось запустить окно входа SoundCloud.");
                process::exit(1);
            }
            return;
        }
    }

    mediadeka::application().run(|cx| {
        #[cfg(target_os = "macos")]
        mediadeka::install_macos_soundcloud_browser(cx);
        match mediadeka::open_main_window(cx) {
            Ok(_) => cx.activate(true),
            Err(error) => {
                eprintln!("Не удалось открыть окно Mediadeka: {error:#}");
                process::exit(1);
            }
        }
    });
}
