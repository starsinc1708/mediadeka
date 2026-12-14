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

    pub(super) const fn mpv_gapless(self) -> &'static CStr {
        if self.bypasses_dsp() { c"no" } else { c"weak" }
    }
}

pub(super) fn exclusive_backend(output: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        Some(output == "wasapi")
    }
    #[cfg(not(windows))]
    {
        let _ = output;
        None
    }
}

#[cfg(test)]
#[test]
fn exclusive_backend_is_confirmed_only_for_windows_wasapi() {
    #[cfg(windows)]
    {
        assert_eq!(exclusive_backend("wasapi"), Some(true));
        assert_eq!(exclusive_backend("coreaudio/lab"), Some(false));
    }
    #[cfg(not(windows))]
    {
        assert_eq!(exclusive_backend("pipewire/0"), None);
    }
}
