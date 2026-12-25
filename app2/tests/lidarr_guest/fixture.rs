use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

pub(super) const KEY: &str = "lidarr-guest-fixture-not-a-secret";
pub(super) const MBID: &str = "11111111-2222-4333-8444-555555555555";

pub(super) struct Server {
    pub url: String,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub fn start(size: u64) -> Self {
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/qa", socket.local_addr().unwrap());
        socket.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stopped = Arc::clone(&stop);
        let audit = Arc::clone(&seen);
        let worker = thread::spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                match socket.accept() {
                    Ok((stream, _)) => serve(stream, size, &audit),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(e) => panic!("listener: {e}"),
                }
            }
        });
        Self {
            url,
            stop,
            worker: Some(worker),
            seen,
        }
    }

    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn serve(mut stream: TcpStream, size: u64, audit: &Mutex<Vec<String>>) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap() == 0 {
        return;
    }
    let mut key = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("X-Api-Key")
        {
            key = value.trim() == KEY;
        }
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap();
    let path = parts.next().unwrap().strip_prefix("/qa/api/v1/").unwrap();
    audit.lock().unwrap().push(format!("{method} {path}"));
    let (status, data) = if method != "GET" {
        ("405 Method Not Allowed", Value::Null)
    } else if !key {
        ("401 Unauthorized", Value::Null)
    } else {
        match path {
            "system/status" => ("200 OK", json!({"appName":"Lidarr","version":"fixture"})),
            "artist/lookup?term=Guest" => (
                "200 OK",
                json!([
                    {"artistName":"Guest","foreignArtistId":MBID},
                    {"id":22,"artistName":"No stable identity"}
                ]),
            ),
            "artist/lookup?term=Managed" | "album/lookup?term=Managed" => {
                ("503 Service Unavailable", Value::Null)
            }
            "album" => (
                "200 OK",
                json!([{"id":2,"artistId":7,"title":"Managed Release","foreignAlbumId":"22222222-3333-4444-8555-666666666666", "artist":{"id":7,"artistName":"Guest Managed","foreignArtistId":MBID}}]),
            ),
            "artist" => (
                "200 OK",
                json!([{"id":7,"artistName":"Guest Managed","foreignArtistId":MBID}]),
            ),
            "rootfolder" => ("200 OK", json!([{"id":1,"path":"/library"}])),
            "trackfile?artistId=7" => (
                "200 OK",
                json!([
                    {"id":1,"albumId":2,"artistId":7,"path":"/library/quiet.wav","size":size},
                    {"id":2,"albumId":2,"artistId":7,"path":"/library/missing.wav","size":size},
                    {"id":3,"albumId":2,"artistId":7,"path":"/different-root/outside.wav","size":size},
                    {"id":4,"albumId":2,"artistId":7,"path":"/library/../outside.wav","size":size}
                ]),
            ),
            _ => ("404 Not Found", Value::Null),
        }
    };
    let body = data.to_string();
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
}

pub(super) fn silence() -> Vec<u8> {
    let n = 16000u32;
    let mut data = b"RIFF".to_vec();
    data.extend((36 + n).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(8000u32.to_le_bytes());
    data.extend(16000u32.to_le_bytes());
    data.extend(2u16.to_le_bytes());
    data.extend(16u16.to_le_bytes());
    data.extend(b"data");
    data.extend(n.to_le_bytes());
    data.resize(44 + n as usize, 0);
    data
}
