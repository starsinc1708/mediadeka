use super::*;

#[cfg(target_os = "linux")]
#[test]
fn paired_worker_hash_cannot_be_substituted_by_a_script_or_symlink() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("helper");
    let platform_elf = Path::new("/bin/true").canonicalize().unwrap();
    fs::copy(platform_elf, &path).unwrap();
    let mut body = File::open(&path).unwrap();
    let (digest, _) = hash_bounded(&mut body, MAX_EXECUTABLE_BYTES, &mut || Ok(())).unwrap();
    let hash = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert!(open_verified_worker(&path, &hash, &mut || Ok(())).is_ok());
    assert!(open_verified_worker(&path, &"0".repeat(64), &mut || Ok(())).is_err());
    let script_path = scratch.path().join("script");
    fs::write(&script_path, b"#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o700)).unwrap();
    let mut script = File::open(&script_path).unwrap();
    let (digest, _) = hash_bounded(&mut script, MAX_EXECUTABLE_BYTES, &mut || Ok(())).unwrap();
    let script_hash = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert!(open_verified_worker(&script_path, &script_hash, &mut || Ok(())).is_err());
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(open_verified_worker(&link, &hash, &mut || Ok(())).is_err());
}

#[test]
fn helper_revalidates_payload_hash_before_copying() {
    let mut source = tempfile::tempfile().unwrap();
    source.write_all(b"approved").unwrap();
    source.rewind().unwrap();
    let mut stage = tempfile::tempfile().unwrap();
    stage.write_all(b"old stage").unwrap();
    let mut reports = Vec::new();
    assert!(
        copy_verified_payload(
            &mut source,
            &mut stage,
            8,
            Sha256::digest(b"modified").into(),
            &mut || Ok(()),
            &mut |bytes| reports.push(bytes)
        )
        .is_err()
    );
    let mut retained = Vec::new();
    stage.rewind().unwrap();
    stage.read_to_end(&mut retained).unwrap();
    assert_eq!(retained, b"old stage");
    assert!(reports.is_empty());

    source.rewind().unwrap();
    copy_verified_payload(
        &mut source,
        &mut stage,
        8,
        Sha256::digest(b"approved").into(),
        &mut || Ok(()),
        &mut |bytes| reports.push(bytes),
    )
    .unwrap();
    stage.rewind().unwrap();
    retained.clear();
    stage.read_to_end(&mut retained).unwrap();
    assert_eq!(retained, b"approved");
    assert_eq!(reports, [8]);
}

#[cfg(target_os = "linux")]
#[test]
fn exact_verified_elf_descriptor_executes_with_runner_lock() {
    let scratch = tempfile::tempdir().unwrap();
    let executable = Path::new("/bin/true").canonicalize().unwrap();
    let mut input = File::open(&executable).unwrap();
    let (digest, _) = hash_bounded(&mut input, MAX_EXECUTABLE_BYTES, &mut || Ok(())).unwrap();
    let hash = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let worker = open_verified_worker(&executable, &hash, &mut || Ok(())).unwrap();
    let exact_fd = PathBuf::from(format!("/proc/self/fd/{}", worker.as_raw_fd()));
    let runner = tempfile::tempfile().unwrap();
    runner.lock().unwrap();
    let status = process::command(exact_fd, scratch.path(), &runner)
        .status()
        .unwrap();
    assert!(status.success());
}
