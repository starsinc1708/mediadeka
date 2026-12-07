use std::ffi::CStr;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutputMode {
    #[default]
    Shared,
    Exclusive,
    BitPerfect,
}

impl OutputMode {
    pub(crate) const fn exclusive(self) -> bool {
        matches!(self, Self::Exclusive | Self::BitPerfect)
    }

    pub(crate) const fn bypasses_dsp(self) -> bool {
        matches!(self, Self::BitPerfect)
    }

    pub(super) const fn mpv_exclusive(self) -> &'static CStr {
        if self.exclusive() { c"yes" } else { c"no" }
    }
}

pub(super) fn exclusive_backend(output: &str) -> bool {
    #[cfg(windows)]
    const BACKENDS: &[&str] = &["wasapi"];
    #[cfg(target_os = "macos")]
    const BACKENDS: &[&str] = &[];
    #[cfg(all(unix, not(target_os = "macos")))]
    const BACKENDS: &[&str] = &["alsa"];
    BACKENDS.contains(&output)
}
