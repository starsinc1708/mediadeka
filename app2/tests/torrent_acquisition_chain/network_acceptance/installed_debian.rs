use std::{
    env, fs,
    fs::OpenOptions,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::acquisition::{accept, install_catalog, load_catalog, preview};

use super::{
    super::catalog, FIRST, JobState, SECOND, SeedMode, digest, playable, seed_libtorrent, wait_idle,
};

const INSTALLED_APP: &str = "/usr/bin/mediadeka";
const INSTALLED_EXECUTABLE: &str = "/usr/lib/mediadeka/mediadeka";

struct InstalledApp(Child);

impl Drop for InstalledApp {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn verify_running(app: &mut InstalledApp) {
    assert!(
        app.0.try_wait().unwrap().is_none(),
        "the installed Mediadeka process exited"
    );
}

#[test]
#[ignore = "POSIX GUI smoke from a trusted dpkg-installed Debian release and owned loopback seed only"]
fn dpkg_installed_desktop_resumes_approved_album_through_its_packaged_worker() {
    assert_eq!(
        env::var("MEDIADEKA_ACCEPT_INSTALLED_DEBIAN").as_deref(),
        Ok("1"),
        "run the installed app only in the isolated Debian acceptance job"
    );
    assert_eq!(
        fs::canonicalize(INSTALLED_APP).unwrap(),
        Path::new(INSTALLED_EXECUTABLE),
    );
    assert!(Path::new("/usr/lib/mediadeka/mediadeka-torrent-worker").is_file());

    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let root = path.join("torrent-acquisition");
    let store = crate::acquisition::JobStore::open(path).unwrap();
    let runner = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("runner.lock"))
        .unwrap();
    runner.lock().unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (manifest, pin) = catalog(path, &listener);
    let local = preview(&manifest).unwrap();
    install_catalog(path, &local, &pin).unwrap();
    let registered = load_catalog(path, &pin).unwrap();
    assert!(accept(path, &registered, "tones", &pin, &[0, 1], false).is_err());
    let ids = accept(path, &registered, "tones", &pin, &[0, 1], true).unwrap();
    assert_eq!(ids.len(), 2);
    wait_idle(path);
    let queued = store.list().unwrap();
    assert!(queued.iter().all(|job| job.state == JobState::Queued));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(runner);

    let (first_worker, first_peer) =
        seed_libtorrent(listener.try_clone().unwrap(), SeedMode::Serve);
    let mut launch = Command::new(INSTALLED_APP);
    launch
        .env("MEDIADEKA_PROFILE_DIR", path)
        .env_remove("MEDIADEKA_LIBMPV_PATH")
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("LD_PRELOAD")
        .stdin(Stdio::null());
    let mut app = InstalledApp(launch.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while fs::read_link(format!("/proc/{}/exe", app.0.id())).unwrap()
        != Path::new(INSTALLED_EXECUTABLE)
    {
        verify_running(&mut app);
        assert!(Instant::now() < deadline, "wrong executable started");
        thread::sleep(Duration::from_millis(20));
    }
    let peer = first_peer.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(
        peer.starts_with(b"-LT"),
        "the installed launcher must use libtorrent"
    );
    first_worker.join().unwrap();

    let (second_worker, second_peer) =
        seed_libtorrent(listener.try_clone().unwrap(), SeedMode::Serve);
    let peer = second_peer.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(peer.starts_with(b"-LT"));
    second_worker.join().unwrap();
    drop(listener);

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        verify_running(&mut app);
        let jobs = store.list().unwrap();
        assert_eq!(jobs.len(), 2);
        if jobs.iter().all(|job| job.state == JobState::Imported) {
            break;
        }
        assert!(
            jobs.iter().all(|job| job.state != JobState::Failed) && Instant::now() < deadline,
            "installed desktop failed to import both authored tracks"
        );
        thread::sleep(Duration::from_millis(100));
    }

    let mut items = Vec::new();
    for (id, expected) in ids.into_iter().zip([FIRST, SECOND]) {
        let item = playable(path, id).unwrap();
        let bytes = fs::read(item.library_file().unwrap()).unwrap();
        assert_eq!(bytes, expected);
        println!(
            "Installed desktop imported approved FLAC: {}",
            crate::acquisition::hex(&digest(&bytes))
        );
        items.push(item);
    }
    assert_eq!(items[0].playlist, items[1].playlist);
    assert_ne!(items[0].index, items[1].index);
    assert!(
        Command::new("xdotool")
            .args(["search", "--onlyvisible", "--name", "^Mediadeka$"])
            .output()
            .unwrap()
            .status
            .success(),
        "the installed product did not open a visible X11 window"
    );
}
