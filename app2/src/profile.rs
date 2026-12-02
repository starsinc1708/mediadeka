use std::{env, ffi::OsString, path::PathBuf};

pub(crate) const OVERRIDE: &str = "MEDIADEKA_PROFILE_DIR";

#[cfg(not(test))]
pub(crate) fn directory() -> Option<PathBuf> {
    directory_with(|name| env::var_os(name))
}

#[cfg(test)]
pub(crate) fn directory() -> Option<PathBuf> {
    static PROFILE: std::sync::OnceLock<Option<tempfile::TempDir>> = std::sync::OnceLock::new();
    env::var_os(OVERRIDE)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            PROFILE
                .get_or_init(|| {
                    tempfile::Builder::new()
                        .prefix("mediadeka-tests-")
                        .tempdir()
                        .ok()
                })
                .as_ref()
                .map(|profile| profile.path().to_path_buf())
        })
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

#[cfg(test)]
mod tests {
    use std::{env, path::PathBuf, process::Command};

    use super::{OVERRIDE, directory, directory_with};

    #[test]
    fn unspecified_test_profile_never_uses_the_installed_profile() {
        const CHILD: &str = "MEDIADEKA_TEST_PROFILE_ROOT";
        const TEST: &str =
            "profile::tests::unspecified_test_profile_never_uses_the_installed_profile";
        if let Some(root) = env::var_os(CHILD) {
            let root = PathBuf::from(root).canonicalize().unwrap();
            let actual = directory().unwrap();
            assert_ne!(
                Some(actual.clone()),
                directory_with(|name| env::var_os(name))
            );
            assert!(actual.canonicalize().unwrap().starts_with(root));
            assert_eq!(directory(), Some(actual));
            return;
        }

        let scratch = tempfile::tempdir().unwrap();
        let output = Command::new(env::current_exe().unwrap())
            .args([TEST, "--exact", "--nocapture"])
            .env_remove(OVERRIDE)
            .env(CHILD, scratch.path())
            .env("TEMP", scratch.path())
            .env("TMP", scratch.path())
            .env("TMPDIR", scratch.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed; 0 failed"));
    }
}
