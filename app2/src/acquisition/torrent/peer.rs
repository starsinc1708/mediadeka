use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

const BLOCK: usize = 16 * 1024;
const MAX_FRAME: usize = 64 * 1024;
const BLOCK_WAIT: Duration = Duration::from_secs(20);
const DEADLINE: Duration = Duration::from_secs(2 * 60 * 60);
const BYTES_PER_SECOND: u64 = 8 * 1024 * 1024;

pub(super) struct Peer {
    stream: TcpStream,
    started: Instant,
    next_block: Instant,
    scratch: Vec<u8>,
}

impl Peer {
    pub fn connect(
        address: SocketAddr,
        hash: &[u8; 20],
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<Self, String> {
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err("unapproved peer endpoint".into());
        }
        check()?;
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))
            .map_err(|e| e.to_string())?;
        let tick = Some(Duration::from_millis(200));
        stream
            .set_read_timeout(tick)
            .and_then(|_| stream.set_write_timeout(tick))
            .and_then(|_| stream.set_nodelay(true))
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let mut peer = Self {
            stream,
            started,
            next_block: started,
            scratch: Vec::new(),
        };
        let mut hello = [0; 68];
        hello[0] = 19;
        hello[1..20].copy_from_slice(b"BitTorrent protocol");
        hello[28..48].copy_from_slice(hash);
        getrandom::fill(&mut hello[48..]).map_err(|_| "peer ID unavailable")?;
        check()?;
        peer.stream.write_all(&hello).map_err(|e| e.to_string())?;
        let until = Instant::now() + BLOCK_WAIT;
        let mut response = [0; 68];
        read_checked(&mut peer.stream, &mut response, until, check)?;
        if response[..20] != hello[..20] || &response[28..48] != hash {
            return Err("peer handshake identity mismatch".into());
        }
        check()?;
        peer.stream
            .write_all(&[0, 0, 0, 1, 2])
            .map_err(|e| e.to_string())?;
        for _ in 0..128 {
            match peer.frame(until, check)? {
                [1] => return Ok(peer),
                [] | [0] | [4, _, _, _, _] | [5, ..] => {}
                _ => return Err("unexpected peer handshake frame".into()),
            }
        }
        Err("peer did not unchoke".into())
    }

    fn frame(
        &mut self,
        until: Instant,
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<&[u8], String> {
        let until = until.min(self.started + DEADLINE);
        let mut head = [0; 4];
        read_checked(&mut self.stream, &mut head, until, check)?;
        let size = u32::from_be_bytes(head) as usize;
        if size > MAX_FRAME {
            return Err("peer message exceeds session policy".into());
        }
        self.scratch.resize(size, 0);
        read_checked(&mut self.stream, &mut self.scratch, until, check)?;
        Ok(&self.scratch)
    }

    pub fn read_piece(
        &mut self,
        piece: u32,
        dest: &mut [u8],
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        for (number, target) in dest.chunks_mut(BLOCK).enumerate() {
            check()?;
            if self.started.elapsed() > DEADLINE {
                return Err("torrent session duration exceeded".into());
            }
            let wait = self.next_block.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
            check()?;
            self.next_block = Instant::now()
                + Duration::from_nanos(target.len() as u64 * 1_000_000_000 / BYTES_PER_SECOND);
            let begin = (number * BLOCK) as u32;
            let mut request = [0; 17];
            request[..4].copy_from_slice(&13u32.to_be_bytes());
            request[4] = 6;
            request[5..9].copy_from_slice(&piece.to_be_bytes());
            request[9..13].copy_from_slice(&begin.to_be_bytes());
            request[13..].copy_from_slice(&(target.len() as u32).to_be_bytes());
            self.stream.write_all(&request).map_err(|e| e.to_string())?;
            let until = Instant::now() + BLOCK_WAIT;
            let mut received = false;
            for _ in 0..128 {
                let frame = self.frame(until, check)?;
                match frame {
                    [7, body @ ..]
                        if body.len() == 8 + target.len()
                            && body[..4] == piece.to_be_bytes()
                            && body[4..8] == begin.to_be_bytes() =>
                    {
                        target.copy_from_slice(&body[8..]);
                        received = true;
                        break;
                    }
                    [] | [4, _, _, _, _] | [5, ..] | [1] => {}
                    [0] => return Err("peer choked transfer; retry later".into()),
                    _ => return Err("unexpected peer response".into()),
                }
            }
            if !received {
                return Err("too many unrelated peer messages".into());
            }
        }
        Ok(())
    }
}

fn read_checked(
    stream: &mut TcpStream,
    mut dest: &mut [u8],
    until: Instant,
    check: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    while !dest.is_empty() {
        check()?;
        if Instant::now() >= until {
            return Err("torrent peer timed out".into());
        }
        match stream.read(dest) {
            Ok(0) => return Err("torrent peer disconnected".into()),
            Ok(count) => dest = &mut dest[count..],
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
