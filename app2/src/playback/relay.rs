use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use ureq::{Body, http::Response};

use crate::{
    providers::OpenSubsonicStream,
    storage::{Account, Store},
};

use super::video::source::TorrServerStream;

const MAX_CONNECTIONS: usize = 4;
const HEADER_LIMIT: usize = 8192;
const ACCOUNT_CHECK_INTERVAL: Duration = Duration::from_secs(1);

enum Upstream {
    TorrServer {
        endpoint: String,
        agent: ureq::Agent,
    },
    Jellyfin {
        stream: Box<crate::providers::jellyfin_video::DirectStream>,
        agent: ureq::Agent,
        account: Account,
        store: Store,
    },
    OpenSubsonic {
        stream: Box<OpenSubsonicStream>,
        account: Account,
        store: Store,
    },
}

impl Upstream {
    fn account_is_current(&self) -> bool {
        let (account, store) = match self {
            Self::OpenSubsonic { account, store, .. } | Self::Jellyfin { account, store, .. } => {
                (account, store)
            }
            Self::TorrServer { .. } => return true,
        };
        store.account_binding_is_current(account).unwrap_or(false)
    }

    fn request(
        &self,
        method: &str,
        range: Option<&str>,
        stopped: &AtomicBool,
    ) -> Option<Response<Body>> {
        if stopped.load(Ordering::Acquire) {
            return None;
        }
        match self {
            Self::TorrServer { endpoint, agent } => {
                let mut request = if method == "HEAD" {
                    agent.head(endpoint)
                } else {
                    agent.get(endpoint)
                }
                .header("accept-encoding", "identity");
                if let Some(range) = range {
                    request = request.header("range", range);
                }
                request.call().ok()
            }
            Self::Jellyfin { stream, agent, .. } => self
                .account_is_current()
                .then(|| stream.request(agent, method, range))
                .flatten(),
            Self::OpenSubsonic { stream, .. } => stream
                .request(range, stopped, || self.account_is_current())
                .ok(),
        }
    }
}

pub(super) struct Relay {
    url: String,
    stopped: Arc<AtomicBool>,
    sockets: Arc<Mutex<HashMap<usize, TcpStream>>>,
}

impl Relay {
    fn video_agent(provider: &'static str) -> ureq::Agent {
        let caller =
            crate::telemetry::diagnostics::caller(provider, "ureq_relay", "playback_relay");
        ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_resolve(Some(Duration::from_secs(5)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(5)))
            .middleware(
                move |req: ureq::http::Request<ureq::SendBody<'_>>,
                      next: ureq::middleware::MiddlewareNext<'_>| {
                    crate::telemetry::diagnostics::observe(req, next, caller)
                },
            )
            .build()
            .into()
    }

    pub(super) fn jellyfin(
        stream: crate::providers::jellyfin_video::DirectStream,
        account: Account,
        store: Store,
    ) -> std::io::Result<Self> {
        let agent = Self::video_agent(crate::providers::ProviderId::Jellyfin.as_str());
        Self::start(Upstream::Jellyfin {
            stream: Box::new(stream),
            account,
            store,
            agent,
        })
    }

    pub(super) fn torrserver(source: &TorrServerStream) -> std::io::Result<Self> {
        let agent = Self::video_agent("torrserver");
        Self::start(Upstream::TorrServer {
            endpoint: source.input().to_owned(),
            agent,
        })
    }

    pub(super) fn opensubsonic(
        stream: Box<OpenSubsonicStream>,
        account: Account,
    ) -> std::io::Result<Self> {
        let store = Store::open_default().map_err(std::io::Error::other)?;
        Self::start(Upstream::OpenSubsonic {
            stream,
            account,
            store,
        })
    }

    fn start(upstream: Upstream) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let mut token = [0u8; 32];
        getrandom::fill(&mut token)
            .map_err(|_| std::io::Error::other("Не удалось создать защищённый адрес потока."))?;
        let capability = format!(
            "/{}",
            token.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let stopped = Arc::new(AtomicBool::new(false));
        let shutdown = stopped.clone();
        let upstream = Arc::new(upstream);
        let path: Arc<str> = capability.as_str().into();
        let active = Arc::new(AtomicUsize::new(0));
        let sockets = Arc::new(Mutex::new(HashMap::new()));
        let worker_sockets = sockets.clone();
        let next_id = AtomicUsize::new(0);
        thread::Builder::new()
            .name("mediadeka-stream-relay".into())
            .spawn(move || {
                let mut check_account_at = Instant::now();
                while !shutdown.load(Ordering::Acquire) {
                    if Instant::now() >= check_account_at {
                        if !upstream.account_is_current() {
                            close(&shutdown, &worker_sockets);
                            break;
                        }
                        check_account_at = Instant::now() + ACCOUNT_CHECK_INTERVAL;
                    }
                    match listener.accept() {
                        Ok((socket, peer)) if peer.ip().is_loopback() => {
                            if active
                                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                                    (n < MAX_CONNECTIONS).then_some(n + 1)
                                })
                                .is_err()
                            {
                                continue;
                            }
                            let id = next_id.fetch_add(1, Ordering::Relaxed);
                            let Ok(copy) = socket.try_clone() else {
                                active.fetch_sub(1, Ordering::Release);
                                continue;
                            };
                            let mut registered = worker_sockets.lock().unwrap();
                            if shutdown.load(Ordering::Acquire) {
                                active.fetch_sub(1, Ordering::Release);
                                continue;
                            }
                            registered.insert(id, copy);
                            drop(registered);
                            let sockets = worker_sockets.clone();
                            let permit = active.clone();
                            let shutdown = shutdown.clone();
                            let path = path.clone();
                            let upstream = upstream.clone();
                            if thread::Builder::new()
                                .name("mediadeka-stream-range".into())
                                .spawn(move || {
                                    let _permit = Permit {
                                        active: permit,
                                        sockets,
                                        id,
                                    };
                                    serve(socket, &path, upstream, &shutdown);
                                })
                                .is_err()
                            {
                                active.fetch_sub(1, Ordering::Release);
                                worker_sockets.lock().unwrap().remove(&id);
                            }
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10))
                        }
                        Err(_) => {
                            close(&shutdown, &worker_sockets);
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            url: format!("http://{address}{capability}"),
            stopped,
            sockets,
        })
    }

    pub(super) fn input(&self) -> &str {
        &self.url
    }

    pub(super) fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        close(&self.stopped, &self.sockets);
    }
}

fn close(stopped: &AtomicBool, sockets: &Mutex<HashMap<usize, TcpStream>>) {
    stopped.store(true, Ordering::Release);
    for socket in sockets.lock().unwrap().values() {
        let _ = socket.shutdown(Shutdown::Both);
    }
}

struct Permit {
    active: Arc<AtomicUsize>,
    sockets: Arc<Mutex<HashMap<usize, TcpStream>>>,
    id: usize,
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.sockets.lock().unwrap().remove(&self.id);
        self.active.fetch_sub(1, Ordering::Release);
    }
}

fn valid_range(value: &str) -> bool {
    let Some((start, end)) = value.strip_prefix("bytes=").and_then(|v| v.split_once('-')) else {
        return false;
    };
    decimal(start)
        .is_some_and(|start| end.is_empty() || decimal(end).is_some_and(|end| start <= end))
}

fn fail(socket: &mut TcpStream, status: &str) {
    let _ = write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

fn serve(mut socket: TcpStream, path: &str, upstream: Arc<Upstream>, stopped: &AtomicBool) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
    let header_deadline = Instant::now() + Duration::from_secs(3);
    let _ = socket.set_write_timeout(Some(Duration::from_secs(3)));
    let mut request = Vec::new();
    let mut bytes = [0; 1024];
    while request.len() < HEADER_LIMIT && !request.ends_with(b"\r\n\r\n") {
        if stopped.load(Ordering::Acquire) || Instant::now() >= header_deadline {
            return;
        }
        match socket.read(&mut bytes) {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Ok(0) | Err(_) => return,
            Ok(count) => request.extend_from_slice(&bytes[..count]),
        }
    }
    if request.len() > HEADER_LIMIT || !request.ends_with(b"\r\n\r\n") {
        fail(&mut socket, "400 Bad Request");
        return;
    }
    let Ok(request) = std::str::from_utf8(&request) else {
        fail(&mut socket, "400 Bad Request");
        return;
    };
    let mut lines = request.split("\r\n");
    let Some(first) = lines.next() else {
        return;
    };
    let mut parts = first.split_whitespace();
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        fail(&mut socket, "400 Bad Request");
        return;
    };
    if !matches!(method, "GET" | "HEAD")
        || target != path
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
    {
        fail(&mut socket, "404 Not Found");
        return;
    }
    let mut range = None;
    for line in lines.filter(|line| !line.is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            fail(&mut socket, "400 Bad Request");
            return;
        };
        if method == "GET" && name.eq_ignore_ascii_case("range") {
            if range.is_some() || !valid_range(value.trim()) {
                fail(&mut socket, "400 Bad Request");
                return;
            }
            range = Some(value.trim());
        }
    }
    let open_subsonic = matches!(*upstream, Upstream::OpenSubsonic { .. });
    let response = upstream.request(method, range, stopped);
    drop(upstream);
    let Some(mut response) = response else {
        fail(&mut socket, "502 Bad Gateway");
        return;
    };
    let code = response.status().as_u16();
    let headers = response.headers();
    if code == 416
        && open_subsonic
        && let Some(size) = unsatisfied_size(headers, range)
    {
        let _ = write!(
            socket,
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        return;
    }
    if code != 200 && code != 206 || (range.is_some() != (code == 206)) {
        fail(&mut socket, "502 Bad Gateway");
        return;
    }
    if headers.contains_key("transfer-encoding")
        || headers.get_all("content-length").iter().count() != 1
        || headers.get_all("content-encoding").iter().count() > 1
        || headers.get("content-encoding").is_some_and(|v| {
            v.to_str()
                .map_or(true, |v| !v.eq_ignore_ascii_case("identity"))
        })
    {
        fail(&mut socket, "502 Bad Gateway");
        return;
    }
    let Some(length) = headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(decimal)
    else {
        fail(&mut socket, "502 Bad Gateway");
        return;
    };
    let content_range = headers.get("content-range").and_then(|v| v.to_str().ok());
    if code == 206
        && (headers.get_all("content-range").iter().count() != 1
            || !content_range
                .is_some_and(|v| valid_content_range(v, length, range.unwrap_or_default())))
    {
        fail(&mut socket, "502 Bad Gateway");
        return;
    }
    let range_header = content_range
        .filter(|_| code == 206)
        .map_or(String::new(), |v| {
            let (range, total) = v.strip_prefix("bytes ").unwrap().split_once('/').unwrap();
            let (start, end) = range.split_once('-').unwrap();
            format!(
                "Content-Range: bytes {}-{}/{}\r\n",
                start.parse::<u64>().unwrap(),
                end.parse::<u64>().unwrap(),
                total.parse::<u64>().unwrap()
            )
        });
    let status = if code == 206 {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    if write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nContent-Length: {length}\r\nAccept-Ranges: bytes\r\n{range_header}Connection: close\r\n\r\n").is_err() { return; }
    if method == "HEAD" {
        return;
    }
    let mut reader = response.body_mut().as_reader();
    let mut buffer = [0u8; 32768];
    let mut remaining = length;
    while remaining > 0 && !stopped.load(Ordering::Acquire) {
        let count = buffer.len().min(remaining.min(usize::MAX as u64) as usize);
        match reader.read(&mut buffer[..count]) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if socket.write_all(&buffer[..count]).is_err() {
                    break;
                }
                remaining -= count as u64;
            }
        }
    }
}

fn unsatisfied_size(headers: &ureq::http::HeaderMap, requested: Option<&str>) -> Option<u64> {
    if headers.get_all("content-range").iter().count() != 1 {
        return None;
    }
    let size = headers
        .get("content-range")?
        .to_str()
        .ok()?
        .strip_prefix("bytes */")
        .and_then(decimal)?;
    let start = decimal(requested?.strip_prefix("bytes=")?.split_once('-')?.0)?;
    (start >= size).then_some(size)
}

fn decimal(value: &str) -> Option<u64> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn valid_content_range(value: &str, length: u64, requested: &str) -> bool {
    let Some((range, total)) = value.strip_prefix("bytes ").and_then(|v| v.split_once('/')) else {
        return false;
    };
    let Some((start, end)) = range.split_once('-') else {
        return false;
    };
    let (Some(start), Some(end), Some(total)) = (decimal(start), decimal(end), decimal(total))
    else {
        return false;
    };
    let Some((wanted_start, wanted_end)) = requested
        .strip_prefix("bytes=")
        .and_then(|v| v.split_once('-'))
    else {
        return false;
    };
    let Ok(wanted_start) = wanted_start.parse::<u64>() else {
        return false;
    };
    start == wanted_start
        && start <= end
        && end < total
        && (wanted_end.is_empty() || wanted_end.parse::<u64>().is_ok_and(|wanted| end <= wanted))
        && end.checked_sub(start).and_then(|n| n.checked_add(1)) == Some(length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{self, Credentials, OpenSubsonicAuth, ProviderId, StreamOffer};
    use std::{
        io::{BufRead, BufReader},
        net::SocketAddr,
    };

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn request(relay: &Relay, method: &str, path: &str, extra: &str) -> String {
        let url = url::Url::parse(relay.input()).unwrap();
        let mut socket = TcpStream::connect(("127.0.0.1", url.port().unwrap())).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            socket,
            "{method} {path} HTTP/1.1\r\nHost: local\r\n{extra}\r\n"
        )
        .unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        response
    }

    fn endpoint(address: SocketAddr) -> String {
        format!("http://{address}/stream?link={HASH}&index=1&play")
    }

    fn torrserver(endpoint: &str) -> Relay {
        Relay::torrserver(&TorrServerStream::parse(endpoint).unwrap()).unwrap()
    }

    fn fixture(response: String) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let thread = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") && reader.read_line(&mut request).unwrap() > 0 {}
            let length = request.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            });
            if let Some(length) = length {
                let mut form = vec![0; length];
                reader.read_exact(&mut form).unwrap();
                request.push_str(std::str::from_utf8(&form).unwrap());
            }
            socket.write_all(response.as_bytes()).unwrap();
            request
        });
        (endpoint(address), thread)
    }

    #[test]
    fn video_relay_diagnostics_distinguish_jellyfin_and_torrserver() {
        use crate::telemetry::diagnostics;

        let _test = diagnostics::tests::DIAGNOSTICS_TEST.lock().unwrap();
        diagnostics::start();
        let action = diagnostics::Action::page(ProviderId::Jellyfin, "relay_test").unwrap();
        diagnostics::with_action(Some(action), || {
            for provider in [ProviderId::Jellyfin.as_str(), "torrserver"] {
                let (endpoint, upstream) = fixture(
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                );
                assert_eq!(
                    Relay::video_agent(provider)
                        .get(endpoint)
                        .call()
                        .unwrap()
                        .status(),
                    200
                );
                upstream.join().unwrap();
            }
        });
        diagnostics::stop();
        let report = diagnostics::report().unwrap();
        diagnostics::clear();

        let report: serde_json::Value = serde_json::from_slice(&report).unwrap();
        let providers: Vec<_> = report["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| {
                event["action_id"] == action.id()
                    && event["transport"] == "ureq_relay"
                    && event["kind"] == "http_response"
                    && event["operation"] == "playback_relay"
            })
            .filter_map(|event| event["provider"].as_str())
            .collect();
        assert_eq!(providers, ["jellyfin", "torrserver"]);
    }

    #[test]
    fn relay_forwards_only_single_range_and_validated_headers() {
        let (source, upstream) = fixture("HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 2-4/10\r\nSet-Cookie: private=1\r\nConnection: close\r\n\r\ncde".into());
        let relay = torrserver(&source);
        let path = url::Url::parse(relay.input()).unwrap().path().to_owned();
        let response = request(
            &relay,
            "GET",
            &path,
            "Range: bytes=2-4\r\nCookie: local=secret\r\nAuthorization: Basic secret\r\n",
        );
        let upstream = upstream.join().unwrap().to_ascii_lowercase();
        assert!(upstream.contains("range: bytes=2-4"));
        assert!(!upstream.contains("authorization:"));
        assert!(!upstream.contains("cookie:"));
        assert!(response.starts_with("HTTP/1.1 206"));
        assert!(response.ends_with("cde"));
        assert!(!response.to_ascii_lowercase().contains("set-cookie"));
    }

    #[test]
    fn opensubsonic_posts_authenticated_range_and_retires_stale_binding() {
        let (endpoint, upstream) = fixture("HTTP/1.1 206 Partial Content\r\nContent-Type: audio/flac\r\nContent-Length: 3\r\nContent-Range: bytes 2-4/10\r\nSet-Cookie: private=1\r\nConnection: close\r\n\r\ncde".into());
        let server = url::Url::parse(&endpoint)
            .unwrap()
            .origin()
            .ascii_serialization();
        let provider = ProviderId::OpenSubsonic;
        let StreamOffer::OpenSubsonic(stream) = providers::direct_stream(
            provider,
            Some(&Credentials::OpenSubsonic {
                server,
                username: "fixture".into(),
                auth: OpenSubsonicAuth::ApiKey {
                    key: "fixture-key".into(),
                },
            }),
            "fixture-track",
            false,
            &AtomicBool::new(false),
        )
        .unwrap() else {
            panic!("expected an authenticated OpenSubsonic stream");
        };
        let profile = tempfile::tempdir().unwrap();
        let store = Store::open(profile.path()).unwrap();
        let db = rusqlite::Connection::open(profile.path().join("mediadeka.sqlite3")).unwrap();
        db.execute_batch(
            "INSERT INTO account VALUES ('opensubsonic', 'profile', 'Fixture',
                '{\"home\":false,\"profile_selection\":false,\"device_code\":false}', 'before');
             INSERT INTO account_source VALUES ('opensubsonic', 'profile');",
        )
        .unwrap();
        let account = store.account(provider, "profile").unwrap().unwrap();
        let relay = Relay::start(Upstream::OpenSubsonic {
            stream,
            account,
            store,
        })
        .unwrap();
        let url = url::Url::parse(relay.input()).unwrap();
        assert_eq!(url.host_str(), Some("127.0.0.1"));
        assert!(url.query().is_none());
        let response = request(
            &relay,
            "GET",
            url.path(),
            "Range: bytes=2-4\r\nAuthorization: local-secret\r\n",
        );
        assert!(response.starts_with("HTTP/1.1 206"));
        assert!(response.ends_with("cde"));
        assert!(!response.contains("fixture-key"));
        assert!(!response.to_ascii_lowercase().contains("set-cookie"));
        let reported = upstream.join().unwrap();
        let (headers, body) = reported.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /rest/stream.view HTTP/1.1\r\n"));
        assert!(headers.to_ascii_lowercase().contains("range: bytes=2-4"));
        assert!(!headers.contains("fixture-key"));
        assert!(!headers.contains("local-secret"));
        let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes()).collect();
        assert_eq!(form["apiKey"], "fixture-key");
        assert_eq!(form["id"], "fixture-track");
        assert_eq!(form["format"], "raw");

        db.execute("UPDATE account SET credential_ref = 'after'", [])
            .unwrap();
        let deadline = Instant::now() + ACCOUNT_CHECK_INTERVAL + Duration::from_secs(2);
        while !relay.stopped() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(relay.stopped());
    }

    #[test]
    fn relay_never_follows_upstream_redirects() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{}/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            target.local_addr().unwrap()
        );
        let (source, upstream) = fixture(redirect);
        let relay = torrserver(&source);
        let path = url::Url::parse(relay.input()).unwrap().path().to_owned();
        assert!(request(&relay, "GET", &path, "").starts_with("HTTP/1.1 502"));
        upstream.join().unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn wrong_capability_and_unapproved_method_never_contact_upstream() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let source = endpoint(target.local_addr().unwrap());
        let relay = torrserver(&source);
        let path = url::Url::parse(relay.input()).unwrap().path().to_owned();
        assert!(request(&relay, "GET", "/wrong", "").starts_with("HTTP/1.1 404"));
        assert!(request(&relay, "POST", &path, "").starts_with("HTTP/1.1 404"));
        assert!(
            request(&relay, "GET", &path, "Range: bytes=0-1,4-5\r\n").starts_with("HTTP/1.1 400")
        );
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn head_ignores_range_and_returns_metadata() {
        let (source, upstream) =
            fixture("HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\n".into());
        let relay = torrserver(&source);
        let path = url::Url::parse(relay.input()).unwrap().path().to_owned();
        let response = request(&relay, "HEAD", &path, "Range: bytes=2-4\r\n");
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(
            !upstream
                .join()
                .unwrap()
                .to_ascii_lowercase()
                .contains("range:")
        );
    }

    #[test]
    fn dropping_relay_closes_incomplete_clients() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let source = endpoint(target.local_addr().unwrap());
        let relay = torrserver(&source);
        let url = url::Url::parse(relay.input()).unwrap();
        let mut clients: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| {
                let mut socket = TcpStream::connect(("127.0.0.1", url.port().unwrap())).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                socket.write_all(b"GET /partial HTTP/1.1\r\n").unwrap();
                socket
            })
            .collect();
        let deadline = Instant::now() + Duration::from_secs(2);
        while relay.sockets.lock().unwrap().len() != MAX_CONNECTIONS && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(relay.sockets.lock().unwrap().len(), MAX_CONNECTIONS);
        drop(relay);
        for socket in &mut clients {
            let mut byte = [0];
            match socket.read(&mut byte) {
                Ok(0) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                    ) => {}
                result => panic!("client remained open: {result:?}"),
            }
        }
    }

    #[test]
    fn dropped_relay_bounds_stalled_upstream_body() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let source = endpoint(listener.local_addr().unwrap());
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let upstream = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
                assert!(request.len() <= HEADER_LIMIT);
            }
            assert!(request.starts_with(b"GET /stream?"));
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nx")
                .unwrap();
            ready_tx.send(()).unwrap();
            finish_rx.recv_timeout(Duration::from_secs(8)).unwrap();
        });
        let relay = torrserver(&source);
        let url = url::Url::parse(relay.input()).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", url.port().unwrap())).unwrap();
        write!(client, "GET {} HTTP/1.1\r\nHost: local\r\n\r\n", url.path()).unwrap();
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut received = Vec::new();
        let mut byte = [0];
        while !received.ends_with(b"\r\n\r\nx") {
            client.read_exact(&mut byte).unwrap();
            received.push(byte[0]);
        }
        thread::sleep(Duration::from_millis(100));
        let sockets = relay.sockets.clone();
        assert_eq!(sockets.lock().unwrap().len(), 1);
        drop(relay);
        let deadline = Instant::now() + Duration::from_secs(7);
        while !sockets.lock().unwrap().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(sockets.lock().unwrap().is_empty());
        finish_tx.send(()).unwrap();
        upstream.join().unwrap();
    }

    #[test]
    fn ranges_and_content_ranges_are_checked() {
        assert!(valid_range("bytes=12-20"));
        assert!(valid_range("bytes=12-"));
        for value in [
            "bytes=-12",
            "bytes=12-1",
            "bytes=1-2,4-5",
            "bytes=1-2\r\nX: y",
        ] {
            assert!(!valid_range(value));
        }
        assert!(valid_content_range("bytes 12-20/50", 9, "bytes=12-20"));
        assert!(!valid_content_range("bytes 13-21/50", 9, "bytes=12-20"));
        assert!(!valid_content_range("bytes 12-21/50", 10, "bytes=12-20"));
    }
}
