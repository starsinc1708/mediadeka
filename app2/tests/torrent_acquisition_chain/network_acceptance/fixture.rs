use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use tokio_rustls::rustls::{
    ServerConfig, ServerConnection, StreamOwned, crypto::ring, pki_types::PrivatePkcs8KeyDer,
};

pub(super) const HOST: &str = "fixture.example";
pub(super) const URL: &str = "https://fixture.example/catalog";

pub(super) struct CatalogServer {
    pub(super) address: SocketAddr,
    pub(super) root: Vec<u8>,
    requests: Arc<AtomicUsize>,
    worker: JoinHandle<()>,
}

pub(super) enum Response {
    RejectCertificate,
    Immediate(Vec<u8>),
    Rss {
        bytes: Vec<u8>,
        request_target: Sender<String>,
    },
    Gated {
        bytes: Vec<u8>,
        headers_sent: Sender<()>,
        release: Receiver<()>,
    },
}

impl CatalogServer {
    pub(super) fn start(responses: Vec<Vec<u8>>) -> Self {
        Self::start_script(responses.into_iter().map(Response::Immediate).collect())
    }

    pub(super) fn start_script(responses: Vec<Response>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (config, root) = server_config();
        let requests = Arc::new(AtomicUsize::new(0));
        let served = Arc::clone(&requests);
        let worker = thread::spawn(move || {
            for response in responses {
                let sock = accept(&listener);
                served.fetch_add(1, Ordering::SeqCst);
                serve(sock, &config, response);
            }
        });
        Self {
            address,
            root,
            requests,
            worker,
        }
    }

    pub(super) fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    pub(super) fn finish(self) {
        self.worker.join().unwrap();
    }
}

fn server_config() -> (Arc<ServerConfig>, Vec<u8>) {
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
    let leaf = CertificateParams::new(vec![HOST.into()]).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = leaf.signed_by(&key, &ca).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap();
    (Arc::new(config), ca.der().to_vec())
}

fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match listener.accept() {
            Ok((socket, from)) => {
                assert!(from.ip().is_loopback());
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                return socket;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "expected fixture HTTPS request");
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("fixture HTTPS accept: {error}"),
        }
    }
}

fn serve(socket: TcpStream, config: &Arc<ServerConfig>, response: Response) {
    let (body, mime, target_sender, gate) = match response {
        Response::RejectCertificate => {
            let mut socket = socket;
            let mut session = ServerConnection::new(Arc::clone(config)).unwrap();
            session.complete_io(&mut socket).unwrap_err();
            assert_eq!(session.server_name(), Some("other.example"));
            assert!(session.is_handshaking());
            return;
        }
        Response::Immediate(bytes) => (bytes, "application/json", None, None),
        Response::Rss {
            bytes,
            request_target,
        } => (bytes, "application/rss+xml", Some(request_target), None),
        Response::Gated {
            bytes,
            headers_sent,
            release,
        } => (
            bytes,
            "application/json",
            None,
            Some((headers_sent, release)),
        ),
    };
    let stream = StreamOwned::new(ServerConnection::new(Arc::clone(config)).unwrap(), socket);
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    if let Some(sender) = target_sender {
        let fields: Vec<_> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0], "GET");
        assert_eq!(fields[2], "HTTP/1.1");
        sender.send(fields[1].to_owned()).unwrap();
    } else {
        assert_eq!(line.trim_end(), "GET /catalog HTTP/1.1");
    }
    let mut hosts = 0;
    for _ in 0..24 {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        let line = line.trim_end();
        if line.is_empty() {
            assert_eq!(hosts, 1);
            let mut stream = reader.into_inner();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.flush().unwrap();
            if let Some((sent, release)) = gate {
                sent.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(3)).unwrap();
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            } else {
                stream.write_all(&body).unwrap();
                stream.flush().unwrap();
            }
            return;
        }
        let (name, value) = line.split_once(':').unwrap();
        assert!(
            !["cookie", "authorization", "proxy-authorization", "referer"]
                .iter()
                .any(|header| name.eq_ignore_ascii_case(header))
        );
        if name.eq_ignore_ascii_case("host") {
            assert_eq!(value.trim(), HOST);
            hosts += 1;
        }
    }
    panic!("too many HTTP request headers");
}
