use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use roxmltree::Document;
use url::Url;

use super::{RemoteState, Renderer, discover_on, element_value, xml_escape};

const WAIT: Duration = Duration::from_secs(2);
const DISCOVERY_WAIT: Duration = Duration::from_millis(450);
const RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const TRANSPORT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const RENDERING: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
const DESCRIPTION: &str = r#"<root xmlns="urn:schemas-upnp-org:device-1-0">
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Гостиная &amp; ТВ</friendlyName>
    <UDN>uuid:Mediadeka-Test</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/transport</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/rendering</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;

#[test]
fn discovers_renderer_and_serves_and_controls_two_local_tracks() {
    let receiver = Receiver::start();
    assert!(
        discover_on(receiver.discovery, false, DISCOVERY_WAIT)
            .unwrap()
            .is_empty()
    );
    let renderers = discover_on(receiver.discovery, true, DISCOVERY_WAIT).unwrap();
    assert_eq!(renderers.len(), 1);
    let renderer = &renderers[0];
    assert_eq!(renderer.id, "dlna:mediadeka-test");
    assert_eq!(renderer.label, "Гостиная & ТВ");
    assert_eq!(receiver.state.lock().unwrap().descriptions, 1);

    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.wav");
    let second = directory.path().join("second.flac");
    let first_bytes = b"RIFF\x00\x01\xff\x02WAVE";
    let second_bytes = b"fLaC\x00\x11\xff\x00";
    fs::write(&first, first_bytes).unwrap();
    fs::write(&second, second_bytes).unwrap();

    let title = "Первый & второй <live>";
    let session = renderer.start(&first, title, 8.0, false).unwrap();
    let first_uri = {
        let state = receiver.state.lock().unwrap();
        assert_eq!(state.title, title);
        assert_eq!(state.protocol, "http-get:*:audio/wav:*");
        assert_eq!(
            state.commands,
            [
                "SetAVTransportURI",
                "Seek",
                "GetTransportInfo",
                "GetTransportInfo",
                "Play"
            ]
        );
        state.uri.clone()
    };
    let (headers, body) = media_request(&first_uri, "HEAD", "");
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert!(headers.contains("content-type: audio/wav"));
    assert!(headers.contains(&format!("content-length: {}", first_bytes.len())));
    assert!(body.is_empty());

    let (headers, body) = media_request(&first_uri, "GET", "Range: bytes=3-7\r\n");
    assert!(headers.starts_with("HTTP/1.1 206"));
    assert!(headers.contains(&format!("content-range: bytes 3-7/{}", first_bytes.len())));
    assert_eq!(body, first_bytes[3..=7]);
    let (headers, body) = media_request(&first_uri, "GET", "");
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert_eq!(body, first_bytes);

    let snapshot = session.poll().unwrap();
    assert_eq!(snapshot.state, RemoteState::Playing);
    assert_eq!(snapshot.position, 8.0);
    assert_eq!(snapshot.duration, Some(93.0));
    assert!(snapshot.seekable);
    session.pause(true).unwrap();
    assert_eq!(session.poll().unwrap().state, RemoteState::Paused);
    session.seek(27.5).unwrap();
    let snapshot = session.poll().unwrap();
    assert_eq!(snapshot.state, RemoteState::Paused);
    assert_eq!(snapshot.position, 27.0);
    session.set_volume(27).unwrap();
    assert_eq!(receiver.state.lock().unwrap().volume, 27);
    session.pause(false).unwrap();
    assert_eq!(session.poll().unwrap().state, RemoteState::Playing);
    session.stop().unwrap();
    assert_eq!(session.poll().unwrap().state, RemoteState::Stopped);
    drop(session);

    let session = renderer.start(&second, "Вторая запись", 0.0, true).unwrap();
    let second_uri = receiver.state.lock().unwrap().uri.clone();
    assert_ne!(second_uri, first_uri);
    let (headers, body) = media_request(&second_uri, "GET", "");
    assert!(headers.contains("content-type: audio/flac"));
    assert_eq!(body, second_bytes);
    let snapshot = session.poll().unwrap();
    assert_eq!(snapshot.state, RemoteState::Paused);
    assert_eq!(snapshot.position, 0.0);
    receiver.state.lock().unwrap().seekable = false;
    assert!(!session.poll().unwrap().seekable);
    receiver.state.lock().unwrap().uri = "http://127.0.0.1/other-controller".into();
    assert!(session.poll().is_err());
    session.stop().unwrap();
    assert_eq!(receiver.state.lock().unwrap().stops, 1);
    drop(session);

    let session = renderer
        .start(&second, "Повторный запуск", 0.0, true)
        .unwrap();
    receiver.state.lock().unwrap().uri = "http://127.0.0.1/other-controller".into();
    let _ = session.stop();
    assert_eq!(receiver.state.lock().unwrap().stops, 1);
    drop(session);

    let before = {
        let mut state = receiver.state.lock().unwrap();
        state.transport = "PLAYING";
        state.commands.len()
    };
    assert!(
        renderer
            .start(&second, "Перенос на паузе", 0.0, true)
            .is_err()
    );
    assert_eq!(
        receiver.state.lock().unwrap().commands[before..],
        ["GetTransportInfo"]
    );
}

#[test]
fn control_loss_is_an_error_after_the_last_confirmed_position() {
    let receiver = Receiver::start();
    let renderers = discover_on(receiver.discovery, true, DISCOVERY_WAIT).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("track.wav");
    fs::write(&file, b"RIFF data").unwrap();
    let session = renderers[0]
        .start(&file, "Проверка отключения", 8., false)
        .unwrap();

    receiver.state.lock().unwrap().position = "NOT_IMPLEMENTED".into();
    let initial = session.poll().unwrap();
    assert_eq!(initial.state, RemoteState::Playing);
    assert_eq!(initial.position, 8.);

    receiver.state.lock().unwrap().position = "00:00:21".into();
    let acknowledged = session.poll().unwrap();
    assert_eq!(acknowledged.state, RemoteState::Playing);
    assert_eq!(acknowledged.position, 21.);

    session.seek(47.).unwrap();
    receiver.state.lock().unwrap().position = "NOT_IMPLEMENTED".into();
    let unchanged = session.poll().unwrap();
    assert_eq!(unchanged.state, RemoteState::Playing);
    assert_eq!(unchanged.position, acknowledged.position);

    drop(receiver);
    assert!(session.poll().is_err());
}

#[test]
fn a_parked_renderer_with_an_unknown_uri_is_already_physically_stopped() {
    let receiver = Receiver::start();
    let renderer = receiver.renderer();
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("track.wav");
    fs::write(&file, b"RIFF data").unwrap();

    for unknown_uri in ["", "NOT_IMPLEMENTED"] {
        let session = renderer
            .start(&file, "Проверка остановки", 0., true)
            .unwrap();
        receiver.state.lock().unwrap().uri = unknown_uri.into();
        assert_eq!(session.poll().unwrap().state, RemoteState::Paused);
        let before = receiver.state.lock().unwrap().commands.len();
        session.stop().unwrap();
        assert_eq!(
            receiver.state.lock().unwrap().commands[before..],
            ["GetTransportInfo"]
        );
    }
    assert_eq!(receiver.stops(), 0);
}

#[test]
fn discovery_rejects_transport_on_another_origin() {
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    other.set_nonblocking(true).unwrap();
    let address = other.local_addr().unwrap();
    let description = DESCRIPTION.replace(
        "<controlURL>/transport</controlURL>",
        &format!("<controlURL>http://{address}/transport</controlURL>"),
    );
    let receiver = Receiver::with_description(description);

    assert!(
        discover_on(receiver.discovery, true, DISCOVERY_WAIT)
            .unwrap()
            .is_empty()
    );
    assert_eq!(receiver.state.lock().unwrap().descriptions, 1);
    assert_eq!(
        other.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

pub(in crate::playback) struct Receiver {
    discovery: SocketAddrV4,
    state: Arc<Mutex<ReceiverState>>,
    stopped: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

struct ReceiverState {
    descriptions: usize,
    commands: Vec<String>,
    uri: String,
    title: String,
    protocol: String,
    transport: &'static str,
    position: String,
    seek_transition: bool,
    seekable: bool,
    volume: u32,
    stops: usize,
    stop_gate: Option<StopGate>,
    soap_disabled: bool,
}

struct StopGate {
    arrived: mpsc::Sender<()>,
    succeed: mpsc::Receiver<bool>,
}

impl Receiver {
    pub(in crate::playback) fn start() -> Self {
        Self::with_description(DESCRIPTION.to_owned())
    }

    pub(in crate::playback) fn renderer(&self) -> Renderer {
        discover_on(self.discovery, true, DISCOVERY_WAIT)
            .unwrap()
            .pop()
            .unwrap()
    }

    pub(in crate::playback) fn gate_stop(&self) -> (mpsc::Receiver<()>, mpsc::Sender<bool>) {
        let (arrived, seen) = mpsc::channel();
        let (release, succeed) = mpsc::channel();
        self.state.lock().unwrap().stop_gate = Some(StopGate { arrived, succeed });
        (seen, release)
    }

    pub(in crate::playback) fn stops(&self) -> usize {
        self.state.lock().unwrap().stops
    }

    pub(in crate::playback) fn relay_address(&self) -> SocketAddr {
        let state = self.state.lock().unwrap();
        Url::parse(&state.uri)
            .unwrap()
            .socket_addrs(|| None)
            .unwrap()[0]
    }

    pub(in crate::playback) fn set_soap_available(&self, available: bool) {
        self.state.lock().unwrap().soap_disabled = !available;
    }

    fn with_description(description: String) -> Self {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_nonblocking(true).unwrap();
        let SocketAddr::V4(discovery) = udp.local_addr().unwrap() else {
            unreachable!();
        };
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        tcp.set_nonblocking(true).unwrap();
        let address = tcp.local_addr().unwrap();
        let state = Arc::new(Mutex::new(ReceiverState {
            descriptions: 0,
            commands: Vec::new(),
            uri: String::new(),
            title: String::new(),
            protocol: String::new(),
            transport: "NO_MEDIA_PRESENT",
            position: "00:00:00".into(),
            seek_transition: false,
            seekable: true,
            volume: 0,
            stops: 0,
            stop_gate: None,
            soap_disabled: false,
        }));
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_state = Arc::clone(&state);
        let worker_stopped = Arc::clone(&stopped);
        let worker = thread::spawn(move || {
            let mut datagram = [0; 2048];
            while !worker_stopped.load(Ordering::Acquire) {
                match udp.recv_from(&mut datagram) {
                    Ok((length, sender)) => {
                        let search = std::str::from_utf8(&datagram[..length]).unwrap();
                        assert!(search.starts_with("M-SEARCH * HTTP/1.1\r\n"));
                        assert!(search.contains(&format!("ST: {RENDERER}")));
                        let reply = format!(
                            "HTTP/1.1 200 OK\r\nST: {RENDERER}\r\nLOCATION: http://{address}/device.xml\r\n\r\n"
                        );
                        for _ in 0..2 {
                            udp.send_to(reply.as_bytes(), sender).unwrap();
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => panic!("mock SSDP receive: {error}"),
                }
                match tcp.accept() {
                    Ok((stream, _)) => serve(&stream, &worker_state, &description),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(error) => panic!("mock HTTP accept: {error}"),
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        Self {
            discovery,
            state,
            stopped,
            worker: Some(worker),
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn serve(mut stream: &TcpStream, state: &Mutex<ReceiverState>, description: &str) {
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.set_write_timeout(Some(WAIT)).unwrap();
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).unwrap();
    let mut action = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            } else if name.eq_ignore_ascii_case("soapaction") {
                action = value.trim().trim_matches('"').to_owned();
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let mut state = state.lock().unwrap();
    let response = if request.starts_with("GET /device.xml ") {
        state.descriptions += 1;
        description.to_owned()
    } else {
        let (service, action) = action.split_once('#').expect("SOAPAction header");
        let target = match service {
            TRANSPORT => "POST /transport ",
            RENDERING => "POST /rendering ",
            _ => panic!("unexpected SOAP service: {service}"),
        };
        assert!(request.starts_with(target));
        let stop_allowed = action != "Stop"
            || state.stop_gate.take().is_none_or(|gate| {
                let _ = gate.arrived.send(());
                gate.succeed.recv_timeout(WAIT).unwrap_or_default()
            });
        if state.soap_disabled || !stop_allowed {
            write!(stream, "HTTP/1.1 500 Internal Server Error\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
            return;
        }
        let body = std::str::from_utf8(&body).unwrap();
        let values = state.apply(action, body);
        format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:{action}Response xmlns:u=\"{service}\">{values}</u:{action}Response></s:Body></s:Envelope>"
        )
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
}

impl ReceiverState {
    fn apply(&mut self, action: &str, body: &str) -> String {
        let document = Document::parse(body).expect("valid SOAP request XML");
        assert_eq!(element_value(&document, "InstanceID"), Some("0"));
        let value = |name| element_value(&document, name).unwrap();
        self.commands.push(action.to_owned());
        match action {
            "SetAVTransportURI" => {
                self.uri = value("CurrentURI").into();
                let metadata = Document::parse(value("CurrentURIMetaData")).unwrap();
                let resource = metadata
                    .descendants()
                    .find(|node| node.has_tag_name("res"))
                    .unwrap();
                assert_eq!(resource.text(), Some(self.uri.as_str()));
                self.title = element_value(&metadata, "title").unwrap().into();
                self.protocol = resource.attribute("protocolInfo").unwrap().into();
                self.position = "00:00:00".into();
                self.transport = "STOPPED";
            }
            "Play" => {
                assert_eq!(value("Speed"), "1");
                self.transport = "PLAYING";
            }
            "Pause" => self.transport = "PAUSED_PLAYBACK",
            "Stop" => {
                self.stops += 1;
                self.transport = "STOPPED";
            }
            "Seek" => {
                assert_eq!(value("Unit"), "REL_TIME");
                self.position = value("Target").into();
                self.seek_transition = true;
            }
            "SetVolume" => {
                assert_eq!(value("Channel"), "Master");
                self.volume = value("DesiredVolume").parse().unwrap();
            }
            "GetTransportInfo" => {
                let state = if std::mem::take(&mut self.seek_transition) {
                    "TRANSITIONING"
                } else {
                    self.transport
                };
                return format!(
                    "<CurrentTransportState>{state}</CurrentTransportState><CurrentTransportStatus>OK</CurrentTransportStatus>"
                );
            }
            "GetPositionInfo" => {
                return format!(
                    "<TrackURI>{}</TrackURI><RelTime>{}</RelTime><TrackDuration>00:01:33</TrackDuration>",
                    xml_escape(&self.uri),
                    self.position
                );
            }
            "GetCurrentTransportActions" => {
                let seek = if self.seekable { ", SEEK" } else { "" };
                return format!("<Actions>Play, Pause, Stop{seek}</Actions>");
            }
            _ => panic!("unexpected SOAP action: {action}"),
        }
        String::new()
    }
}

fn media_request(uri: &str, method: &str, headers: &str) -> (String, Vec<u8>) {
    let url = Url::parse(uri).unwrap();
    let host = url.host_str().unwrap();
    let port = url.port().unwrap();
    assert_eq!(host, "127.0.0.1");
    let mut stream = TcpStream::connect((host, port)).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    write!(
        stream,
        "{method} {} HTTP/1.1\r\nHost: {host}:{port}\r\n{headers}Connection: close\r\n\r\n",
        url.path()
    )
    .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let boundary = response
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .expect("HTTP response headers");
    let mut headers = String::from_utf8(response[..boundary].to_vec()).unwrap();
    let body = response.split_off(boundary + 4);
    let status_end = headers.find("\r\n").unwrap();
    headers[status_end..].make_ascii_lowercase();
    (headers, body)
}

pub(in crate::playback) fn assert_relay_closed(address: SocketAddr) {
    let deadline = Instant::now() + WAIT;
    while TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_ok() {
        assert!(
            Instant::now() < deadline,
            "old DLNA relay is still accepting connections"
        );
        thread::sleep(Duration::from_millis(15));
    }
}
