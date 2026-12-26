use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

const LENGTH: usize = 480_044;
const CUT: usize = 131_072;

pub(super) fn wav(title: &str) -> Vec<u8> {
    let mut info = b"INFO".to_vec();
    for (tag, value) in [(b"INAM", title), (b"IART", "Quartz"), (b"IPRD", "Orbit")] {
        info.extend(tag);
        info.extend((value.len() as u32 + 1).to_le_bytes());
        info.extend(value.as_bytes());
        info.push(0);
        if !info.len().is_multiple_of(2) {
            info.push(0);
        }
    }
    let mut data = b"RIFF".to_vec();
    data.extend((LENGTH as u32 - 8).to_le_bytes());
    data.extend(b"WAVEfmt ");
    for value in [16u32, 0x0001_0001, 12000, 24000, 0x0010_0002] {
        data.extend(value.to_le_bytes());
    }
    data.extend(b"LIST");
    data.extend((info.len() as u32).to_le_bytes());
    data.extend(info);
    data.extend(b"data");
    let bytes = LENGTH - data.len() - 4;
    data.extend((bytes as u32).to_le_bytes());
    let hz = match title {
        "Amber" => 330.,
        "Birch" => 440.,
        "Cedar" => 550.,
        _ => panic!("unexpected recording {title}"),
    };
    for sample in 0..bytes / 2 {
        let phase = std::f64::consts::TAU * hz * sample as f64 / 12000.;
        data.extend(((phase.sin() * 2000.) as i16).to_le_bytes());
    }
    assert_eq!(data.len(), LENGTH);
    data
}

fn request(listener: &TcpListener, title: &str, resume: bool) -> TcpStream {
    let (stream, peer) = listener.accept().unwrap();
    assert!(peer.ip().is_loopback());
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
    let line = lines.next().unwrap();
    assert!(
        line.starts_with(&format!("GET /{title}.wav HTTP/")),
        "{line}"
    );
    let mut range = None;
    for line in lines.take_while(|line| !line.is_empty()) {
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("range")
        {
            assert!(range.replace(value.trim().to_owned()).is_none());
        }
    }
    assert_eq!(range, resume.then(|| format!("bytes={CUT}-")));
    eprintln!("Q1 {line} range={range:?}");
    stream
}

fn send(mut stream: TcpStream, data: &[u8], start: usize, end: usize) {
    if start == 0 {
        write!(stream, "HTTP/1.1 200 OK\r\n").unwrap();
    } else {
        write!(
            stream,
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{LENGTH}\r\n",
            LENGTH - 1
        )
        .unwrap();
    }
    write!(stream, "Content-Type: audio/wav\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", LENGTH - start).unwrap();
    stream.write_all(&data[start..end]).unwrap();
}

pub(super) struct Server {
    pub(super) waiting: Receiver<&'static str>,
    pub(super) release: Sender<()>,
    pub(super) task: thread::JoinHandle<()>,
}

pub(super) fn start() -> Server {
    let url = std::env::var("MEDIADEKA_Q1_URL").unwrap();
    let port: u16 = url
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse()
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let (ready, waiting) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let task = thread::spawn(move || {
        send(request(&listener, "Birch", false), &wav("Birch"), 0, LENGTH);
        let amber = wav("Amber");
        send(request(&listener, "Amber", false), &amber, 0, CUT);
        let retry = request(&listener, "Amber", true);
        ready.send("Amber").unwrap();
        gate.recv_timeout(Duration::from_secs(20)).unwrap();
        send(retry, &amber, CUT, LENGTH);
        let late = request(&listener, "Cedar", false);
        ready.send("Cedar").unwrap();
        gate.recv_timeout(Duration::from_secs(20)).unwrap();
        send(late, &wav("Cedar"), 0, LENGTH);
    });
    Server {
        waiting,
        release,
        task,
    }
}
