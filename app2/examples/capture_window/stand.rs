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
    appends: Mutex<Vec<(String, String)>>,
    requests: Mutex<Vec<String>>,
}

pub(super) struct Stand {
    address: SocketAddr,
    log: Arc<Log>,
    released: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    fail_items_user: Arc<Mutex<Option<String>>>,
    fail_append_track: Arc<Mutex<Option<String>>>,
}

impl Stand {
    pub(super) fn start(tracks: &[&'static str]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let log = Arc::new(Log::default());
        let released = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let fail_items_user = Arc::new(Mutex::new(None));
        let fail_append_track = Arc::new(Mutex::new(None));
        let stand = Self {
            address,
            log: Arc::clone(&log),
            released: Arc::clone(&released),
            stop: Arc::clone(&stop),
            fail_items_user: Arc::clone(&fail_items_user),
            fail_append_track: Arc::clone(&fail_append_track),
        };
        let serve = Serve {
            log,
            released,
            stop,
            fail_items_user,
            fail_append_track,
            tracks: tracks.to_vec(),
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

    pub(super) fn requests(&self) -> Vec<String> {
        self.log.requests.lock().unwrap().clone()
    }

    pub(super) fn release(&self, count: usize) {
        self.released.store(count, Ordering::Release);
    }

    pub(super) fn fail_items_for(&self, user: &str) {
        *self.fail_items_user.lock().unwrap() = Some(user.to_owned());
    }

    pub(super) fn fail_append_for(&self, track: &str) {
        *self.fail_append_track.lock().unwrap() = Some(track.to_owned());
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
    released: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    fail_items_user: Arc<Mutex<Option<String>>>,
    fail_append_track: Arc<Mutex<Option<String>>>,
    tracks: Vec<&'static str>,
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
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) if line == "\r\n" => break,
                Ok(_) => {
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("authorization")
                    {
                        authorization = value.trim().to_owned();
                    }
                }
                Err(_) => return,
            }
        }
        let user = token_user(&authorization);
        let (code, body) = self.route(&method, &target, &user);
        let _ = write!(
            stream,
            "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    fn route(&self, method: &str, target: &str, user: &str) -> (&'static str, String) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        eprintln!("stand {method} {path} user={user}");
        if path == "/Users/Me" {
            return ("200 OK", format!(r#"{{"Id":"{user}","Name":"{user}"}}"#));
        }
        if path == "/Items" && method == "GET" {
            self.log.items.fetch_add(1, Ordering::AcqRel);
            if self.fail_items_user.lock().unwrap().as_deref() == Some(user) {
                return ("503 Service Unavailable", "{}".to_owned());
            }
            let held = self.log.items.load(Ordering::Acquire);
            while self.released.load(Ordering::Acquire) < held && !self.stop.load(Ordering::Acquire)
            {
                thread::sleep(Duration::from_millis(5));
            }
            if query.contains("IncludeItemTypes=Playlist") {
                return (
                    "200 OK",
                    format!(
                        r#"{{"Items":[{{"Id":"{PLAYLIST}","Name":"Стендовый плейлист","Type":"Playlist","MediaType":"Audio"}}],"TotalRecordCount":1}}"#
                    ),
                );
            }
            let rows = self
                .tracks
                .iter()
                .map(|id| {
                    format!(
                        r#"{{"Id":"{id}","Name":"Стендовая запись {id}","MediaType":"Audio","RunTimeTicks":1200000000}}"#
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
        if path.starts_with("/Playlists/") && path.ends_with(&format!("/Users/{user}")) {
            return ("200 OK", r#"{"CanEdit":true}"#.to_owned());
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
            return ("200 OK", "{}".to_owned());
        }
        if path.starts_with("/UserFavoriteItems/") {
            return ("200 OK", "{}".to_owned());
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
