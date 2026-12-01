use std::{io, os::windows::ffi::OsStrExt, path::Path};

use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW,
        FindNextChangeNotification,
    },
    System::Threading::WaitForSingleObject,
};

pub(super) struct DirectoryWatch(HANDLE);

// Directory change notification handles are process-wide. The monitor owns the handle
// and accesses it serially, even when the background executor moves between threads.
unsafe impl Send for DirectoryWatch {}

impl DirectoryWatch {
    pub(super) fn open(root: &Path) -> Option<Self> {
        let path: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_SIZE;
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 1, filter) };
        (handle != INVALID_HANDLE_VALUE).then(|| Self(handle))
    }

    pub(super) fn changed(&self) -> io::Result<bool> {
        match unsafe { WaitForSingleObject(self.0, 0) } {
            WAIT_TIMEOUT => Ok(false),
            WAIT_OBJECT_0 if unsafe { FindNextChangeNotification(self.0) } != 0 => Ok(true),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for DirectoryWatch {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}
