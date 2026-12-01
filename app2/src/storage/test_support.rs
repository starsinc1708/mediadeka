use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use super::Store;

const PROFILE: &str = "MEDIADEKA_MIX_SOURCE_PROFILE";

pub(crate) fn copy_profile() -> (tempfile::TempDir, Store) {
    let source = PathBuf::from(std::env::var_os(PROFILE).expect("saved profile directory"));
    let copy = tempfile::tempdir().unwrap();
    copy_database(&source, copy.path());
    let store = Store::open(copy.path()).unwrap();
    (copy, store)
}

pub(crate) fn copy_database(source: &Path, destination: &Path) {
    let destination = destination.join("mediadeka.sqlite3");
    let original = Connection::open_with_flags(
        source.join("mediadeka.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    original
        .execute("VACUUM INTO ?1", [destination.to_str().unwrap()])
        .unwrap();
}
