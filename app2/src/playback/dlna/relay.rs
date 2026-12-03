use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    net::{SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const HEADER_LIMIT: usize = 8192;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct Relay {
    pub url: String,
    closed: Arc<AtomicBool>,
}

impl Relay {
    pub(super) fn open(
        peer: SocketAddrV4,
        path: &Path,
        mime: &'static str,
    ) -> Result<Self, String> {
        let file = File::open(path).map_err(|_| "Не удалось открыть выбранный аудиофайл.")?;
        let metadata = file
            .metadata()
            .map_err(|_| "Не удалось прочитать сведения об аудиофайле.")?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("Выбранный аудиофайл недоступен для трансляции.".into());
        }
        let route = UdpSocket::bind("0.0.0.0:0")
            .and_then(|socket| {
                socket.connect(peer)?;
                socket.local_addr()
            })
            .map_err(|_| "Не удалось определить локальный адрес для трансляции.")?;
        let listener = TcpListener::bind((route.ip(), 0))
            .and_then(|listener| {
                listener.set_nonblocking(true)?;
                Ok(listener)
            })
            .map_err(|_| "Не удалось открыть локальный порт трансляции.")?;
        let address = listener
            .local_addr()
            .map_err(|_| "Не удалось определить адрес трансляции.")?;
        let mut token_bytes = [0; 16];
        getrandom::fill(&mut token_bytes)
            .map_err(|_| "Не удалось создать защищённую ссылку трансляции.")?;
        let mut resource = String::from("/audio/");
        for byte in token_bytes {
            use std::fmt::Write as _;
            let _ = write!(resource, "{byte:02x}");
        }
        let url = format!("http://{address}{resource}");
        let closed = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&closed);
        let mut server = Server {
            file,
            length: metadata.len(),
            mime,
            resource,
            closed: signal,
        };
        thread::Builder::new()
            .name("mediadeka-dlna-audio".into())
            .spawn(move || {
                while !server.closed.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, source)) if source.ip() == *peer.ip() => {
                            let _ = server.serve(&mut stream);
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(15));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|_| "Не удалось запустить локальную передачу аудио.")?;
        Ok(Self { url, closed })
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.close();
    }
}

struct Server {
    file: File,
    length: u64,
    mime: &'static str,
    resource: String,
    closed: Arc<AtomicBool>,
}

impl Server {
    fn serve(&mut self, stream: &mut TcpStream) -> io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        let header_deadline = Instant::now() + IO_TIMEOUT;
        let mut header = Vec::new();
        let mut chunk = [0; 1024];
        let header_end = loop {
            if self.closed.load(Ordering::Acquire) || Instant::now() >= header_deadline {
                return Ok(());
            }
            let received = stream.read(&mut chunk)?;
            if received == 0 {
                return Ok(());
            }
            header.extend_from_slice(&chunk[..received]);
            if let Some(end) = header.windows(4).position(|bytes| bytes == b"\r\n\r\n")
                && end <= HEADER_LIMIT
            {
                break end;
            }
            if header.len() > HEADER_LIMIT {
                return empty_response(stream, "431 Request Header Fields Too Large", "");
            }
        };
        let Ok(header) = std::str::from_utf8(&header[..header_end]) else {
            return empty_response(stream, "400 Bad Request", "");
        };
        let mut lines = header.split("\r\n");
        let mut request = lines.next().unwrap_or_default().split_ascii_whitespace();
        let method = request.next();
        if request.next() != Some(self.resource.as_str()) {
            return empty_response(stream, "404 Not Found", "");
        }
        if !matches!(request.next(), Some("HTTP/1.0" | "HTTP/1.1")) || request.next().is_some() {
            return empty_response(stream, "400 Bad Request", "");
        }
        if !matches!(method, Some("GET" | "HEAD")) {
            return empty_response(stream, "405 Method Not Allowed", "Allow: GET, HEAD\r\n");
        }
        let mut ranges = lines.filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("range").then_some(value.trim())
        });
        let range = ranges.next().filter(|_| method == Some("GET"));
        let selected = match range {
            Some(value) => byte_range(value, self.length).filter(|_| ranges.next().is_none()),
            None => Some((0, self.length - 1)),
        };
        let Some((start, end)) = selected else {
            let extra = format!("Content-Range: bytes */{}\r\n", self.length);
            return empty_response(stream, "416 Range Not Satisfiable", &extra);
        };
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        let (status, range_header) = if range.is_some() {
            (
                "206 Partial Content",
                format!("Content-Range: bytes {start}-{end}/{}\r\n", self.length),
            )
        } else {
            ("200 OK", String::new())
        };
        let length = end - start + 1;
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {length}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\n{range_header}Connection: close\r\n\r\n",
            self.mime
        )?;
        if method == Some("HEAD") {
            return Ok(());
        }
        self.file.seek(SeekFrom::Start(start))?;
        let mut body = (&mut self.file).take(length);
        let mut buffer = [0; 16_384];
        while !self.closed.load(Ordering::Acquire) {
            let count = body.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            stream.write_all(&buffer[..count])?;
        }
        Ok(())
    }
}

fn byte_range(value: &str, length: u64) -> Option<(u64, u64)> {
    let value = value.strip_prefix("bytes=")?;
    let (start, end) = value.split_once('-')?;
    if start.is_empty() {
        let suffix: u64 = end.parse().ok()?;
        return (suffix != 0).then(|| (length.saturating_sub(suffix), length - 1));
    }
    let start = start.parse().ok()?;
    let end = if end.is_empty() {
        length - 1
    } else {
        end.parse::<u64>().ok()?.min(length - 1)
    };
    (start <= end).then_some((start, end))
}

fn empty_response(stream: &mut TcpStream, status: &str, extra: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
    )
}
