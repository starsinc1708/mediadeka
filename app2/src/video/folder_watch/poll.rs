use std::{collections::HashMap, fs, io, path::{Path, PathBuf}, sync::atomic::AtomicBool, time::SystemTime};

use super::scan::{check_cancelled, indirect, is_poster, is_video};

type Stamp = (u64, SystemTime, Option<SystemTime>);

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
                if entry.file_name().to_string_lossy().starts_with('.') { continue; }
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    if !indirect(&fs::symlink_metadata(entry.path())?) {
                        directories.push(entry.path());
                    }
                } else if kind.is_file() && (is_video(&entry.path()) || is_poster(&entry.path())) {
                    let metadata = entry.metadata()?;
                    files.insert(entry.path(), (metadata.len(), metadata.modified()?, metadata.created().ok()));
                }
            }
        }
        Ok(Self(files))
    }

    pub(super) fn changed<'a>(&'a self, old: &'a Self) -> impl Iterator<Item=PathBuf> + 'a {
        let removed = old.0.keys().filter(|path| !self.0.contains_key(*path)).cloned();
        let observed = self.0.iter().filter(|(path, stamp)| old.0.get(*path) != Some(*stamp))
            .map(|(path, _)| path.clone());
        removed.chain(observed)
    }
}
