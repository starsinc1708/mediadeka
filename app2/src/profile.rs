use std::{env, ffi::OsString, path::PathBuf};

pub(crate) const OVERRIDE: &str = "MEDIADEKA_PROFILE_DIR";

pub(crate) fn directory() -> Option<PathBuf> {
    directory_with(|name| env::var_os(name))
}

pub(crate) fn directory_with(read_var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let path = |name| {
        read_var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(directory) = path(OVERRIDE) {
        return Some(directory);
    }

    #[cfg(target_os = "linux")]
    let data_root = path("XDG_DATA_HOME")
        .filter(|root| root.is_absolute())
        .or_else(|| {
            path("HOME")
                .filter(|home| home.is_absolute())
                .map(|home| home.join(".local/share"))
        });
    #[cfg(target_os = "macos")]
    let data_root = path("HOME")
        .filter(|home| home.is_absolute())
        .map(|home| home.join("Library/Application Support"));
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let data_root = path("LOCALAPPDATA");

    data_root.map(|root| root.join("Mediadeka/app2"))
}
