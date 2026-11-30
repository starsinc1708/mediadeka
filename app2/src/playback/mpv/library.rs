use std::ffi::{CStr, c_void};

#[cfg(windows)]
mod windows {
    use std::{os::windows::ffi::OsStrExt, ptr};

    use windows_sys::Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LoadLibraryExW,
        },
    };

    use super::{CStr, c_void};

    pub(crate) struct Library(HMODULE);

    impl Library {
        pub(crate) fn load() -> Result<Self, String> {
            let path = std::env::current_exe()
                .map_err(|_| "Не удалось определить путь к экземпляру Mediadeka.")?
                .with_file_name("libmpv-2.dll");
            let filename: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            // The absolute path is NUL-terminated. Dependency search excludes the
            // current directory and PATH unless the system loader already trusts it.
            let handle = unsafe {
                LoadLibraryExW(
                    filename.as_ptr(),
                    ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            };
            if handle.is_null() {
                return Err("Не удалось загрузить libmpv-2.dll из папки Mediadeka.".into());
            }
            Ok(Self(handle))
        }

        pub(crate) fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // The caller casts the resolved address to the function type from client.h.
            unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }
                .map(|symbol| symbol as *mut c_void)
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            // This owns the reference returned by LoadLibraryExW.
            unsafe { FreeLibrary(self.0) };
        }
    }
}

#[cfg(unix)]
mod unix {
    use std::{env, ffi::OsStr, path::PathBuf};

    use libloading::os::unix::{Library as Dylib, RTLD_LOCAL, RTLD_NOW};

    use super::{CStr, c_void};

    #[cfg(target_os = "macos")]
    const SONAME: &str = "libmpv.2.dylib";
    #[cfg(not(target_os = "macos"))]
    const SONAME: &str = "libmpv.so.2";

    #[cfg(target_os = "macos")]
    const BUNDLED: &str = "../Frameworks/libmpv.2.dylib";
    #[cfg(not(target_os = "macos"))]
    const BUNDLED: &str = SONAME;

    pub(crate) struct Library(Dylib);

    impl Library {
        pub(crate) fn load() -> Result<Self, String> {
            if let Some(path) = env::var_os("MEDIADEKA_LIBMPV_PATH") {
                let path = PathBuf::from(path);
                if !path.is_absolute() {
                    return Err("В MEDIADEKA_LIBMPV_PATH требуется абсолютный путь.".into());
                }
                return Self::open(path.as_os_str());
            }

            let executable = env::current_exe()
                .map_err(|_| "Не удалось определить путь к экземпляру Mediadeka.")?;
            let bundled = executable
                .parent()
                .ok_or("Недоступен каталог приложения Mediadeka.")?
                .join(BUNDLED);
            if bundled.exists() {
                return Self::open(bundled.as_os_str());
            }
            #[cfg(target_os = "macos")]
            if let Ok(library) = Self::open(OsStr::new("/opt/homebrew/opt/mpv/lib/libmpv.2.dylib"))
            {
                return Ok(library);
            }
            Self::open(OsStr::new(SONAME))
        }

        fn open(path: &OsStr) -> Result<Self, String> {
            // Use an explicit absolute path, or let the operating system resolve
            // the ABI-versioned filename for unpackaged developer builds.
            unsafe { Dylib::open(Some(path), RTLD_LOCAL | RTLD_NOW) }
                .map(Self)
                .map_err(|error| format!("Не удалось загрузить {SONAME}. {error}"))
        }

        pub(crate) fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // The returned address remains valid until the owning Library is dropped.
            unsafe { self.0.get::<*mut c_void>(name.to_bytes_with_nul()) }
                .ok()
                .map(|symbol| *symbol)
                .filter(|address| !address.is_null())
        }
    }
}

#[cfg(unix)]
pub(super) use unix::Library;
#[cfg(windows)]
pub(super) use windows::Library;
