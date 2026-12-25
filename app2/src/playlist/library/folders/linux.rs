use std::{
    collections::HashMap,
    ffi::CString,
    fs, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
};

use crate::storage::FolderChange;

pub(crate) enum WatchEvent {
    Quiet,
    Changed(Vec<(PathBuf, FolderChange)>),
    Overflow,
}

pub(crate) struct DirectoryWatch {
    fd: OwnedFd,
    dirs: HashMap<i32, PathBuf>,
}

impl DirectoryWatch {
    pub(crate) fn open(root: &Path) -> Option<Self> {
        Self::try_open(root).ok()
    }

    fn try_open(root: &Path) -> io::Result<Self> {
        let root_key = CString::new(root.as_os_str().as_bytes())?;
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        let fs_type = unsafe {
            if libc::statfs(root_key.as_ptr(), info.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            info.assume_init().f_type as u64
        };
        if !matches!(
            fs_type,
            0xef53 | 0x58465342 | 0x9123683e | 0x01021994 | 0x794c7630 | 0x2fc12fc1 | 0xf2f52010
        ) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "poll network or unknown filesystem",
            ));
        }
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut watcher = Self {
            fd,
            dirs: HashMap::new(),
        };
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            if watcher.dirs.len() >= 8192 {
                return Err(io::Error::other("directory watch limit"));
            }
            let key = CString::new(dir.as_os_str().as_bytes())?;
            let mask = libc::IN_CREATE
                | libc::IN_CLOSE_WRITE
                | libc::IN_ATTRIB
                | libc::IN_DELETE
                | libc::IN_MOVED_FROM
                | libc::IN_MOVED_TO
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF
                | libc::IN_UNMOUNT
                | libc::IN_DONT_FOLLOW
                | libc::IN_ONLYDIR;
            let wd = unsafe { libc::inotify_add_watch(watcher.fd.as_raw_fd(), key.as_ptr(), mask) };
            if wd < 0 {
                return Err(io::Error::last_os_error());
            }
            let std::collections::hash_map::Entry::Vacant(slot) = watcher.dirs.entry(wd) else {
                continue;
            };
            slot.insert(dir.clone());
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    stack.push(entry.path());
                }
            }
        }
        Ok(watcher)
    }

    pub(crate) fn poll(&mut self) -> io::Result<WatchEvent> {
        let mut buf = [0u8; 32768];
        let mut paths = Vec::new();
        loop {
            let len =
                unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if len < 0 {
                let err = io::Error::last_os_error();
                match err.kind() {
                    io::ErrorKind::WouldBlock => break,
                    io::ErrorKind::Interrupted => continue,
                    _ => return Err(err),
                }
            }
            if len == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let mut events = &buf[..len as usize];
            while !events.is_empty() {
                let Some(header) = events.get(..16) else {
                    return Err(io::ErrorKind::InvalidData.into());
                };
                let wd = i32::from_ne_bytes([header[0], header[1], header[2], header[3]]);
                let mask = u32::from_ne_bytes([header[4], header[5], header[6], header[7]]);
                let n =
                    u32::from_ne_bytes([header[12], header[13], header[14], header[15]]) as usize;
                let Some(body) = events.get(16..16 + n) else {
                    return Err(io::ErrorKind::InvalidData.into());
                };
                events = &events[16 + n..];
                if mask
                    & (libc::IN_Q_OVERFLOW
                        | libc::IN_UNMOUNT
                        | libc::IN_IGNORED
                        | libc::IN_DELETE_SELF
                        | libc::IN_MOVE_SELF)
                    != 0
                    || mask & libc::IN_ISDIR != 0
                    || paths.len() >= 8192
                {
                    return Ok(WatchEvent::Overflow);
                }
                let Some(dir) = self.dirs.get(&wd) else {
                    return Ok(WatchEvent::Overflow);
                };
                let name =
                    std::ffi::OsStr::from_bytes(body.split(|&b| b == 0).next().unwrap_or_default());
                if !name.is_empty() {
                    let change = if mask & (libc::IN_DELETE | libc::IN_MOVED_FROM) != 0 {
                        FolderChange::Removed
                    } else {
                        FolderChange::Updated
                    };
                    paths.push((dir.join(name), change));
                }
            }
        }
        Ok(if paths.is_empty() {
            WatchEvent::Quiet
        } else {
            WatchEvent::Changed(paths)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watches_rename_and_requests_subtree_rebuild() {
        let temp = tempfile::tempdir().unwrap();
        let mut watcher = DirectoryWatch::open(temp.path()).unwrap();
        fs::write(temp.path().join("one.wav"), b"fixture").unwrap();
        fs::rename(temp.path().join("one.wav"), temp.path().join("two.wav")).unwrap();
        let WatchEvent::Changed(events) = watcher.poll().unwrap() else {
            panic!("missing rename events")
        };
        assert!(
            events
                .iter()
                .any(|(path, e)| path.ends_with("one.wav") && matches!(e, FolderChange::Removed))
        );
        assert!(
            events
                .iter()
                .any(|(path, e)| path.ends_with("two.wav") && matches!(e, FolderChange::Updated))
        );
        fs::create_dir(temp.path().join("album")).unwrap();
        assert!(matches!(watcher.poll().unwrap(), WatchEvent::Overflow));
    }
}
