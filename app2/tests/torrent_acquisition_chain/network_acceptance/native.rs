use std::{
    env, fs,
    io::{Cursor, ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::AtomicBool,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use lofty::{
    config::WriteOptions,
    file::TaggedFileExt as _,
    picture::{Picture, PictureType},
    probe::Probe,
    tag::TagExt as _,
};
use sha1::{Digest as _, Sha1};

use crate::acquisition::{
    Action, JobState, RegisteredLocator, TorrentSearchHit, accept, accept_search_hit, command,
    digest, list_catalogs, load_catalog, playable, preview_registered_source, release_picker,
    search_authorized_torrents, snapshot,
    sources::{TestNetworkClient, save_network_catalog},
};

use super::{
    super::{FIRST, HASH, PIECE, SECOND, connection, verify_native_playback, wait, wait_idle},
    CatalogServer, ReleaseFixture, URL,
};

#[path = "native_resume.rs"]
mod native_resume;

#[cfg(target_os = "linux")]
#[path = "installed_debian.rs"]
mod installed_debian;

#[cfg(target_os = "linux")]
const HELPER: &str = "mediadeka-torrent-worker";
#[cfg(windows)]
const HELPER: &str = "mediadeka-torrent-worker.exe";

fn bundled_helper() -> std::path::PathBuf {
    env::current_exe().unwrap().with_file_name(HELPER)
}

fn approve_from_https(profile: &Path) -> (ReleaseFixture, TorrentSearchHit) {
    let stand = ReleaseFixture::new();
    let server = CatalogServer::start(vec![stand.body.clone(), stand.body.clone()]);
    let endpoint = save_network_catalog(profile, URL).unwrap();
    let client = TestNetworkClient::new(&endpoint, server.address, &server.root).unwrap();
    let stop = AtomicBool::new(false);
    let response = client
        .search(&stand.query, std::slice::from_ref(&endpoint), &stop)
        .unwrap();
    assert!(response.failures.is_empty());
    let [hit] = response.hits.as_slice() else {
        panic!("one authored match must arrive from the exact enrolled HTTPS catalog");
    };
    assert_eq!(hit.file_indices, [1]);
    assert!(list_catalogs(profile).unwrap().is_empty());
    stand.assert_idle();

    let peer = stand.peer.local_addr().unwrap();
    assert!(
        client
            .approve(profile, &endpoint, hit, peer, false, &stop)
            .is_err()
    );
    assert_eq!(server.requests(), 1);
    let saved = client
        .approve(profile, &endpoint, hit, peer, true, &stop)
        .unwrap();
    assert_eq!(server.requests(), 2);
    server.finish();

    assert_ne!(saved.pin, hit.catalog_pin);
    let catalog = load_catalog(profile, &saved.pin).unwrap();
    let [source] = catalog.sources.as_slice() else {
        panic!("only the reviewed release belongs in the saved catalog");
    };
    assert_eq!(source.id, hit.source_id);
    let found = search_authorized_torrents(profile, &stand.query).unwrap();
    let [selected] = found.as_slice() else {
        panic!("saved local catalog should yield the selected match");
    };
    assert_eq!(selected.catalog_pin, saved.pin);
    assert_eq!(selected.source_id, hit.source_id);
    assert_eq!(selected.file_indices, [1]);
    let picker = release_picker(profile, selected).unwrap();
    assert_eq!(picker.preview.sources[0].files.len(), 1);
    assert_eq!(picker.preview.sources[0].files[0].index, 1);
    assert!(accept_search_hit(profile, selected, &[0], true).is_err());
    assert!(accept_search_hit(profile, selected, &[1], false).is_err());
    assert!(!profile.join("torrent-acquisition/journal.sqlite3").exists());
    stand.assert_idle();
    (stand, selected.clone())
}

#[test]
#[ignore = "requires a trusted sibling libtorrent worker, native libmpv, and an isolated audio output"]
fn enrolled_https_reaches_libtorrent_import_and_native_playback_after_seed_shutdown() {
    assert_eq!(
        env::var("MEDIADEKA_ACCEPT_NATIVE_AUDIO").as_deref(),
        Ok("1"),
        "set MEDIADEKA_ACCEPT_NATIVE_AUDIO=1 only on an isolated audio stand"
    );
    assert!(bundled_helper().is_file(), "missing bundled helper");
    #[cfg(windows)]
    let preview = env::var_os("MEDIADEKA_KEEP_PREVIEW_FIXTURE").is_some_and(|value| value == "1");
    #[cfg(windows)]
    let profile = if preview {
        tempfile::Builder::new()
            .prefix("mediadeka-preview-owned-")
            .tempdir_in(env::var_os("RUNNER_TEMP").expect("isolated Windows runner"))
            .unwrap()
    } else {
        tempfile::tempdir().unwrap()
    };
    #[cfg(not(windows))]
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (stand, selected) = approve_from_https(path);
    let sources = tempfile::tempdir().unwrap();
    let (catalog, _) = super::super::catalog(sources.path(), &stand.peer);
    let torrent_file = catalog.with_file_name("tones.torrent");
    let file_preview =
        preview_registered_source(path, RegisteredLocator::TorrentFile(&torrent_file))
            .unwrap()
            .unwrap();
    let ignored = TcpListener::bind("127.0.0.1:0").unwrap();
    ignored.set_nonblocking(true).unwrap();
    let magnet = format!(
        "magnet:?xt=urn:btih:24W3KM7YDDU4NJXGRH3JIMGUKM2EGQWQ&dn=Fixture%20album&tr=http%3A%2F%2F{}&x.pe={}",
        ignored.local_addr().unwrap(),
        ignored.local_addr().unwrap(),
    );
    let magnet_preview = preview_registered_source(path, RegisteredLocator::Magnet(&magnet))
        .unwrap()
        .unwrap();
    assert_eq!(file_preview.catalog_digest, selected.catalog_pin);
    assert_eq!(magnet_preview.catalog_digest, selected.catalog_pin);
    assert_eq!(file_preview.sources.len(), 1);
    assert_eq!(magnet_preview.sources.len(), 1);
    assert!(
        accept(
            path,
            &magnet_preview,
            &selected.source_id,
            &selected.catalog_pin,
            &[1],
            false
        )
        .is_err()
    );
    stand.assert_idle();
    let (worker, observed) = seed_libtorrent(stand.peer, SeedMode::Serve);
    let ids = accept_search_hit(path, &selected, &[1], true).unwrap();
    let [id] = ids.as_slice() else {
        panic!("exactly one job must be queued for the selected FLAC");
    };
    let peer_id = observed.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(peer_id.starts_with(b"-LT"), "expected libtorrent peer ID");
    wait(path, *id, JobState::Imported);
    worker.join().unwrap();
    wait_idle(path);
    let item = playable(path, *id).unwrap();
    let local = item.library_file().unwrap();
    let verified = fs::read(local).unwrap();
    assert_eq!(verified, SECOND);
    assert_ne!(verified, FIRST);
    assert_eq!(digest(&verified), digest(SECOND));
    let jobs = snapshot(path).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].received, SECOND.len() as u64);
    let quality = jobs[0].quality.as_ref().unwrap();
    assert_eq!(quality.codec, "flac");
    assert_eq!(quality.sample_rate_hz, 44_100);
    assert_eq!(quality.bit_depth, Some(16));
    for locator_preview in [file_preview, magnet_preview] {
        assert_eq!(
            accept(
                path,
                &locator_preview,
                &selected.source_id,
                &selected.catalog_pin,
                &[1],
                true
            )
            .unwrap(),
            ids
        );
    }
    assert_eq!(snapshot(path).unwrap().len(), 1);
    assert_eq!(ignored.accept().unwrap_err().kind(), ErrorKind::WouldBlock);

    verify_native_playback(path, *id);
    #[cfg(windows)]
    if preview {
        let marker = profile.path().join("preview-imported-job.json");
        fs::write(&marker, serde_json::to_vec(&(*id, &jobs[0].label)).unwrap()).unwrap();
        let pointer = profile
            .path()
            .parent()
            .unwrap()
            .join("mediadeka-downloads-preview.txt");
        let mut pointer = fs::File::create_new(pointer).unwrap();
        let name = profile.path().file_name().unwrap().to_str().unwrap();
        pointer.write_all(name.as_bytes()).unwrap();
        let _owned_profile = profile.keep();
    }
}

struct CoveredAlbum {
    package: crate::acquisition::ExportedCatalog,
    second_audio: Vec<u8>,
    cover: Vec<u8>,
    info_hash: String,
}

fn author_covered_album(peer: SocketAddr, destination: &Path) -> CoveredAlbum {
    let source = tempfile::tempdir().unwrap();
    let album = source.path().join("Generated tones");
    fs::create_dir(&album).unwrap();
    fs::write(album.join("one.flac"), FIRST).unwrap();
    let second = album.join("two.flac");
    fs::write(&second, SECOND).unwrap();

    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(8, 8)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let cover = image.into_inner();
    let mut picture = Picture::from_reader(&mut Cursor::new(&cover)).unwrap();
    picture.set_pic_type(PictureType::CoverFront);
    let audio = Probe::open(&second).unwrap().read().unwrap();
    let mut tag = audio.primary_tag().unwrap().clone();
    tag.push_picture(picture);
    tag.save_to_path(&second, WriteOptions::default()).unwrap();

    let second_audio = fs::read(&second).unwrap();
    let payload = [FIRST, second_audio.as_slice()].concat();
    let mut info = b"d5:filesl".to_vec();
    for (name, audio) in [("one.flac", FIRST), ("two.flac", second_audio.as_slice())] {
        let file = format!("d6:lengthi{}e4:pathl{}:{name}ee", audio.len(), name.len());
        info.extend_from_slice(file.as_bytes());
    }
    let piece_bytes = payload.len().div_ceil(PIECE) * 20;
    let fields = format!("e4:name15:Generated tones12:piece lengthi{PIECE}e6:pieces{piece_bytes}:");
    info.extend_from_slice(fields.as_bytes());
    for bytes in payload.chunks(PIECE) {
        info.extend_from_slice(&Sha1::digest(bytes));
    }
    info.extend_from_slice(b"7:privatei1ee");
    let info_hash = format!("{:x}", Sha1::digest(&info));
    let torrent = source.path().join("original.torrent");
    fs::write(&torrent, [b"d4:info", info.as_slice(), b"e"].concat()).unwrap();
    let package = crate::acquisition::export_owned_catalog(
        &torrent,
        source.path(),
        destination,
        peer,
        "Fixture author",
        true,
        &AtomicBool::new(false),
    )
    .unwrap();
    CoveredAlbum {
        package,
        second_audio,
        cover,
        info_hash,
    }
}

#[test]
#[ignore = "requires a trusted sibling libtorrent worker and libmpv for the full loopback album"]
fn reviewed_torrent_file_imports_a_full_album_through_the_bundled_worker() {
    let profile = tempfile::tempdir().unwrap();
    let delivery = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let album = author_covered_album(listener.local_addr().unwrap(), delivery.path());
    let pin = album.package.pin;
    let manifest = album.package.directory.join("catalog.json");
    let initial = crate::acquisition::preview(&manifest).unwrap();
    crate::acquisition::install_catalog(profile.path(), &initial, &pin).unwrap();
    assert!(!profile.path().join("torrent-acquisition").exists());
    let torrent = album.package.directory.join("album.torrent");
    let reviewed =
        preview_registered_source(profile.path(), RegisteredLocator::TorrentFile(&torrent))
            .unwrap()
            .unwrap();
    let [release] = reviewed.sources.as_slice() else {
        panic!("one reviewed album must match the selected file");
    };
    let files: Vec<_> = release.files.iter().map(|file| file.index).collect();
    assert_eq!(files, [0, 1]);
    let payload = [FIRST, album.second_audio.as_slice()].concat();
    let (first, first_peer) = seed_libtorrent_payload(
        listener.try_clone().unwrap(),
        SeedMode::Serve,
        payload.clone(),
        album.info_hash.clone(),
    );
    let ids = accept(profile.path(), &reviewed, &release.id, &pin, &files, true).unwrap();
    assert_eq!(ids.len(), files.len());
    assert!(
        first_peer
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .starts_with(b"-LT")
    );
    first.join().unwrap();

    let (second, second_peer) =
        seed_libtorrent_payload(listener, SeedMode::Serve, payload, album.info_hash);
    assert!(
        second_peer
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .starts_with(b"-LT")
    );
    second.join().unwrap();

    for (id, expected) in ids
        .iter()
        .copied()
        .zip([FIRST, album.second_audio.as_slice()])
    {
        wait(profile.path(), id, JobState::Imported);
        let item = playable(profile.path(), id).unwrap();
        assert_eq!(fs::read(item.library_file().unwrap()).unwrap(), expected);
        assert_eq!(item.track.album.as_deref(), Some("Mediadeka loopback"));
    }
    assert_eq!(
        accept(profile.path(), &reviewed, &release.id, &pin, &files, true).unwrap(),
        ids
    );
    let store = crate::storage::Store::open(profile.path()).unwrap();
    assert_eq!(store.local_library_tracks().unwrap().len(), files.len());
    let albums = crate::music::library::read_local_library(
        &store,
        crate::providers::collections::CollectionKind::Albums,
    )
    .unwrap();
    let [indexed] = albums.as_slice() else {
        panic!("both files must be indexed as one album");
    };
    let locator = indexed.artwork.as_deref().unwrap();
    assert_eq!(
        crate::acquisition::import::embedded_cover(
            profile.path(),
            locator,
            &AtomicBool::new(false)
        ),
        Some(album.cover),
    );
}

#[cfg(windows)]
fn diagnose_owned_failure(path: &Path, id: i64) -> Result<(), String> {
    use crate::acquisition::{jobs::JobStore, transfer};

    let store = JobStore::open(path)?;
    if store.get(id)?.state != JobState::Failed {
        return Err("Job has not reached Failed; synchronous replay skipped".into());
    }
    store
        .retry(id)
        .map_err(|error| format!("Could not retry the native job: {error:?}"))?;
    let mut lease = store.claim(id)?;
    let job = store.get(id)?;
    let result = transfer(path, &store, &job, &mut lease, &AtomicBool::new(false));
    if result.is_err() {
        store.fail(&lease)?;
    }
    result
}

#[cfg(windows)]
#[test]
#[ignore = "requires the paired static Windows worker and a private author-owned loopback peer"]
fn windows_worker_exits_with_owner_and_releases_the_exclusive_runner() {
    use crate::acquisition::jobs::JobStore;
    use std::process::Command;

    const CHILD: &str = "MEDIADEKA_TEST_WINDOWS_NATIVE_OWNER";
    const MARKER: &str = "windows-native-owned";
    if env::var_os(CHILD).is_some() {
        let profile = env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(
            profile.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            profile
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("mediadeka-win-worker-")
        );
        assert_eq!(fs::read(profile.join(MARKER)).unwrap(), b"private");
        let jobs = snapshot(&profile).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, JobState::Paused);
        command(&profile, jobs[0].id, Action::Resume).unwrap();
        thread::sleep(Duration::from_secs(30));
        panic!("Windows native owner should have been terminated by the fixture");
    }

    assert!(bundled_helper().is_file(), "missing paired Windows helper");
    let profile = tempfile::Builder::new()
        .prefix("mediadeka-win-worker-")
        .tempdir()
        .unwrap();
    let path = profile.path().canonicalize().unwrap();
    fs::write(path.join(MARKER), b"private").unwrap();
    let (stand, selected) = approve_from_https(&path);
    let listener = stand.peer;
    let first = listener.try_clone().unwrap();
    let (seed, observed) = seed_libtorrent(first, SeedMode::Hold);
    let ids = accept_search_hit(&path, &selected, &[1], true).unwrap();
    assert_eq!(ids.len(), 1);
    let id = ids[0];
    assert!(
        observed
            .recv_timeout(Duration::from_secs(12))
            .unwrap_or_else(|error| {
                let status = snapshot(&path).map(|jobs| {
                    jobs.into_iter()
                        .map(|job| (job.state, job.failure))
                        .collect::<Vec<_>>()
                });
                let replay = diagnose_owned_failure(&path, id);
                panic!("native peer not observed: {error}; {status:?}; transfer replay: {replay:?}")
            })
            .starts_with(b"-LT")
    );
    command(&path, id, Action::Pause).unwrap();
    seed.join().unwrap();
    wait_idle(&path);
    wait(&path, id, JobState::Paused);

    let (seed, observed) = seed_libtorrent(listener, SeedMode::Hold);
    let name = thread::current().name().unwrap().to_owned();
    let mut owner = Command::new(env::current_exe().unwrap())
        .args(["--ignored", "--exact", &name])
        .env(CHILD, "1")
        .current_dir(&path)
        .spawn()
        .unwrap();
    let connection = observed.recv_timeout(Duration::from_secs(12));
    let refused_while_running = JobStore::open(&path).unwrap().get(id).unwrap().state;
    owner.kill().unwrap();
    owner.wait().unwrap();
    assert!(connection.unwrap().starts_with(b"-LT"));
    assert_eq!(refused_while_running, JobState::Downloading);
    seed.join().unwrap();

    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let store = JobStore::open(&path).unwrap();
        let state = store.get(id).unwrap().state;
        if state == JobState::Queued {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "abrupt Windows restart did not recover: {state:?}"
        );
        thread::sleep(Duration::from_millis(25));
    }
    command(&path, id, Action::Cancel).unwrap();
    assert_eq!(
        JobStore::open(&path).unwrap().get(id).unwrap().state,
        JobState::Cancelled
    );
    native_resume::assert_no_native_scratch(&path);
}

#[test]
#[ignore = "requires a trusted sibling libtorrent worker and a private loopback peer"]
fn cancelling_a_native_transfer_disconnects_and_does_not_import() {
    assert!(bundled_helper().is_file(), "missing bundled helper");
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    #[cfg(windows)]
    let nested = {
        use std::os::windows::ffi::OsStrExt;
        let units = path.as_os_str().encode_wide().count();
        tempfile::Builder::new()
            .prefix(&"п".repeat(128_usize.saturating_sub(units)))
            .tempdir_in(path)
            .unwrap()
    };
    #[cfg(windows)]
    let path = nested.path();
    let (stand, selected) = approve_from_https(path);
    let (worker, observed) = seed_libtorrent(stand.peer, SeedMode::Hold);
    let ids = accept_search_hit(path, &selected, &[1], true).unwrap();
    assert_eq!(ids.len(), 1);
    let peer_id = observed.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(peer_id.starts_with(b"-LT"));
    command(path, ids[0], Action::Cancel).unwrap();
    wait(path, ids[0], JobState::Cancelled);
    worker.join().unwrap();
    wait_idle(path);
    assert!(playable(path, ids[0]).is_err());
    assert!(command(path, ids[0], Action::Resume).is_err());
    native_resume::assert_no_native_scratch(path);
}

#[test]
#[ignore = "run this exact test in a separate clean binary directory without the native helper"]
fn a_missing_bundled_helper_never_falls_back_to_the_legacy_peer() {
    assert!(
        !bundled_helper().exists(),
        "run the test binary from a separate disposable directory without its helper"
    );
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path();
    let (stand, selected) = approve_from_https(path);
    if let Ok(ids) = accept_search_hit(path, &selected, &[1], true) {
        assert_eq!(ids.len(), 1);
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let jobs = snapshot(path).unwrap();
            let [job] = jobs.as_slice() else {
                panic!("expected exactly one authorized job");
            };
            assert_eq!(job.id, ids[0]);
            if job.state == JobState::Failed {
                break;
            }
            assert!(
                job.state != JobState::Imported && Instant::now() < deadline,
                "missing worker did not fail closed: {:?}",
                job.state
            );
            stand.assert_idle();
            thread::sleep(Duration::from_millis(20));
        }
        wait_idle(path);
        assert!(playable(path, ids[0]).is_err());
    }
    stand.assert_idle();
}

enum SeedMode {
    Serve,
    Hold,
}

fn seed_libtorrent(listener: TcpListener, mode: SeedMode) -> (JoinHandle<()>, Receiver<[u8; 20]>) {
    seed_libtorrent_payload(listener, mode, [FIRST, SECOND].concat(), HASH.into())
}

fn seed_libtorrent_payload(
    listener: TcpListener,
    mode: SeedMode,
    payload: Vec<u8>,
    info_hash: String,
) -> (JoinHandle<()>, Receiver<[u8; 20]>) {
    let (report, observed) = mpsc::channel();
    let worker = thread::spawn(move || {
        let stream = connection(&listener);
        serve(stream, mode, report, &payload, &info_hash).unwrap();
    });
    (worker, observed)
}

fn serve(
    mut stream: TcpStream,
    mode: SeedMode,
    report: Sender<[u8; 20]>,
    payload: &[u8],
    info_hash: &str,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(8)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut hello = [0; 68];
    stream.read_exact(&mut hello)?;
    assert_eq!(&hello[..20], b"\x13BitTorrent protocol");
    assert_eq!(crate::acquisition::hex(&hello[28..48]), info_hash);
    let peer_id: [u8; 20] = hello[48..].try_into().unwrap();
    hello[20..28].fill(0);
    hello[48..].copy_from_slice(b"-MD0001-localseed001");
    stream.write_all(&hello)?;
    let pieces = payload.len().div_ceil(PIECE);
    let mut bitfield = vec![0_u8; pieces.div_ceil(8)];
    for index in 0..pieces {
        bitfield[index / 8] |= 0x80 >> (index % 8);
    }
    stream.write_all(&(bitfield.len() as u32 + 1).to_be_bytes())?;
    stream.write_all(&[5])?;
    stream.write_all(&bitfield)?;
    stream.write_all(&[0, 0, 0, 1, 1])?;
    let mut report = Some(report);
    loop {
        let mut size = [0; 4];
        if let Err(error) = stream.read_exact(&mut size) {
            if matches!(
                error.kind(),
                ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset
            ) {
                assert!(
                    report.is_none(),
                    "native peer disconnected before requesting data"
                );
                return Ok(());
            }
            return Err(error);
        }
        let size = u32::from_be_bytes(size) as usize;
        assert!(size <= 64 * 1024);
        if size == 0 {
            continue;
        }
        let mut msg = vec![0; size];
        stream.read_exact(&mut msg)?;
        assert_ne!(
            msg[0], 7,
            "the native download fixture must not receive uploads"
        );
        if msg[0] != 6 {
            continue;
        }
        assert_eq!(msg.len(), 13);
        if let Some(report) = report.take() {
            report.send(peer_id).unwrap();
        }
        let piece = u32::from_be_bytes(msg[1..5].try_into().unwrap()) as usize;
        let begin = u32::from_be_bytes(msg[5..9].try_into().unwrap()) as usize;
        let bytes = u32::from_be_bytes(msg[9..13].try_into().unwrap()) as usize;
        assert!(bytes > 0 && begin + bytes <= PIECE);
        let offset = piece * PIECE + begin;
        let block = &payload[offset..offset + bytes];
        if matches!(mode, SeedMode::Serve) {
            stream.write_all(&((9 + bytes) as u32).to_be_bytes())?;
            stream.write_all(&[7])?;
            stream.write_all(&msg[1..9])?;
            stream.write_all(block)?;
        }
    }
}
