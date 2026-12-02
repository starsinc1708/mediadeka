use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR,
        ERROR_OPERATION_ABORTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED,
        FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
    },
};

use crate::storage::FolderChange;

const BUFFER_BYTES: usize = 64 * 1024;

pub(super) enum WatchEvent {
    Quiet,
    Changed(Vec<(PathBuf, FolderChange)>),
    Overflow,
}

pub(super) struct DirectoryWatch {
    root: PathBuf,
    handle: HANDLE,
    event: HANDLE,
    buffer: Box<[u8; BUFFER_BYTES]>,
    overlapped: Box<OVERLAPPED>,
    pending: bool,
}

impl DirectoryWatch {
    pub(super) fn open(root: &Path) -> Option<Self> {
        let path: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if event.is_null() {
            unsafe { CloseHandle(handle) };
            return None;
        }
        let mut overlapped = Box::new(OVERLAPPED::default());
        overlapped.hEvent = event;
        let mut watch = Self {
            root: root.to_path_buf(),
            handle,
            event,
            buffer: Box::new([0; BUFFER_BYTES]),
            overlapped,
            pending: false,
        };
        watch.issue().ok()?;
        Some(watch)
    }

    pub(super) fn poll(&mut self) -> io::Result<WatchEvent> {
        if !self.pending {
            self.issue()?;
        }
        match unsafe { WaitForSingleObject(self.event, 0) } {
            WAIT_TIMEOUT => return Ok(WatchEvent::Quiet),
            WAIT_OBJECT_0 => {}
            _ => return Err(io::Error::last_os_error()),
        }
        let mut transferred = 0u32;
        let completed =
            unsafe { GetOverlappedResult(self.handle, &*self.overlapped, &mut transferred, 0) };
        if completed == 0 {
            let error = unsafe { GetLastError() };
            self.pending = false;
            self.issue()?;
            return match error {
                ERROR_NOTIFY_ENUM_DIR => Ok(WatchEvent::Overflow),
                ERROR_OPERATION_ABORTED => Ok(WatchEvent::Overflow),
                ERROR_IO_INCOMPLETE => Ok(WatchEvent::Quiet),
                _ => Err(io::Error::from_raw_os_error(error as i32)),
            };
        }
        self.pending = false;
        let changes = parse_changes(&self.buffer[..transferred as usize], &self.root);
        self.issue()?;
        if transferred == 0 {
            return Ok(WatchEvent::Overflow);
        }
        Ok(WatchEvent::Changed(changes))
    }

    fn issue(&mut self) -> io::Result<()> {
        unsafe { ResetEvent(self.event) };
        let buffer = self.buffer.as_mut_ptr().cast();
        let started = unsafe {
            ReadDirectoryChangesW(
                self.handle,
                buffer,
                BUFFER_BYTES as u32,
                1,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE,
                ptr::null_mut(),
                &mut *self.overlapped,
                None,
            )
        };
        if started != 0 {
            self.pending = true;
            return Ok(());
        }
        let error = unsafe { GetLastError() };
        if error == ERROR_IO_PENDING {
            self.pending = true;
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(error as i32))
        }
    }
}

impl Drop for DirectoryWatch {
    fn drop(&mut self) {
        unsafe {
            if self.pending {
                CancelIoEx(self.handle, &*self.overlapped);
                let mut transferred = 0;
                GetOverlappedResult(self.handle, &*self.overlapped, &mut transferred, 1);
            }
            CloseHandle(self.handle);
            CloseHandle(self.event);
        }
    }
}

#[repr(C)]
struct ChangeHeader {
    next: u32,
    action: u32,
    name_bytes: u32,
}

const HEADER_BYTES: usize = 12;

fn parse_changes(buffer: &[u8], root: &Path) -> Vec<(PathBuf, FolderChange)> {
    let mut changes = Vec::new();
    let mut offset = 0;
    while offset + HEADER_BYTES <= buffer.len() {
        let header =
            unsafe { ptr::read_unaligned(buffer.as_ptr().add(offset).cast::<ChangeHeader>()) };
        let name_start = offset + HEADER_BYTES;
        let name_bytes = header.name_bytes as usize;
        if !name_bytes.is_multiple_of(2) || name_start + name_bytes > buffer.len() {
            break;
        }
        let change = match header.action {
            FILE_ACTION_REMOVED | FILE_ACTION_RENAMED_OLD_NAME => Some(FolderChange::Removed),
            FILE_ACTION_ADDED | FILE_ACTION_MODIFIED | FILE_ACTION_RENAMED_NEW_NAME => {
                Some(FolderChange::Updated)
            }
            _ => None,
        };
        if let Some(change) = change {
            let units = unsafe {
                std::slice::from_raw_parts(
                    buffer.as_ptr().add(name_start).cast::<u16>(),
                    name_bytes / 2,
                )
            };
            let name = String::from_utf16_lossy(units);
            if !name.is_empty() {
                changes.push((root.join(name), change));
            }
        }
        if header.next == 0 {
            break;
        }
        let next = offset + header.next as usize;
        if next <= offset {
            break;
        }
        offset = next;
    }
    changes
}
