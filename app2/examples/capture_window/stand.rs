use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

pub(super) const ALPHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(super) const BETA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
pub(super) const PLAYLIST: &str = "cccccccccccccccccccccccccccccccc";

#[derive(Default)]
struct Log {
    items: AtomicUsize,
    admitted: AtomicUsize,
    allowed: AtomicUsize,
    base: AtomicUsize,
    held_account_requests: AtomicUsize,
    held_account_writes: AtomicUsize,
    held_account_write_failures: AtomicUsize,
    appends: Mutex<Vec<(String, String)>>,
    favorites: Mutex<Vec<(String, String)>>,
    playlist: Mutex<Vec<String>>,
    requests: Mutex<Vec<String>>,
}

pub(super) struct Stand {
    address: SocketAddr,
    log: Arc<Log>,
    stop: Arc<AtomicBool>,
    offline: Arc<AtomicBool>,
    held_account: Arc<Mutex<Option<String>>>,
    fail_items_user: Arc<Mutex<Option<String>>>,
    fail_append_track: Arc<Mutex<Option<String>>>,
    fail_favorite_track: Arc<Mutex<Option<String>>>,
}

impl Stand {
    pub(super) fn start(tracks: &[&'static str]) -> Self {
        Self::start_with_account_markers(tracks, false)
    }

    pub(super) fn start_with_account_markers(
        tracks: &[&'static str],
        account_markers: bool,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let log = Arc::new(Log::default());
        let stop = Arc::new(AtomicBool::new(false));
        let offline = Arc::new(AtomicBool::new(false));
        let held_account = Arc::new(Mutex::new(None));
        let fail_items_user = Arc::new(Mutex::new(None));
        let fail_append_track = Arc::new(Mutex::new(None));
        let fail_favorite_track = Arc::new(Mutex::new(None));
        let stand = Self {
            address,
            log: Arc::clone(&log),
            stop: Arc::clone(&stop),
            offline: Arc::clone(&offline),
            held_account: Arc::clone(&held_account),
            fail_items_user: Arc::clone(&fail_items_user),
            fail_append_track: Arc::clone(&fail_append_track),
            fail_favorite_track: Arc::clone(&fail_favorite_track),
        };
        let serve = Serve {
            log,
            stop,
            offline,
            held_account,
            fail_items_user,
            fail_append_track,
            fail_favorite_track,
            tracks: tracks.to_vec(),
            account_markers,
        };
        thread::spawn(move || {
            while !serve.stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let serve = serve.clone();
                        thread::spawn(move || serve.reply(stream));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        stand
    }

    pub(super) fn server(&self) -> String {
        format!("http://{}/", self.address)
    }

    pub(super) fn items_requests(&self) -> usize {
        self.log.items.load(Ordering::Acquire)
    }

    pub(super) fn appends(&self) -> Vec<(String, String)> {
        self.log.appends.lock().unwrap().clone()
    }

    pub(super) fn favorites(&self) -> Vec<(String, String)> {
        self.log.favorites.lock().unwrap().clone()
    }

    pub(super) fn requests(&self) -> Vec<String> {
        self.log.requests.lock().unwrap().clone()
    }

    pub(super) fn playlist(&self) -> Vec<String> {
        self.log.playlist.lock().unwrap().clone()
    }

    pub(super) fn clear_append_failure(&self) {
        *self.fail_append_track.lock().unwrap() = None;
    }

    pub(super) fn release(&self, count: usize) {
        if count == 0 {
            let admitted = self.log.admitted.load(Ordering::Acquire);
            self.log.base.store(admitted, Ordering::Release);
            self.log.allowed.store(admitted, Ordering::Release);
            return;
        }
        let base = self.log.base.load(Ordering::Acquire);
        self.log
            .allowed
            .store(base.saturating_add(count), Ordering::Release);
    }

    pub(super) fn set_offline(&self, offline: bool) {
        self.offline.store(offline, Ordering::Release);
    }

    pub(super) fn hold_account(&self, user: Option<&str>) {
        *self.held_account.lock().unwrap() = user.map(str::to_owned);
    }

    pub(super) fn held_account_requests(&self) -> usize {
        self.log.held_account_requests.load(Ordering::Acquire)
    }

    pub(super) fn held_account_writes(&self) -> (usize, usize) {
        (
            self.log.held_account_writes.load(Ordering::Acquire),
            self.log.held_account_write_failures.load(Ordering::Acquire),
        )
    }

    pub(super) fn fail_items_for(&self, user: &str) {
        *self.fail_items_user.lock().unwrap() = Some(user.to_owned());
    }

    pub(super) fn fail_append_for(&self, track: &str) {
        *self.fail_append_track.lock().unwrap() = Some(track.to_owned());
    }

    pub(super) fn fail_favorite_for(&self, track: &str) {
        *self.fail_favorite_track.lock().unwrap() = Some(track.to_owned());
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Clone)]
struct Serve {
    log: Arc<Log>,
    stop: Arc<AtomicBool>,
    offline: Arc<AtomicBool>,
    held_account: Arc<Mutex<Option<String>>>,
    fail_items_user: Arc<Mutex<Option<String>>>,
    fail_append_track: Arc<Mutex<Option<String>>>,
    fail_favorite_track: Arc<Mutex<Option<String>>>,
    tracks: Vec<&'static str>,
    account_markers: bool,
}

impl Serve {
    fn reply(&self, mut stream: TcpStream) {
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_owned();
        let target = parts.next().unwrap_or_default().to_owned();
        self.log
            .requests
            .lock()
            .unwrap()
            .push(format!("{method} {target}"));
        let mut authorization = String::new();
        let mut length = 0_usize;
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) if line.trim_end().is_empty() => break,
                Ok(_) => {
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("authorization") {
                            authorization = value.trim().to_owned();
                        } else if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap_or(0);
                        }
                    }
                }
                Err(_) => return,
            }
        }
        let mut body = String::new();
        if length > 0 {
            let mut buffer = vec![0_u8; length];
            if std::io::Read::read_exact(&mut reader, &mut buffer).is_err() {
                return;
            }
            body = String::from_utf8_lossy(&buffer).into_owned();
        }
        let mut user = token_user(&authorization);
        for pair in body.split('&') {
            if let Some((key, value)) = pair.split_once('=')
                && matches!(key, "apiKey" | "u")
            {
                user = value.to_owned();
            }
        }
        if self.offline.load(Ordering::Acquire) {
            return;
        }
        let mut was_held = false;
        let (code, body) = self.route(&method, &target, &user, &mut was_held);
        let response = write!(
            stream,
            "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if was_held {
            if response.is_err() {
                self.log
                    .held_account_write_failures
                    .fetch_add(1, Ordering::AcqRel);
            } else {
                self.log.held_account_writes.fetch_add(1, Ordering::AcqRel);
            }
        }
    }

    fn hold(&self, user: &str) -> bool {
        let is_held = || self.held_account.lock().unwrap().as_deref() == Some(user);
        let was_held = is_held();
        if was_held {
            self.log
                .held_account_requests
                .fetch_add(1, Ordering::AcqRel);
            while is_held() && !self.stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(5));
            }
        }
        let ticket = self.log.admitted.fetch_add(1, Ordering::AcqRel) + 1;
        while self.log.allowed.load(Ordering::Acquire) < ticket
            && !self.stop.load(Ordering::Acquire)
        {
            thread::sleep(Duration::from_millis(5));
        }
        was_held
    }

    fn route(
        &self,
        method: &str,
        target: &str,
        user: &str,
        was_held: &mut bool,
    ) -> (&'static str, String) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        eprintln!("stand {method} {target} user={user}");
        if path == "/rest/getStarred2.view" && method == "POST" {
            self.log.items.fetch_add(1, Ordering::AcqRel);
            if self.fail_items_user.lock().unwrap().as_deref() == Some(user) {
                return ("503 Service Unavailable", "{}".to_owned());
            }
            *was_held = self.hold(user);
            return (
                "200 OK",
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","starred2":{"album":[{"id":"sub-album","name":"Стендовый альбом","artist":"Стенд","songCount":0}]}}}"#.to_owned(),
            );
        }
        if path == "/Users/Me" {
            return ("200 OK", format!(r#"{{"Id":"{user}","Name":"{user}"}}"#));
        }
        if path == "/Items" && method == "GET" {
            self.log.items.fetch_add(1, Ordering::AcqRel);
            if self.fail_items_user.lock().unwrap().as_deref() == Some(user) {
                return ("503 Service Unavailable", "{}".to_owned());
            }
            *was_held = self.hold(user);
            if query.contains("IncludeItemTypes=Playlist") {
                return (
                    "200 OK",
                    format!(
                        r#"{{"Items":[{{"Id":"{PLAYLIST}","Name":"Стендовый плейлист","Type":"Playlist","MediaType":"Audio"}}],"TotalRecordCount":1}}"#
                    ),
                );
            }
            let marker = if self.account_markers {
                if user == BETA {
                    " · Профиль B"
                } else {
                    " · Профиль A"
                }
            } else {
                ""
            };
            let rows = self
                .tracks
                .iter()
                .map(|id| {
                    format!(
                        r#"{{"Id":"{id}","Name":"Стендовая запись {id}{marker}","MediaType":"Audio","RunTimeTicks":1200000000}}"#
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            return (
                "200 OK",
                format!(
                    r#"{{"Items":[{rows}],"TotalRecordCount":{}}}"#,
                    self.tracks.len()
                ),
            );
        }
        if path == format!("/Items/{PLAYLIST}") && method == "GET" {
            return (
                "200 OK",
                format!(r#"{{"Id":"{PLAYLIST}","Name":"Стендовый плейлист","Type":"Playlist"}}"#),
            );
        }
        if path.starts_with("/Items/") && method == "GET" {
            let id = path.trim_start_matches("/Items/");
            return (
                "200 OK",
                format!(
                    r#"{{"Id":"{id}","Name":"Стендовая запись","Type":"Audio","MediaType":"Audio","UserData":{{"IsFavorite":false}},"RunTimeTicks":1200000000}}"#
                ),
            );
        }
        if path.starts_with("/Playlists/") && path.ends_with(&format!("/Users/{user}")) {
            return ("200 OK", r#"{"CanEdit":true}"#.to_owned());
        }
        if path.starts_with("/Playlists/") && path.ends_with("/Items") && method == "GET" {
            let start = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("StartIndex="))
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or_default();
            let items = self.log.playlist.lock().unwrap();
            let rows = items
                .iter()
                .skip(start)
                .map(|id| {
                    format!(
                        r#"{{"Id":"{id}","Name":"Стендовая запись","MediaType":"Audio","Type":"Audio","RunTimeTicks":1200000000}}"#
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            return (
                "200 OK",
                format!(r#"{{"Items":[{rows}],"TotalRecordCount":{}}}"#, items.len()),
            );
        }
        if path.ends_with("/Items") && method == "POST" && path.starts_with("/Playlists/") {
            let appended = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("ids="))
                .unwrap_or_default()
                .to_owned();
            self.log
                .appends
                .lock()
                .unwrap()
                .push((user.to_owned(), appended.clone()));
            if self.fail_append_track.lock().unwrap().as_deref() == Some(appended.as_str()) {
                return ("500 Internal Server Error", "{}".to_owned());
            }
            let mut playlist = self.log.playlist.lock().unwrap();
            if !playlist.iter().any(|id| id == &appended) {
                playlist.push(appended);
            }
            return ("200 OK", "{}".to_owned());
        }
        if let Some(id) = path.strip_prefix("/UserFavoriteItems/") {
            let id = id.to_owned();
            self.log
                .favorites
                .lock()
                .unwrap()
                .push((user.to_owned(), id.clone()));
            if method == "POST"
                && self.fail_favorite_track.lock().unwrap().as_deref() == Some(id.as_str())
            {
                return ("500 Internal Server Error", "{}".to_owned());
            }
            let liked = method == "POST";
            return ("200 OK", format!(r#"{{"IsFavorite":{liked}}}"#));
        }
        ("404 Not Found", "{}".to_owned())
    }
}

fn token_user(authorization: &str) -> String {
    authorization
        .split_once("Token=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map_or_else(|| "anonymous".to_owned(), |(token, _)| token.to_owned())
}
