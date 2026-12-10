use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::SystemTime,
};

use super::scan::{check_cancelled, indirect, is_poster, visible_name};
use crate::model::video_file::is_video_file;

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

#[derive(Eq, PartialEq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    object: (u64, u64),
}

pub(super) struct Snapshot(HashMap<PathBuf, Stamp>);

impl Snapshot {
    pub(super) fn read(root: &Path, cancel: &AtomicBool) -> io::Result<Self> {
        let mut files = HashMap::new();
        let mut directories = vec![root.to_owned()];
        while let Some(dir) = directories.pop() {
            check_cancelled(cancel)?;
            for entry in fs::read_dir(dir)? {
                check_cancelled(cancel)?;
                let entry = entry?;
                if !visible_name(&entry.file_name()) {
                    continue;
                }
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    if !indirect(&fs::symlink_metadata(entry.path())?) {
                        directories.push(entry.path());
                    }
                } else if kind.is_file()
                    && (is_video_file(&entry.path()) || is_poster(&entry.path()))
                {
                    let metadata = entry.metadata()?;
                    files.insert(
                        entry.path(),
                        Stamp {
                            size: metadata.len(),
                            modified: metadata.modified()?,
                            created: metadata.created().ok(),
                            #[cfg(unix)]
                            object: (metadata.dev(), metadata.ino()),
                        },
                    );
                }
            }
        }
        Ok(Self(files))
    }

    pub(super) fn changed<'a>(&'a self, old: &'a Self) -> impl Iterator<Item = PathBuf> + 'a {
        let removed = old
            .0
            .keys()
            .filter(|path| !self.0.contains_key(*path))
            .cloned();
        let observed = self
            .0
            .iter()
            .filter(|(path, stamp)| old.0.get(*path) != Some(*stamp))
            .map(|(path, _)| path.clone());
        removed.chain(observed)
    }
}
