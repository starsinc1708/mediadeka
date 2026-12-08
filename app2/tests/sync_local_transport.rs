use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

use tempfile::tempdir;

static PARTIALS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stored {
    Created,
    Duplicate,
    Conflict,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Manifest {
    generation: u64,
    epoch: u64,
    objects: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rollback {
    OlderGeneration,
    OlderEpoch,
}

struct LocalTarget {
    root: PathBuf,
}

impl LocalTarget {
    fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn put(&self, name: &str, bytes: &[u8]) -> io::Result<Stored> {
        object_name(name)?;
        let path = self.root.join(name);
        if path.is_file() {
            return Ok(compare(&fs::read(&path)?, bytes));
        }
        let partial = self.root.join(format!(
            ".{name}.{}.{}.part",
            std::process::id(),
            PARTIALS.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let stored = match fs::hard_link(&partial, &path) {
            Ok(()) => Stored::Created,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                compare(&fs::read(&path)?, bytes)
            }
            Err(error) => {
                let _ = fs::remove_file(&partial);
                return Err(error);
            }
        };
        let _ = fs::remove_file(&partial);
        Ok(stored)
    }

    fn get(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        object_name(name)?;
        match fs::read(self.root.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn names(&self) -> io::Result<Vec<String>> {
        let mut names: Vec<String> = fs::read_dir(&self.root)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        Ok(names)
    }
}

fn compare(current: &[u8], incoming: &[u8]) -> Stored {
    if current == incoming {
        Stored::Duplicate
    } else {
        Stored::Conflict
    }
}

fn object_name(name: &str) -> io::Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    if valid {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "object name is not an opaque target key",
        ))
    }
}

fn accept_manifest(previous: Option<&Manifest>, incoming: &Manifest) -> Result<(), Rollback> {
    let Some(previous) = previous else {
        return Ok(());
    };
    if incoming.epoch < previous.epoch {
        return Err(Rollback::OlderEpoch);
    }
    if incoming.epoch == previous.epoch && incoming.generation < previous.generation {
        return Err(Rollback::OlderGeneration);
    }
    Ok(())
}

#[test]
fn put_if_absent_is_idempotent_and_rejects_different_bytes() {
    let directory = tempdir().unwrap();
    let target = LocalTarget::open(directory.path().join("target")).unwrap();
    let object = "0195f4c2d7a97f4f9d0a6b5c4e3d2f10";
    assert_eq!(target.put(object, b"first").unwrap(), Stored::Created);
    assert_eq!(target.put(object, b"first").unwrap(), Stored::Duplicate);
    assert_eq!(target.put(object, b"second").unwrap(), Stored::Conflict);
    assert_eq!(target.get(object).unwrap().as_deref(), Some(&b"first"[..]));
    assert_eq!(target.names().unwrap(), vec![object.to_owned()]);
}

#[test]
fn object_names_stay_inside_the_target() {
    let directory = tempdir().unwrap();
    let target = LocalTarget::open(directory.path().join("target")).unwrap();
    for name in [
        "../escape",
        "a/b",
        "",
        ".hidden",
        "ключ",
        "a".repeat(129).as_str(),
    ] {
        assert!(target.put(name, b"bytes").is_err(), "{name}");
        assert!(target.get(name).is_err(), "{name}");
    }
    assert!(!directory.path().join("escape").exists());
    assert!(!directory.path().join("a").exists());
}

#[test]
fn partial_writes_stay_invisible_until_the_object_is_complete() {
    let directory = tempdir().unwrap();
    let target = LocalTarget::open(directory.path().join("target")).unwrap();
    let partial = directory.path().join("target/.pending.part");
    fs::write(&partial, b"half").unwrap();
    assert!(target.names().unwrap().is_empty());
    assert_eq!(target.put("pending", b"complete").unwrap(), Stored::Created);
    assert_eq!(target.names().unwrap(), vec!["pending".to_owned()]);
    assert_eq!(
        target.get("pending").unwrap().as_deref(),
        Some(&b"complete"[..])
    );
}

#[test]
fn concurrent_writers_create_one_object() {
    let directory = tempdir().unwrap();
    let target = std::sync::Arc::new(LocalTarget::open(directory.path().join("target")).unwrap());
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let target = std::sync::Arc::clone(&target);
            thread::spawn(move || target.put("0195f4c2-d7a9", b"same").unwrap())
        })
        .collect();
    let mut created = 0;
    for handle in handles {
        match handle.join().unwrap() {
            Stored::Created => created += 1,
            Stored::Duplicate => {}
            Stored::Conflict => panic!("identical writes must not conflict"),
        }
    }
    assert_eq!(created, 1);
    assert_eq!(target.names().unwrap(), vec!["0195f4c2-d7a9".to_owned()]);
}

#[test]
fn a_stale_manifest_is_detected_as_rollback() {
    let current = Manifest {
        generation: 7,
        epoch: 2,
        objects: vec!["a".to_owned()],
    };
    assert!(accept_manifest(None, &current).is_ok());
    assert!(accept_manifest(Some(&current), &current).is_ok());
    let newer = Manifest {
        generation: 8,
        epoch: 2,
        objects: vec!["a".to_owned()],
    };
    assert!(accept_manifest(Some(&current), &newer).is_ok());
    assert_eq!(
        accept_manifest(
            Some(&newer),
            &Manifest {
                generation: 7,
                epoch: 2,
                objects: vec!["a".to_owned()],
            }
        ),
        Err(Rollback::OlderGeneration)
    );
    assert_eq!(
        accept_manifest(
            Some(&newer),
            &Manifest {
                generation: 9,
                epoch: 1,
                objects: vec!["a".to_owned()],
            }
        ),
        Err(Rollback::OlderEpoch)
    );
}
