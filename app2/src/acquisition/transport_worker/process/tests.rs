use super::*;
#[cfg(target_os = "linux")]
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

#[cfg(target_os = "linux")]
fn shell(script: &str) -> (tempfile::TempDir, Command) {
    let scratch = tempfile::tempdir().unwrap();
    let mut child = Command::new("/bin/sh");
    child
        .arg("-c")
        .arg(script)
        .current_dir(scratch.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    (scratch, child)
}

#[test]
fn bounded_progress_frame_rejects_malformed_and_oversized_output() {
    let mut response = Response::new(1024);
    assert!(!response.feed(b"P ").unwrap());
    assert!(response.feed(b"8\nP 128\n").unwrap());
    assert!(!response.feed(b"P 128\nD\n").unwrap());
    assert!(response.finish().is_ok());
    assert!(response.feed(b"D\n").is_err());

    for bytes in [
        b"P 1025\n".as_slice(),
        b"P 4\nP 3\n",
        b"P -1\n",
        b"P 1 2\n",
        b"X 3\n",
        &[b'Q'; MAX_FRAME + 1],
    ] {
        assert!(Response::new(1024).feed(bytes).is_err());
    }
    let mut flooded = Response::new(1024);
    for _ in 0..MAX_FRAMES {
        flooded.feed(b"P 0\n").unwrap();
    }
    assert!(flooded.feed(b"P 0\n").is_err());
    assert!(Response::new(1024).finish().is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn worker_replies_only_after_exact_request_is_closed() {
    let (_scratch, mut child) = shell(
        "IFS= read -r line; [ \"$line\" = bounded ] || exit 3; if IFS= read -r extra; then exit 4; fi; printf 'P 7\\nD\\n'",
    );
    let mut updates = Vec::new();
    download(&mut child, b"bounded\n", 7, &mut || Ok(()), &mut |value| {
        updates.push(value)
    })
    .unwrap();
    assert_eq!(updates, [7]);
}

#[cfg(target_os = "linux")]
#[test]
fn revoked_lease_reaps_worker_without_publishing() {
    let (scratch, mut child) =
        shell("printf '%s' \"$$\" > pid; IFS= read -r input || exit 5; while :; do :; done");
    let start = Instant::now();
    let path = scratch.path().join("pid");
    let mut seen: Option<String> = None;
    let result = download(
        &mut child,
        b"wait\n",
        4,
        &mut || {
            if let Ok(pid) = fs::read_to_string(&path)
                && !pid.is_empty()
            {
                seen = Some(pid);
                return Err("the reviewed lease was revoked".into());
            }
            if start.elapsed() >= Duration::from_secs(2) {
                return Err("fixture did not start".into());
            }
            Ok(())
        },
        &mut |_| {},
    );
    assert_eq!(result.unwrap_err(), "the reviewed lease was revoked");
    let pid = seen.unwrap();
    assert!(!Path::new("/proc").join(pid).exists());
    assert!(!scratch.path().join("payload.part").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_nonzero_process_exit_cannot_complete_even_with_done_frame() {
    let (_scratch, mut child) = shell("IFS= read -r line; printf 'P 10\\nD\\n'; exit 2");
    let mut updates = Vec::new();
    assert!(
        download(&mut child, b"request\n", 10, &mut || Ok(()), &mut |value| {
            updates.push(value)
        })
        .is_err()
    );
    assert_eq!(updates, [10]);
}

#[cfg(target_os = "linux")]
#[test]
fn abrupt_owner_exit_releases_the_inherited_runner_only_after_child_death() {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path();
    let marker = scratch.join("child");
    let runner_path = scratch.join("runner");
    let mut owner = RunningChild {
        child: Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "child_owner_fixture"])
            .env("MEDIADEKA_WORKER_OWNER_FIXTURE", scratch)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        reaped: false,
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.is_file() {
        assert!(Instant::now() < deadline, "owner did not start its helper");
        assert!(
            owner.try_wait().unwrap().is_none(),
            "owner exited unexpectedly"
        );
        std::thread::sleep(POLL_DELAY);
    }
    let child = fs::read_to_string(marker).unwrap();
    let test_runner = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(runner_path)
        .unwrap();
    assert!(matches!(
        test_runner.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    owner.child.kill().unwrap();
    owner.child.wait().unwrap();
    owner.reaped = true;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match test_runner.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                assert!(
                    Instant::now() < deadline,
                    "helper retained the runner after owner exit"
                );
                std::thread::sleep(POLL_DELAY);
            }
            Err(error) => panic!("cannot check the runner: {error}"),
        }
    }
    let proc_stat = Path::new("/proc").join(child).join("stat");
    let stopped = match fs::read_to_string(proc_stat) {
        Ok(stat) => stat
            .rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z') || rest.starts_with('X')),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    assert!(stopped, "helper still executing after owner loss");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "only run as the test-controlled parent process"]
fn child_owner_fixture() {
    let scratch = PathBuf::from(std::env::var_os("MEDIADEKA_WORKER_OWNER_FIXTURE").unwrap());
    let runner = fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(scratch.join("runner"))
        .unwrap();
    runner.lock().unwrap();
    let mut cmd = command(PathBuf::from("/bin/sh"), &scratch, &runner);
    cmd.args([
        "-c",
        r#"printf '%s' "$$" > child.partial; /bin/mv child.partial child; while :; do :; done"#,
    ]);
    let mut helper = RunningChild {
        child: cmd.spawn().unwrap(),
        reaped: false,
    };
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        assert!(helper.try_wait().unwrap().is_none());
        std::thread::sleep(POLL_DELAY);
    }
    panic!("test owner did not receive its expected termination");
}
