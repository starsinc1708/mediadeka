mod slots;

#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use ureq::{Agent, Body, http::Response};

use crate::{
    providers::{downloads::DownloadCandidate, request_limit, response_limit},
    storage::{AudioStaging, MAX_STAGED_AUDIO_BYTES},
};

use super::super::{PreparedFileGuard, local_original};

const READY_WAIT: Duration = Duration::from_secs(8);
const READY_POLL: Duration = Duration::from_millis(25);
const MAX_CHECKPOINT_BYTES: u64 = 4096;
const CHECKPOINT_BYTES: u64 = 1024 * 1024;
const STRONG_DATE_AGE: Duration = Duration::from_secs(60);
const RETRY_MESSAGE: &str = "Передача оригинала прервана. Повтор продолжит доступную загрузку.";
const FRESH_RETRY_MESSAGE: &str = "Передача оригинала прервана. Повтор начнёт загрузку заново.";

#[derive(Deserialize, Serialize)]
struct Checkpoint {
    key: String,
    resource: String,
    validator: Validator,
    total: u64,
    received: u64,
    prefix: String,
}

#[derive(Deserialize, Serialize)]
enum Validator {
    Etag(String),
    Modified(String),
}

impl Validator {
    fn value(&self) -> &str {
        match self {
            Self::Etag(value) | Self::Modified(value) => value,
        }
    }

    fn header(&self) -> &'static str {
        match self {
            Self::Etag(_) => "etag",
            Self::Modified(_) => "last-modified",
        }
    }

    fn valid(&self) -> bool {
        match self {
            Self::Etag(value) => strong_etag(value),
            Self::Modified(value) => httpdate::parse_http_date(value).is_ok(),
        }
    }
}

pub(super) fn fetch(
    directory: &Path,
    identity: &str,
    candidate: &DownloadCandidate,
    cancelled: &AtomicBool,
) -> Result<(Arc<AudioStaging>, Option<PreparedFileGuard>), String> {
    let key = slots::claim(directory, identity, cancelled)?;
    let ready = acquire_ready(directory, cancelled, READY_WAIT)?;
    let retained = key.retained(cancelled)?;
    let slot = retained.as_ref();
    let mut file = if let Some(slot) = slot {
        resume_options(true)
            .open(&slot.part)
            .map_err(|_| "Не удалось открыть незавершённую загрузку.")?
    } else {
        resume_options(true)
            .create_new(true)
            .open(ready.path())
            .map_err(|_| "Не удалось подготовить проверку оригинала.")?
    };
    let retry_message = if slot.is_some() {
        RETRY_MESSAGE
    } else {
        FRESH_RETRY_MESSAGE
    };
    let discard_checkpoint = || {
        if let Some(slot) = slot {
            let _ = fs::remove_file(&slot.state);
        }
    };
    let resource = resource(&candidate.url);
    let checkpoint = slot.and_then(|slot| {
        checkpoint(
            &slot.state,
            &mut file,
            &slot.key,
            &resource,
            candidate.bytes,
        )
    });
    let offset = checkpoint.as_ref().map_or(0, |(saved, _)| saved.received);
    let agent: Agent = Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_recv_response(Some(Duration::from_secs(6)))
        .timeout_recv_body(Some(Duration::from_secs(30)))
        .middleware(
            |req: ureq::http::Request<ureq::SendBody<'_>>,
             next: ureq::middleware::MiddlewareNext<'_>| {
                crate::providers::http_cooldown_for(
                    req,
                    next,
                    Some(crate::telemetry::diagnostics::caller(
                        "media_source",
                        "ureq_download",
                        "original_download",
                    )),
                )
            },
        )
        .build()
        .into();
    let mut request = agent
        .get(candidate.url.as_str())
        .header("accept-encoding", "identity");
    for (name, value) in &candidate.headers {
        request = request.header(name, value);
    }
    if let Some((saved, _)) = &checkpoint {
        request = request
            .header("range", format!("bytes={offset}-"))
            .header("if-range", saved.validator.value());
    }
    check_cancelled(cancelled)?;
    let mut response = request.call().map_err(|error| {
        request_limit("Сервер оригинала", &error).unwrap_or_else(|| retry_message.to_owned())
    })?;
    if let Some(message) = response_limit("Сервер оригинала", &response) {
        return Err(message);
    }
    if header(&response, "content-encoding").is_some_and(|name| name != "identity") {
        return Err("Передача оригинала использовала недопустимое кодирование.".into());
    }
    let length = header(&response, "content-length")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Некорректный размер оригинала.")?;
    let (mut state, mut digest, start, total) = match (response.status().as_u16(), checkpoint) {
        (206, Some((state, digest))) if valid_range(&response, &state, length) => {
            let total = state.total;
            (Some(state), digest, offset, Some(total))
        }
        (200, _) => {
            discard_checkpoint();
            let total = candidate.bytes.or(length);
            if candidate
                .bytes
                .zip(length)
                .is_some_and(|(expected, served)| expected != served)
            {
                return Err("Размер оригинала не совпадает с карточкой.".into());
            }
            let state = slot.and_then(|slot| {
                total
                    .zip(validator(&response))
                    .map(|(total, validator)| Checkpoint {
                        key: slot.key.clone(),
                        resource,
                        validator,
                        total,
                        received: 0,
                        prefix: String::new(),
                    })
            });
            (state, Sha256::new(), 0, total)
        }
        (206 | 416, _) => {
            discard_checkpoint();
            return Err("Сервер вернул неверный диапазон оригинала.".into());
        }
        (status, _) => return Err(format!("Сервер оригинала вернул HTTP {status}.")),
    };
    if total.is_some_and(|len| len == 0 || len > MAX_STAGED_AUDIO_BYTES) {
        return Err("Размер оригинала выходит за пределы загрузки.".into());
    }
    file.set_len(start)
        .map_err(|_| "Не удалось подготовить файл загрузки.")?;
    file.seek(std::io::SeekFrom::Start(start))
        .map_err(|_| "Не удалось продолжить загрузку.")?;

    let mut body = response.body_mut().as_reader();
    let mut received = start;
    let mut buffer = vec![0_u8; 64 * 1024];
    let transfer = loop {
        if cancelled.load(Ordering::Acquire) {
            break Err("Загрузка звука отменена.");
        }
        let count = match body.read(&mut buffer) {
            Ok(0) => break Ok(()),
            Ok(count) => count,
            Err(_) => break Err(retry_message),
        };
        if cancelled.load(Ordering::Acquire) {
            break Err("Загрузка звука отменена.");
        }
        received += count as u64;
        if received > total.unwrap_or(MAX_STAGED_AUDIO_BYTES) {
            return Err("Сервер превысил допустимый размер оригинала.".into());
        }
        file.write_all(&buffer[..count])
            .map_err(|_| "Не удалось записать оригинал.")?;
        digest.update(&buffer[..count]);
        if let Some(slot) = slot
            && state.as_ref().is_some_and(|saved| {
                saved.received == 0 || received - saved.received >= CHECKPOINT_BYTES
            })
        {
            write_checkpoint(&slot.state, &file, &mut state, received, &digest)?;
        }
    };
    if transfer.is_err() || total.is_some_and(|len| received != len) {
        if let Some(slot) = slot {
            write_checkpoint(&slot.state, &file, &mut state, received, &digest)?;
        }
        return Err(transfer.err().unwrap_or(retry_message).to_owned());
    }
    check_cancelled(cancelled)?;
    if received == 0 {
        return Err("Сервер вернул пустой оригинал.".into());
    }
    if let Some(expected) = candidate.sha1 {
        file.rewind()
            .map_err(|_| "Не удалось прочитать оригинал для проверки.")?;
        let mut hash = Sha1::new();
        std::io::copy(&mut file, &mut hash).map_err(|_| "Не удалось проверить хэш оригинала.")?;
        if <[u8; 20]>::from(hash.finalize()) != expected {
            file.set_len(0).map_err(|_| "Хэш оригинала не совпал.")?;
            discard_checkpoint();
            return Err("Хэш оригинала не совпал.".into());
        }
    }
    file.sync_all()
        .map_err(|_| "Не удалось завершить запись оригинала.")?;
    drop(file);
    check_cancelled(cancelled)?;
    if let Some(slot) = slot {
        fs::rename(&slot.part, ready.path())
            .map_err(|_| "Не удалось передать оригинал на проверку.")?;
        let _ = fs::remove_file(&slot.state);
    }
    let guard = local_original::open_guard(ready.path())?;
    let path = local_original::bound_path(ready.path(), guard.as_ref())?;
    verify_ready(
        path,
        received,
        digest.finalize().into(),
        cancelled,
        &mut buffer,
    )?;
    let ready = Arc::new(ready);
    let guard = guard.map(|guard| guard.retain_staged_audio(Arc::clone(&ready)));
    Ok((ready, guard))
}

fn verify_ready(
    path: &Path,
    received: u64,
    digest: [u8; 32],
    cancelled: &AtomicBool,
    buffer: &mut [u8],
) -> Result<(), String> {
    let unavailable = || crate::tr!("playback.source-file-unavailable").to_owned();
    let mut file = File::open(path)
        .map_err(|_| unavailable())?
        .take(received + 1);
    let mut actual = Sha256::new();
    loop {
        check_cancelled(cancelled)?;
        let count = file.read(buffer).map_err(|_| unavailable())?;
        if count == 0 {
            break;
        }
        actual.update(&buffer[..count]);
    }
    if file.limit() != 1 || <[u8; 32]>::from(actual.finalize()) != digest {
        return Err(unavailable());
    }
    Ok(())
}

fn acquire_ready(
    directory: &Path,
    cancelled: &AtomicBool,
    wait: Duration,
) -> Result<AudioStaging, String> {
    let deadline = Instant::now() + wait;
    loop {
        check_cancelled(cancelled)?;
        if let Some(ready) = AudioStaging::try_ready(directory)
            .map_err(|_| "Не удалось подготовить проверку оригинала.")?
        {
            return Ok(ready);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Места для проверки оригиналов заняты. Повторите попытку.".into());
        }
        thread::sleep(remaining.min(READY_POLL));
    }
}

fn resume_options(read: bool) -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(read).write(true).create(true).truncate(false);
    #[cfg(windows)]
    options.share_mode(0);
    options
}

fn claim_transfer(path: &Path) -> Result<File, &'static str> {
    let busy = "Оригинал уже загружается в этом профиле.";
    let file = resume_options(false).open(path).map_err(|_| busy)?;
    // On Unix a distinct open handle can access the same file. Hold an
    // advisory lock on the stable claim file until this transfer exits.
    #[cfg(unix)]
    file.try_lock().map_err(|_| busy)?;
    Ok(file)
}

fn checkpoint(
    path: &Path,
    file: &mut File,
    key: &str,
    resource: &str,
    bytes: Option<u64>,
) -> Option<(Checkpoint, Sha256)> {
    let input = File::open(path).ok()?;
    if input.metadata().ok()?.len() > MAX_CHECKPOINT_BYTES {
        return None;
    }
    let state: Checkpoint = serde_json::from_reader(input).ok()?;
    if state.key != key
        || state.resource != resource
        || !state.validator.valid()
        || state.received == 0
        || state.received >= state.total
        || state.total > MAX_STAGED_AUDIO_BYTES
        || bytes.is_some_and(|bytes| bytes != state.total)
    {
        return None;
    }
    file.rewind().ok()?;
    let mut prefix = file.take(state.received);
    let mut digest = Sha256::new();
    if std::io::copy(&mut prefix, &mut digest).ok()? != state.received
        || format!("{:x}", digest.clone().finalize()) != state.prefix
    {
        return None;
    }
    Some((state, digest))
}

fn write_checkpoint(
    path: &Path,
    file: &File,
    state: &mut Option<Checkpoint>,
    received: u64,
    digest: &Sha256,
) -> Result<(), String> {
    let Some(state) = state
        .as_mut()
        .filter(|state| state.received < received && received < state.total)
    else {
        return Ok(());
    };
    let mut save = || -> std::io::Result<()> {
        file.sync_data()?;
        state.received = received;
        state.prefix = format!("{:x}", digest.clone().finalize());
        let payload = serde_json::to_vec(state)?;
        if payload.len() as u64 > MAX_CHECKPOINT_BYTES {
            return Err(std::io::Error::other(
                "Состояние загрузки превышает допустимый размер.",
            ));
        }
        let staged = path.with_extension("next");
        let mut atomic = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        atomic.write_all(&payload)?;
        atomic.sync_all()?;
        drop(atomic);
        fs::rename(staged, path)
    };
    save().map_err(|_| "Не удалось сохранить состояние незавершённой загрузки.".into())
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Загрузка звука отменена.".into());
    }
    Ok(())
}

fn strong_etag(value: &str) -> bool {
    (2..=512).contains(&value.len())
        && value.starts_with('"')
        && value.ends_with('"')
        && value.as_bytes()[1..value.len() - 1]
            .iter()
            .all(|byte| *byte == b'!' || (0x23..=0x7e).contains(byte))
}

fn validator(response: &Response<Body>) -> Option<Validator> {
    if let Some(etag) = header(response, "etag") {
        return strong_etag(etag).then(|| Validator::Etag(etag.to_owned()));
    }
    let modified = header(response, "last-modified")?;
    let date = httpdate::parse_http_date(header(response, "date")?).ok()?;
    let change = httpdate::parse_http_date(modified).ok()?;
    (date.duration_since(change).ok()? >= STRONG_DATE_AGE)
        .then(|| Validator::Modified(modified.to_owned()))
}

fn header<'a>(response: &'a Response<Body>, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

fn valid_range(response: &Response<Body>, state: &Checkpoint, length: Option<u64>) -> bool {
    header(response, state.validator.header()) == Some(state.validator.value())
        && header(response, "content-range")
            == Some(
                format!(
                    "bytes {}-{}/{}",
                    state.received,
                    state.total - 1,
                    state.total
                )
                .as_str(),
            )
        && length.is_none_or(|length| length == state.total - state.received)
}

fn resource(url: &url::Url) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!(
            "{}{}",
            url.origin().ascii_serialization(),
            url.path()
        ))
    )
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    use super::*;

    #[test]
    fn a_transfer_has_one_live_claim() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("download.lock");
        let first = claim_transfer(&path).unwrap();
        assert!(claim_transfer(&path).is_err());
        drop(first);
        assert!(claim_transfer(&path).is_ok());
    }

    #[test]
    fn a_reassigned_slot_cannot_reuse_a_checkpoint_from_another_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("checkpoint.json");
        let mut part = tempfile::tempfile_in(directory.path()).unwrap();
        part.write_all(b"prefix").unwrap();
        let state = Checkpoint {
            key: "old".into(),
            resource: "same-origin-path".into(),
            validator: Validator::Etag("\"fixture\"".into()),
            total: 10,
            received: 6,
            prefix: format!("{:x}", Sha256::digest(b"prefix")),
        };
        fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(checkpoint(&path, &mut part, "old", &state.resource, Some(10)).is_some());
        assert!(checkpoint(&path, &mut part, "current", &state.resource, Some(10)).is_none());
    }

    #[test]
    fn full_ready_budget_does_not_evict_a_checkpoint_and_wait_can_be_cancelled() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path();
        let available = AtomicBool::new(false);
        let mut checkpoints = Vec::new();
        let mut admissions = Vec::new();
        for index in 0..slots::SLOTS {
            let admission =
                slots::acquire(directory, &format!("retained-{index}"), &available).unwrap();
            let slot = admission.slot.as_ref().unwrap();
            fs::write(&slot.part, b"saved part").unwrap();
            fs::write(&slot.state, b"saved state").unwrap();
            checkpoints.push((slot.part.clone(), slot.state.clone()));
            admissions.push(admission);
        }
        drop(admissions);
        let held: Vec<_> = (0..8)
            .map(|_| acquire_ready(directory, &available, Duration::ZERO).unwrap())
            .collect();
        assert_eq!(
            acquire_ready(directory, &available, Duration::ZERO).unwrap_err(),
            "Места для проверки оригиналов заняты. Повторите попытку."
        );
        let cancelled = AtomicBool::new(false);
        let candidate = DownloadCandidate::new(url::Url::parse("http://127.0.0.1:1/").unwrap());
        let key = format!("{:x}", Sha256::digest("new"));
        let claim = directory
            .join("checkpoint-v2")
            .join("claims")
            .join(format!("{key}.lock"));
        thread::scope(|scope| {
            let worker = scope.spawn(|| fetch(directory, "new", &candidate, &cancelled));
            let deadline = Instant::now() + Duration::from_secs(5);
            while !claim.exists() {
                assert!(
                    Instant::now() < deadline,
                    "the transfer did not claim its key"
                );
                thread::sleep(READY_POLL);
            }
            assert_eq!(
                fetch(directory, "new", &candidate, &available).unwrap_err(),
                "Оригинал уже загружается в этом профиле."
            );
            cancelled.store(true, Ordering::Release);
            assert_eq!(
                worker.join().unwrap().unwrap_err(),
                "Загрузка звука отменена."
            );
        });
        for (part, state) in checkpoints {
            assert_eq!(fs::read(part).unwrap(), b"saved part");
            assert_eq!(fs::read(state).unwrap(), b"saved state");
        }
        drop(held);
        assert!(slots::claim(directory, "new", &available).is_ok());
    }

    #[test]
    fn full_slots_allow_an_original_without_retaining_a_new_checkpoint() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path();
        let available = AtomicBool::new(false);
        let occupy = |index| {
            let admission =
                slots::acquire(directory, &format!("held-{index}"), &available).unwrap();
            let slot = admission.slot.as_ref().unwrap();
            fs::write(&slot.part, b"held data").unwrap();
            fs::write(&slot.state, b"held checkpoint").unwrap();
            admission
        };
        let mut held: Vec<_> = (0..slots::SLOTS).map(&occupy).collect();
        let ready_paths = || {
            fs::read_dir(directory.join("ready-v1"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == "ready")
                })
                .collect::<Vec<_>>()
        };
        let bytes = vec![b'a'; 128 * 1024];
        for (correct_hash, cancel) in [(true, false), (false, false), (true, true)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let mut candidate = DownloadCandidate::new(
                url::Url::parse(&format!("http://{address}/original")).unwrap(),
            );
            candidate.bytes = Some(bytes.len() as u64);
            let digest_input: &[u8] = if correct_hash { &bytes } else { b"wrong" };
            candidate.sha1 = Some(Sha1::digest(digest_input).into());
            let cancelled = AtomicBool::new(false);
            let result = thread::scope(|scope| {
                let server = scope.spawn(|| {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(error)
                                if error.kind() == std::io::ErrorKind::WouldBlock
                                    && Instant::now() < deadline =>
                            {
                                thread::sleep(Duration::from_millis(5));
                            }
                            Err(error) => panic!("the full cache must allow an HTTP request: {error}"),
                        }
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
                    let mut request = String::new();
                    {
                        let mut reader = BufReader::new(&stream);
                        while !request.ends_with("\r\n\r\n") {
                            assert_ne!(reader.read_line(&mut request).unwrap(), 0);
                        }
                    }
                    let request = request.to_ascii_lowercase();
                    assert!(!request.contains("\r\nrange:") && !request.contains("\r\nif-range:"));
                    if correct_hash && !cancel {
                        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
                        probe.set_nonblocking(true).unwrap();
                        let address = probe.local_addr().unwrap();
                        let candidate = DownloadCandidate::new(
                            url::Url::parse(&format!("http://{address}/duplicate")).unwrap(),
                        );
                        let assert_no_duplicate = || {
                            let error = fetch(directory, "fresh", &candidate, &available).unwrap_err();
                            assert_eq!(error, "Оригинал уже загружается в этом профиле.");
                            assert!(matches!(
                                probe.accept(),
                                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
                            ));
                        };
                        assert_no_duplicate();
                        assert!(slots::acquire(directory, "unrelated", &available)
                            .unwrap().slot.is_none());
                        drop(held.pop().unwrap());
                        assert_no_duplicate();
                        held.push(occupy(slots::SLOTS - 1));
                    }
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"fresh\"\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
                    let split = 64 * 1024;
                    stream.write_all(&bytes[..split]).unwrap();
                    if cancel {
                        let deadline = Instant::now() + Duration::from_secs(5);
                        while !ready_paths()
                            .iter()
                            .any(|path| path.metadata().is_ok_and(|metadata| metadata.len() > 0))
                        {
                            assert!(Instant::now() < deadline, "the fresh transfer did not write");
                            thread::sleep(Duration::from_millis(5));
                        }
                        cancelled.store(true, Ordering::Release);
                    }
                    let remaining = stream.write_all(&bytes[split..]);
                    if !cancel {
                        remaining.unwrap();
                    }
                });
                let result = fetch(directory, "fresh", &candidate, &cancelled);
                server.join().unwrap();
                result
            });
            if cancel {
                assert_eq!(result.unwrap_err(), "Загрузка звука отменена.");
            } else if correct_hash {
                let (ready, guard) = result.unwrap();
                assert_eq!(fs::read(ready.path()).unwrap(), bytes);
                assert_eq!(ready_paths().len(), 1);
                drop(guard);
                drop(ready);
            } else {
                assert_eq!(result.unwrap_err(), "Хэш оригинала не совпал.");
            }
            assert!(ready_paths().is_empty());
            for admission in &held {
                let slot = admission.slot.as_ref().unwrap();
                assert_eq!(fs::read(&slot.part).unwrap(), b"held data");
                assert_eq!(fs::read(&slot.state).unwrap(), b"held checkpoint");
            }
        }
    }

    #[test]
    fn ready_bytes_must_match_the_transfer_even_after_a_valid_length_download() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("download.ready");
        let digest = Sha256::digest(b"original").into();
        let cancelled = AtomicBool::new(false);
        let mut buffer = [0; 4];
        fs::write(&path, b"original").unwrap();
        verify_ready(&path, 8, digest, &cancelled, &mut buffer).unwrap();
        fs::write(&path, b"replaced").unwrap();
        assert!(verify_ready(&path, 8, digest, &cancelled, &mut buffer).is_err());
    }
}
