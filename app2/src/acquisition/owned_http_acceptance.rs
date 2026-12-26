use std::{
    env, fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use super::*;

const FLAC: &[u8] = include_bytes!("../../tests/torrent_acquisition_chain/two.flac");

pub(crate) fn grant(listener: &TcpListener, epoch: i64) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    json!({
        "schema": 1,
        "transport": "owned-http",
        "owner": "Mediadeka fixture author",
        "grant_id": "generated-original",
        "reference": "owner:generated-sine-fixtures",
        "epoch": epoch,
        "download": true,
        "valid_from_unix": now.saturating_sub(60),
        "expires_unix": now + 120,
        "recording": "fixture-two",
        "title": "Fixture two",
        "artist": "Generated tones",
        "edition": "Authored loopback recordings",
        "version": "unknown",
        "format": "flac",
        "bytes": FLAC.len(),
        "sha256": hex(&digest(FLAC)),
        "url": format!("http://{}/original", listener.local_addr().unwrap())
    })
}

fn load_preview(path: &Path, grant: &Value) -> Preview {
    fs::write(path, serde_json::to_vec(grant).unwrap()).unwrap();
    let preview = preview(path).unwrap();
    assert!(preview.is_owned_http());
    preview
}

fn submit(profile: &Path, preview: &Preview) -> Result<Vec<i64>, String> {
    accept(
        profile,
        preview,
        &preview.sources[0].id,
        &preview.catalog_digest,
        &[0],
        true,
    )
}

fn witness() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn assert_idle(listener: &TcpListener) {
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn request(listener: &TcpListener) -> TcpStream {
    request_at(listener, None)
}

fn request_at(listener: &TcpListener, offset: Option<usize>) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(8);
    let stream = loop {
        match listener.accept() {
            Ok((connection, _)) => break connection,
            Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("The permitted original did not reach the fixture: {error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut range = None;
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, "GET /original HTTP/1.1\r\n");
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            assert_eq!(range, offset.map(|start| format!("bytes={start}-")));
            return stream;
        }
        let line = line.to_ascii_lowercase();
        if let Some(value) = line.strip_prefix("range:") {
            assert!(range.replace(value.trim().to_owned()).is_none());
        }
        assert!(!line.starts_with("authorization:"));
    }
}

fn send_suffix(stream: &mut TcpStream, data: &[u8], offset: usize) {
    write!(
        stream,
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {offset}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        FLAC.len() - 1, FLAC.len(), FLAC.len() - offset
    ).unwrap();
    stream.write_all(&data[offset..]).unwrap();
}

fn send_header(stream: &mut TcpStream) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        FLAC.len()
    )
    .unwrap();
}

fn wait_for(profile: &Path, id: i64, expected: JobState) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let job = snapshot(profile)
            .unwrap()
            .into_iter()
            .find(|job| job.id == id)
            .unwrap();
        if job.state == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Expected {expected:?}, found {:?}",
            job.state
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn http_original_throttles_the_staged_file_at_the_profile_rate() {
    let profile = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    store
        .save_profile_preference(crate::storage::ProfilePreferenceChange::DownloadSpeed(1))
        .unwrap();
    let listener = witness();
    let source =
        owned_http::Reviewed::parse(serde_json::to_vec(&grant(&listener, 1)).unwrap()).unwrap();
    let server = thread::spawn(move || {
        let mut stream = request(&listener);
        send_header(&mut stream);
        stream.write_all(FLAC).unwrap();
    });
    let mut staged = tempfile::NamedTempFile::new_in(profile.path()).unwrap();
    let rate = store.profile_preferences().unwrap().download_mib_per_second;
    assert_eq!(rate, 1);
    let began = Instant::now();
    source
        .download(
            staged.as_file_mut(),
            &AtomicBool::new(false),
            rate,
            || Ok(()),
            |_| {},
        )
        .unwrap();
    assert!(began.elapsed() >= Duration::from_secs_f64(FLAC.len() as f64 / (1024.0 * 1024.0)));
    server.join().unwrap();
    assert_eq!(fs::read(staged.path()).unwrap(), FLAC);
}

#[test]
#[ignore = "requires bundled libmpv for the full import of the authored FLAC"]
fn http_original_copies_verified_audio_to_the_profile_download_folder() {
    let profile = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let store = Store::open(profile.path()).unwrap();
    store
        .save_profile_preference(crate::storage::ProfilePreferenceChange::DownloadFolder(
            Some(downloads.path().to_owned()),
        ))
        .unwrap();
    store
        .save_profile_preference(crate::storage::ProfilePreferenceChange::DownloadSpeed(1))
        .unwrap();
    let listener = witness();
    let reviewed = load_preview(&profile.path().join("approved.json"), &grant(&listener, 1));
    let id = submit(profile.path(), &reviewed).unwrap()[0];

    let mut stream = request(&listener);
    let started = Instant::now();
    send_header(&mut stream);
    stream.write_all(FLAC).unwrap();
    drop(stream);
    wait_for(profile.path(), id, JobState::Imported);
    assert!(started.elapsed() >= Duration::from_secs_f64(FLAC.len() as f64 / (1024.0 * 1024.0)));
    let names = fs::read_dir(downloads.path())
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(names.len(), 1);
    assert_eq!(fs::read(names[0].path()).unwrap(), FLAC);
    assert!(playable(profile.path(), id).is_ok());
}

#[test]
fn http_original_denies_unpinned_expired_or_missing_rights_without_a_connection() {
    let profile = tempfile::tempdir().unwrap();
    let other_profile = tempfile::tempdir().unwrap();
    let listener = witness();
    let manifest = profile.path().join("approved.json");
    let current = grant(&listener, 1);
    let approved = load_preview(&manifest, &current);
    assert!(
        accept(
            profile.path(),
            &approved,
            &approved.sources[0].id,
            &approved.catalog_digest,
            &[0],
            false,
        )
        .is_err()
    );
    assert!(
        accept(
            profile.path(),
            &approved,
            &approved.sources[0].id,
            &"0".repeat(64),
            &[0],
            true,
        )
        .is_err()
    );
    let mut changed = current.clone();
    changed["version"] = json!("clean");
    load_preview(&manifest, &changed);
    assert!(submit(profile.path(), &approved).is_err());
    let mut denied = current.clone();
    denied["download"] = json!(false);
    let denied = load_preview(&manifest, &denied);
    assert!(!denied.sources[0].allows_participation);
    assert!(
        submit(profile.path(), &denied)
            .unwrap_err()
            .contains("download rights")
    );

    let mut expired = current.clone();
    expired["valid_from_unix"] = json!(1);
    expired["expires_unix"] = json!(2);
    let expired = load_preview(&manifest, &expired);
    assert!(!expired.sources[0].allows_participation);
    assert!(
        submit(profile.path(), &expired)
            .unwrap_err()
            .contains("currently valid")
    );
    let mut external = current.clone();
    external["url"] = json!("http://192.0.2.1/original");
    fs::write(&manifest, serde_json::to_vec(&external).unwrap()).unwrap();
    assert!(preview(&manifest).is_err());
    external["url"] = json!("https://example.org/track.flac");
    assert!(owned_http::Reviewed::parse(serde_json::to_vec(&external).unwrap()).is_err());
    external["transport"] = json!("owned-https");
    let remote = load_preview(&manifest, &external);
    assert!(!remote.sources.is_empty());
    assert!(submit(profile.path(), &approved).is_err());
    for rejected in [
        "http://example.org/track.flac",
        "https://127.0.0.1/track.flac",
        "https://media.local/track.flac",
        "https://example.org:8080/track.flac",
        "https://user@example.org/track.flac",
        "https://example.org/track.flac?key=private",
        "https://example.org/track.flac#fragment",
        "https://example.org/one/../track.flac",
    ] {
        external["url"] = json!(rejected);
        assert!(owned_http::Reviewed::parse(serde_json::to_vec(&external).unwrap()).is_err());
    }

    let approved = load_preview(&manifest, &current);
    let saved = install_catalog(profile.path(), &approved, &approved.catalog_digest).unwrap();
    let approved = load_catalog(profile.path(), &saved.pin).unwrap();
    assert!(submit(other_profile.path(), &approved).is_err());
    let mut query = TorrentSearchQuery {
        track: Some("fixture two".into()),
        artist: Some("generated tones".into()),
        ..Default::default()
    };
    let hits = search_authorized_tracks(profile.path(), &query).unwrap();
    let [hit] = hits.as_slice() else {
        panic!("Expected exactly one registered recording");
    };
    assert_eq!(hit.direct_recording.as_deref(), Some("fixture-two"));
    assert_eq!(hit.catalog_pin, saved.pin);
    assert!(
        search_authorized_tracks(other_profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    assert!(
        search_authorized_torrents(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    let picker = release_picker(profile.path(), hit).unwrap();
    assert!(picker.preview.is_owned_http() && !picker.complete);
    assert!(accept_search_hit(profile.path(), hit, &[0], false).is_err());
    assert!(accept_search_hit(profile.path(), hit, &[1], true).is_err());
    let mut altered = hit.clone();
    altered.direct_recording = Some("other-recording".into());
    assert!(accept_search_hit(profile.path(), &altered, &[0], true).is_err());
    query.album = Some("Generated album".into());
    assert!(
        search_authorized_tracks(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    let mut replacement = grant(&listener, 2);
    replacement["album"] = json!("Generated album");
    replacement["year"] = json!(2026);
    let next = load_preview(&manifest, &replacement);
    install_catalog(profile.path(), &next, &next.catalog_digest).unwrap();
    assert!(accept_search_hit(profile.path(), hit, &[0], true).is_err());
    query.year = Some(2025);
    assert!(
        search_authorized_tracks(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    query.year = Some(2026);
    for mismatch in [
        TorrentSearchQuery {
            track: Some("Fixture tw".into()),
            ..query.clone()
        },
        TorrentSearchQuery {
            album: Some("Generated".into()),
            ..query.clone()
        },
        TorrentSearchQuery {
            artist: Some("Generated".into()),
            ..query.clone()
        },
        TorrentSearchQuery {
            edition: Some("Authored loopback".into()),
            ..query.clone()
        },
    ] {
        assert!(
            search_authorized_tracks(profile.path(), &mismatch)
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        search_authorized_tracks(profile.path(), &query).unwrap()[0].catalog_pin,
        next.catalog_digest
    );
    query.track = None;
    assert!(
        search_authorized_tracks(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    assert!(list_catalogs(other_profile.path()).unwrap().is_empty());
    assert!(snapshot(profile.path()).unwrap().is_empty());
    assert_idle(&listener);
}

#[test]
fn http_original_rejects_redirect_without_contacting_its_destination() {
    let profile = tempfile::tempdir().unwrap();
    let listener = witness();
    let destination = witness();
    let manifest = profile.path().join("approved.json");
    let reviewed = load_preview(&manifest, &grant(&listener, 1));
    let id = submit(profile.path(), &reviewed).unwrap()[0];
    let mut stream = request(&listener);
    write!(
        stream,
        "HTTP/1.1 302 Found\r\nLocation: http://{}/original\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        destination.local_addr().unwrap()
    )
    .unwrap();
    drop(stream);
    wait_for(profile.path(), id, JobState::Failed);
    assert!(playable(profile.path(), id).is_err());
    assert_idle(&destination);
}

#[test]
fn http_original_resumes_or_replaces_the_prefix_when_range_is_ignored() {
    for partial in [true, false] {
        let listener = witness();
        let source =
            owned_http::Reviewed::parse(serde_json::to_vec(&grant(&listener, 1)).unwrap()).unwrap();
        let server = thread::spawn(move || {
            let mut first = request(&listener);
            send_header(&mut first);
            first.write_all(&FLAC[..1024]).unwrap();
            drop(first);
            let mut stream = request_at(&listener, Some(1024));
            if partial {
                send_suffix(&mut stream, FLAC, 1024);
            } else {
                send_header(&mut stream);
                stream.write_all(FLAC).unwrap();
            }
        });
        let mut staged = tempfile::NamedTempFile::new().unwrap();
        let stopped = AtomicBool::new(false);
        assert!(
            source
                .download(
                    staged.as_file_mut(),
                    &stopped,
                    0,
                    || Ok(()),
                    |bytes| {
                        if bytes == 1024 {
                            stopped.store(true, Ordering::Release);
                        }
                    },
                )
                .is_err()
        );
        assert!(stopped.load(Ordering::Acquire));
        assert_eq!(fs::read(staged.path()).unwrap(), &FLAC[..1024]);
        let mut progress = Vec::new();
        source
            .download(
                staged.as_file_mut(),
                &AtomicBool::new(false),
                0,
                || Ok(()),
                |bytes| progress.push(bytes),
            )
            .unwrap();
        server.join().unwrap();
        assert_eq!(progress[0], if partial { 1024 } else { 0 });
        assert_eq!(progress.last(), Some(&(FLAC.len() as u64)));
        assert_eq!(fs::read(staged.path()).unwrap(), FLAC);
    }
}

#[test]
fn http_original_rejects_invalid_resume_headers_before_writing() {
    let total = FLAC.len();
    let end = total - 1;
    let valid = format!("Content-Range: bytes 1024-{end}/{total}\r\n");
    for headers in [
        String::new(),
        format!("Content-Range: bytes 1023-{end}/{total}\r\n"),
        format!("Content-Range: bytes 1024-{total}/{total}\r\n"),
        format!("Content-Range: bytes 1024-{end}/*\r\n"),
        format!("{valid}{valid}"),
        format!("{valid}Content-Length: {total}\r\n"),
        format!("{valid}Content-Encoding: identity\r\nContent-Encoding: gzip\r\n"),
    ] {
        let listener = witness();
        let source =
            owned_http::Reviewed::parse(serde_json::to_vec(&grant(&listener, 1)).unwrap()).unwrap();
        let server = thread::spawn(move || {
            let mut stream = request_at(&listener, Some(1024));
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\n{headers}Connection: close\r\n\r\nbad"
            )
            .unwrap();
        });
        let mut staged = tempfile::NamedTempFile::new().unwrap();
        staged.write_all(&FLAC[..1024]).unwrap();
        assert!(
            source
                .download(
                    staged.as_file_mut(),
                    &AtomicBool::new(false),
                    0,
                    || Ok(()),
                    |_| panic!("Invalid response accepted")
                )
                .is_err()
        );
        server.join().unwrap();
        assert_eq!(fs::read(staged.path()).unwrap(), &FLAC[..1024]);
    }
}

#[test]
fn http_original_rejects_a_changed_suffix_and_retries_from_zero() {
    let profile = tempfile::tempdir().unwrap();
    let listener = witness();
    let reviewed = load_preview(&profile.path().join("approved.json"), &grant(&listener, 1));
    let id = submit(profile.path(), &reviewed).unwrap()[0];
    let mut stream = request(&listener);
    send_header(&mut stream);
    stream.write_all(&FLAC[..1024]).unwrap();
    drop(stream);
    wait_for(profile.path(), id, JobState::Failed);
    command(profile.path(), id, Action::Resume).unwrap();
    let mut modified = FLAC.to_vec();
    modified[1024] ^= 1;
    send_suffix(&mut request_at(&listener, Some(1024)), &modified, 1024);
    wait_for(profile.path(), id, JobState::Failed);
    assert!(playable(profile.path(), id).is_err());
    assert_eq!(
        fs::read_dir(JobStore::open(profile.path()).unwrap().library_root())
            .unwrap()
            .count(),
        0
    );
    command(profile.path(), id, Action::Resume).unwrap();
    drop(request(&listener));
    wait_for(profile.path(), id, JobState::Failed);
}

#[test]
fn http_original_rejects_modified_body_before_import() {
    let profile = tempfile::tempdir().unwrap();
    let listener = witness();
    let manifest = profile.path().join("approved.json");
    let reviewed = load_preview(&manifest, &grant(&listener, 1));
    let id = submit(profile.path(), &reviewed).unwrap()[0];
    let mut stream = request(&listener);
    send_header(&mut stream);
    let mut modified = FLAC.to_vec();
    let last = modified.last_mut().unwrap();
    *last ^= 1;
    stream.write_all(&modified).unwrap();
    drop(stream);
    wait_for(profile.path(), id, JobState::Failed);
    assert!(playable(profile.path(), id).is_err());
    assert_eq!(
        fs::read_dir(JobStore::open(profile.path()).unwrap().library_root())
            .unwrap()
            .count(),
        0
    );
    assert_idle(&listener);
}

#[test]
fn http_original_rechecks_epoch_during_transfer_and_cancels_the_replacement() {
    let profile = tempfile::tempdir().unwrap();
    let listener = witness();
    let broker = listener.try_clone().unwrap();
    let manifest = profile.path().join("approved.json");
    let first = load_preview(&manifest, &grant(&listener, 1));
    let (contacted, contact) = mpsc::channel();
    let (release, proceed) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut stream = request(&broker);
        send_header(&mut stream);
        stream.write_all(&FLAC[..1024]).unwrap();
        contacted.send(()).unwrap();
        proceed.recv_timeout(Duration::from_secs(8)).unwrap();
        let _ = stream.write_all(&FLAC[1024..]);
        drop(stream);

        let mut stream = request(&broker);
        send_header(&mut stream);
        contacted.send(()).unwrap();
        proceed.recv_timeout(Duration::from_secs(8)).unwrap();
        let _ = stream.write_all(FLAC);
    });

    let old = submit(profile.path(), &first).unwrap()[0];
    contact.recv_timeout(Duration::from_secs(8)).unwrap();
    let replacement = load_preview(&manifest, &grant(&listener, 2));
    install_catalog(profile.path(), &replacement, &replacement.catalog_digest).unwrap();
    release.send(()).unwrap();
    wait_for(profile.path(), old, JobState::Failed);
    assert!(command(profile.path(), old, Action::Resume).is_err());
    assert!(playable(profile.path(), old).is_err());
    let current = submit(profile.path(), &replacement).unwrap()[0];
    assert_ne!(old, current);
    contact.recv_timeout(Duration::from_secs(8)).unwrap();
    command(profile.path(), current, Action::Cancel).unwrap();
    release.send(()).unwrap();
    wait_for(profile.path(), current, JobState::Cancelled);
    server.join().unwrap();
    assert!(playable(profile.path(), current).is_err());
    assert!(command(profile.path(), current, Action::Resume).is_err());
    revoke_catalog(profile.path(), &replacement.catalog_digest).unwrap();
    assert!(submit(profile.path(), &replacement).is_err());
    let first = load_preview(&manifest, &grant(&listener, 1));
    assert!(submit(profile.path(), &first).is_err());
    assert_idle(&listener);
}

#[test]
#[ignore = "requires bundled libmpv for the authored FLAC"]
fn http_original_retries_in_a_fresh_process_and_imports_exactly_once() {
    const CHILD: &str = "MEDIADEKA_TEST_OWNED_HTTP_RESTART";
    const MARKER: &str = "owned-http-fixture";
    if env::var_os(CHILD).is_some() {
        let profile = env::current_dir().unwrap();
        assert_eq!(fs::read(profile.join(MARKER)).unwrap(), b"private");
        assert!(!profile.join("approved.json").exists());
        let saved = list_catalogs(&profile).unwrap();
        let [saved] = saved.as_slice() else {
            panic!("Expected one saved HTTP source");
        };
        assert_eq!(saved.label, "Mediadeka fixture author · generated-original");
        let preview = load_catalog(&profile, &saved.pin).unwrap();
        let origin = preview.owned_http.as_ref().unwrap();
        assert_eq!(
            origin.url,
            env::var("MEDIADEKA_TEST_OWNED_HTTP_URL").unwrap()
        );
        assert_eq!(origin.recording, "fixture-two");
        assert_eq!(
            preview.sources[0].edition.as_deref(),
            Some("Authored loopback recordings")
        );
        assert_eq!(
            preview.sources[0].files[0].declared_format,
            Some(DeclaredAudioFormat::Flac)
        );
        let jobs = snapshot(&profile).unwrap();
        let [job] = jobs.as_slice() else {
            panic!("Expected one persisted HTTP job");
        };
        assert_eq!(job.state, JobState::Failed);
        command(&profile, job.id, Action::Resume).unwrap();
        wait_for(&profile, job.id, JobState::Imported);
        return;
    }

    let profile = tempfile::tempdir().unwrap();
    fs::write(profile.path().join(MARKER), b"private").unwrap();
    let listener = witness();
    let broker = listener.try_clone().unwrap();
    let manifest = profile.path().join("approved.json");
    let reviewed = load_preview(&manifest, &grant(&listener, 1));
    let server = thread::spawn(move || {
        let mut stream = request(&broker);
        send_header(&mut stream);
        stream.write_all(&FLAC[..1024]).unwrap();
        drop(stream);
        let mut stream = request_at(&broker, Some(1024));
        send_suffix(&mut stream, FLAC, 1024);
    });

    let ids = submit(profile.path(), &reviewed).unwrap();
    assert_eq!(ids.len(), 1);
    let id = ids[0];
    wait_for(profile.path(), id, JobState::Failed);
    assert!(playable(profile.path(), id).is_err());
    fs::remove_file(manifest).unwrap();
    let test = thread::current().name().unwrap().to_owned();
    let child = Command::new(env::current_exe().unwrap())
        .args(["--ignored", "--exact", &test])
        .env(CHILD, "1")
        .env(
            "MEDIADEKA_TEST_OWNED_HTTP_URL",
            &reviewed.owned_http.as_ref().unwrap().url,
        )
        .current_dir(profile.path())
        .output()
        .unwrap();
    assert!(
        child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed;"),
        "Fresh owner did not import: {} {}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    server.join().unwrap();
    let item = playable(profile.path(), id).unwrap();
    assert_eq!(fs::read(item.library_file().unwrap()).unwrap(), FLAC);
    let rows = snapshot(profile.path()).unwrap();
    let quality = rows[0].quality.as_ref().unwrap();
    assert_eq!(quality.codec, "flac");
    assert_eq!(quality.sample_rate_hz, 44_100);
    assert_eq!(quality.bit_depth, Some(16));
    assert_eq!(quality.version.as_deref(), Some("unknown"));
    let reopened = load_catalog(profile.path(), &reviewed.catalog_digest).unwrap();
    assert_eq!(submit(profile.path(), &reopened).unwrap(), ids);
    assert_eq!(snapshot(profile.path()).unwrap().len(), 1);
    assert_eq!(
        Store::open(profile.path())
            .unwrap()
            .local_library_tracks()
            .unwrap()
            .len(),
        1
    );
    revoke_catalog(profile.path(), &reviewed.catalog_digest).unwrap();
    assert!(list_catalogs(profile.path()).unwrap().is_empty());
    assert!(playable(profile.path(), id).is_ok());
    assert_idle(&listener);
}

#[test]
#[ignore = "live HTTPS transfer of the project's generated tone with bundled libmpv"]
fn https_original_imports_the_pinned_public_fixture_and_survives_revocation() {
    assert_eq!(
        env::var("MEDIADEKA_ACCEPT_NATIVE_AUDIO").as_deref(),
        Ok("1")
    );
    let profile = tempfile::tempdir().unwrap();
    let manifest = profile.path().join("approved.json");
    let mut document = grant(&witness(), 1);
    document["transport"] = json!("owned-https");
    document["url"] = json!(
        "https://raw.githubusercontent.com/starsinc1708/mediadeka/ef540d412bb715f255e47408ebf2c9a32dd6d6d2/app2/tests/torrent_acquisition_chain/two.flac"
    );
    document["edition"] = json!("Mediadeka loopback");
    document["artist"] = json!("Mediadeka fixture");
    document["album"] = json!("Generated tones");
    assert_eq!(
        document["sha256"],
        "e5127a805fffac941db13dbcead4a97dd3ae4ffc1b3fdb5351d4aa3dc9f431c9"
    );
    let pin = hex(&digest(&serde_json::to_vec(&document).unwrap()));
    let reviewed = load_preview(&manifest, &document);
    let saved = install_catalog(profile.path(), &reviewed, &pin).unwrap();
    fs::remove_file(manifest).unwrap();
    let approved = load_catalog(profile.path(), &saved.pin).unwrap();
    let query = TorrentSearchQuery {
        artist: Some("Mediadeka fixture".into()),
        album: Some("Generated tones".into()),
        track: Some("Fixture two".into()),
        ..Default::default()
    };
    let hits = search_authorized_tracks(profile.path(), &query).unwrap();
    let [hit] = hits.as_slice() else {
        panic!("Expected one saved HTTPS recording");
    };
    let picker = release_picker(profile.path(), hit).unwrap();
    assert_eq!(picker.preview.catalog_digest, saved.pin);
    assert!(picker.preview.is_owned_http());
    assert!(accept_search_hit(profile.path(), hit, &[0], false).is_err());
    assert!(snapshot(profile.path()).unwrap().is_empty());
    let ids = accept_search_hit(profile.path(), hit, &[0], true).unwrap();
    wait_for(profile.path(), ids[0], JobState::Imported);
    assert_eq!(submit(profile.path(), &approved).unwrap(), ids);
    revoke_catalog(profile.path(), &saved.pin).unwrap();
    assert!(
        search_authorized_tracks(profile.path(), &query)
            .unwrap()
            .is_empty()
    );
    assert!(accept_search_hit(profile.path(), hit, &[0], true).is_err());
    assert!(submit(profile.path(), &approved).is_err());
    let store = Store::open(profile.path()).unwrap();
    assert!(store.accounts().unwrap().is_empty());
    assert_eq!(store.local_library_tracks().unwrap().len(), 1);
    let track = playable(profile.path(), ids[0]).unwrap();
    assert_eq!(fs::read(track.library_file().unwrap()).unwrap(), FLAC);
    drop(store);
    acceptance::verify_native_playback(profile.path(), ids[0]);
}

#[cfg(all(windows, feature = "capture"))]
#[test]
#[ignore = "requires an approved external recording grant, live iTunes and libmpv null output"]
fn guest_catalog_imports_the_reviewed_goldberg_recording() {
    const RELEASE: &str = "https://music.apple.com/us/album/1162185845";
    const RECORDING: &str = "musicbrainz:e758f48f-e4cc-4955-aedf-7c51c220be2a";
    const TITLE: &str = "Goldberg Variations, BWV 988: Variatio 4 a 1 Clav.";
    const FILE_SHA256: &str = "d544334f6f23133caa930e3654d1ebc46f0c1d3e31e6fb382d915f2bd3d1397d";

    assert_eq!(
        env::var("MEDIADEKA_ACCEPT_NATIVE_AUDIO").as_deref(),
        Ok("1")
    );
    assert_eq!(
        env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref(),
        Ok("1")
    );
    let manifest = PathBuf::from(env::var_os("MEDIADEKA_EXTERNAL_HTTPS_GRANT").unwrap());
    let pin = env::var("MEDIADEKA_EXTERNAL_HTTPS_GRANT_PIN").unwrap();
    let reviewed = owned_http::Reviewed::read(&manifest).unwrap();
    assert_eq!(reviewed.grant.recording, RECORDING);
    assert_eq!(reviewed.grant.sha256, FILE_SHA256);
    assert_eq!(reviewed.grant.bytes, 19_963_388);
    let source = url::Url::parse(&reviewed.grant.url).unwrap();
    assert_eq!(source.scheme(), "https");
    assert!(source.host_str().unwrap().ends_with(".archive.org"));
    assert!(
        source
            .path()
            .starts_with("/0/items/OpenGoldbergVariations/")
    );

    let profile = PathBuf::from(env::var_os(crate::profile::OVERRIDE).unwrap());
    let profile = profile.as_path();
    let interrupted = if env::var("MEDIADEKA_EXTERNAL_HTTPS_RESUME").as_deref() == Ok("1") {
        let jobs = JobStore::open_without_recovery(profile)
            .unwrap()
            .list()
            .unwrap();
        let [job] = jobs.as_slice() else {
            panic!("Expected one interrupted Goldberg download");
        };
        assert_eq!(job.info_hash, reviewed.delivery_id());
        assert_eq!(job.approval_sha256, digest(&reviewed.receipt()));
        assert_eq!(job.state, JobState::Downloading);
        assert!((1..job.expected_bytes).contains(&job.received_bytes));
        println!(
            "Reopening interrupted job {}, {}/{} bytes before restart",
            job.id, job.received_bytes, job.expected_bytes
        );
        Some(job.id)
    } else {
        assert!(!profile.join("mediadeka.sqlite3").exists());
        assert!(!profile.join("torrent-acquisition").exists());
        None
    };
    let store = Store::open(profile).unwrap();
    assert!(store.accounts().unwrap().is_empty());
    assert!(store.local_library_tracks().unwrap().is_empty());
    drop(store);

    let link = crate::model::public_link(RELEASE).unwrap();
    let release = crate::music::independent::detail(&link, "US", &AtomicBool::new(false)).unwrap();
    assert!(!release.partial);
    assert_eq!(
        release
            .related
            .iter()
            .filter(|row| row.disc_track.is_some())
            .count(),
        31
    );
    let row = release
        .related
        .iter()
        .find(|row| row.disc_track == Some((1, 5)))
        .unwrap();
    assert_eq!(row.year, Some(2016));
    let track = crate::music::independent::detail(&row.link, "US", &AtomicBool::new(false))
        .unwrap()
        .item;
    assert_eq!(track.link.id, "1162186116");
    assert_eq!(track.title, TITLE);
    assert_eq!(track.year, Some(2012));
    let query = TorrentSearchQuery {
        artist: track.artists.first().cloned(),
        album: track.album.clone(),
        track: Some(track.title.clone()),
        edition: track.edition.clone(),
        year: track.year.map(|year| u16::try_from(year).unwrap()),
    };

    if interrupted.is_none() {
        assert!(
            search_authorized_tracks(profile, &query)
                .unwrap()
                .is_empty()
        );
    }
    let preview = preview(&manifest).unwrap();
    assert!(install_catalog(profile, &preview, &"0".repeat(64)).is_err());
    install_catalog(profile, &preview, &pin).unwrap();
    let different_year = TorrentSearchQuery {
        year: Some(2016),
        ..query.clone()
    };
    assert!(
        search_authorized_tracks(profile, &different_year)
            .unwrap()
            .is_empty()
    );
    let hits = search_authorized_tracks(profile, &query).unwrap();
    let [hit] = hits.as_slice() else {
        panic!("Expected one reviewed original for the exact Goldberg track");
    };
    assert_eq!(hit.direct_recording.as_deref(), Some(RECORDING));
    let picker = release_picker(profile, hit).unwrap();
    assert_eq!(picker.preview.catalog_digest, pin);
    assert!(picker.preview.is_owned_http());
    assert!(accept_search_hit(profile, hit, &[0], false).is_err());
    if interrupted.is_none() {
        assert!(snapshot(profile).unwrap().is_empty());
    }
    println!(
        "Guest position 1/5, recording 1162186116 (2012); 2016 edition label, wrong pin and missing consent rejected"
    );

    let accepted = accept_search_hit(profile, hit, &[0], true).unwrap();
    let [id] = accepted.as_slice() else {
        panic!("Expected one accepted Goldberg track");
    };
    if let Some(interrupted) = interrupted {
        assert_eq!(*id, interrupted);
    }
    let deadline = Instant::now() + Duration::from_secs(90);
    let quality = loop {
        let rows = snapshot(profile).unwrap();
        let [row] = rows.as_slice() else {
            panic!("Expected one Goldberg download job");
        };
        assert_eq!(row.id, *id);
        if row.state == JobState::Imported {
            break row.quality.clone().unwrap();
        }
        assert!(
            row.state != JobState::Failed && Instant::now() < deadline,
            "Goldberg import {:?}: {:?}, {}/{} bytes",
            row.state,
            row.failure,
            row.received,
            row.bytes
        );
        thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(quality.codec, "flac");
    assert_eq!(quality.sample_rate_hz, 96_000);
    assert_eq!(quality.bit_depth, Some(24));
    assert_eq!(quality.version.as_deref(), Some("unknown"));
    let item = playable(profile, *id).unwrap();
    let path = item.library_file().unwrap();
    assert_eq!(hex(&digest(&fs::read(path).unwrap())), FILE_SHA256);
    assert_eq!(
        accept_search_hit(profile, hit, &[0], true).unwrap(),
        accepted
    );
    let store = Store::open(profile).unwrap();
    let library = store.local_library_tracks().unwrap();
    let [(_, track)] = library.as_slice() else {
        panic!("Expected one imported Goldberg track");
    };
    assert_eq!(track.title, "Variatio 4 a 1 Clav.");
    assert_eq!(track.artist, "Kimiko Ishizaka");
    let cover = import::embedded_cover(
        profile,
        track.artwork.as_deref().unwrap(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        image::guess_format(&cover).unwrap(),
        image::ImageFormat::Jpeg
    );
    drop(store);
    assert_eq!(snapshot(profile).unwrap().len(), 1);

    revoke_catalog(profile, &pin).unwrap();
    assert!(list_catalogs(profile).unwrap().is_empty());
    assert!(accept_search_hit(profile, hit, &[0], true).is_err());
    acceptance::verify_native_playback(profile, *id);
    assert!(
        Store::open(profile)
            .unwrap()
            .listening_history()
            .unwrap()
            .is_empty()
    );
    println!(
        "Imported job {id}, FLAC 24-bit / 96000 Hz, SHA-256 {FILE_SHA256}; repeated admission returned the same job; LocalFile advanced in a new null-output process after revocation"
    );
}
