#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    if let Some(code) = mediadeka::run_profile_backup_cli() {
        std::process::exit(code);
    }

    #[cfg(target_os = "linux")]
    {
        let mut arguments = std::env::args_os().skip(1);
        if arguments.next().as_deref() == Some(std::ffi::OsStr::new("--soundcloud-browser-helper"))
            && arguments.next().is_none()
        {
            if let Err(error) = mediadeka::run_linux_soundcloud_browser_helper() {
                eprintln!("{error}");
                std::process::exit(1);
            }
            return;
        }
    }

    mediadeka::run_desktop();
}
