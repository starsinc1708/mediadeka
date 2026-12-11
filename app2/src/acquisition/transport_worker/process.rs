#[cfg(windows)]
pub(super) mod windows;

use std::time::Duration;

#[cfg(unix)]
use super::io_error;
#[cfg(unix)]
use std::{
    io::{self, Read, Write},
    os::unix::io::{AsRawFd, RawFd},
    process::{Child, Command, ExitStatus},
    time::Instant,
};
#[cfg(target_os = "linux")]
use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Stdio,
};

const POLL_DELAY: Duration = Duration::from_millis(25);
#[cfg(unix)]
const SHUTDOWN_GRACE: Duration = Duration::from_millis(300);
const IDLE_LIMIT: Duration = Duration::from_secs(30);
const TRANSFER_LIMIT: Duration = Duration::from_secs(10 * 60);
const MAX_FRAME: usize = 32;
const MAX_FRAMES: usize = 4096;
const MAX_READ_BUFFER: usize = 4096;

#[cfg(target_os = "linux")]
pub(super) fn command(executable: PathBuf, scratch: &Path, runner: &impl AsRawFd) -> Command {
    let mut command = Command::new(executable);
    command
        .env_clear()
        .current_dir(scratch)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let owner = std::process::id() as libc::pid_t;
    let runner = runner.as_raw_fd();
    // SAFETY: this callback only calls async-signal-safe syscalls using copied scalar values.
    unsafe {
        command.pre_exec(move || {
            if libc::getppid() != owner {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != owner {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            let flags = libc::fcntl(runner, libc::F_GETFD);
            if flags < 0 || libc::fcntl(runner, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
}

#[cfg(unix)]
pub(super) fn download(
    command: &mut Command,
    frame: &[u8],
    file_bytes: u64,
    check: &mut impl FnMut() -> Result<(), String>,
    progress: &mut impl FnMut(u64),
) -> Result<(), String> {
    check()?;
    let child = command
        .spawn()
        .map_err(|_| "Cannot start the trusted BitTorrent worker")?;
    let mut child = RunningChild {
        child,
        reaped: false,
    };
    let mut stdin = child.child.stdin.take();
    let mut stdout = child
        .child
        .stdout
        .take()
        .ok_or("Worker output pipe is missing")?;
    make_nonblocking(
        stdin
            .as_ref()
            .ok_or("Worker input pipe is missing")?
            .as_raw_fd(),
    )?;
    make_nonblocking(stdout.as_raw_fd())?;
    let mut output_done = false;
    let mut response = Response::new(file_bytes);
    let start = Instant::now();
    let mut last_advance = start;
    let mut sent = 0;
    let mut exit = None;
    let mut buffer = [0; MAX_READ_BUFFER];
    loop {
        check()?;
        let now = Instant::now();
        if now.duration_since(start) >= TRANSFER_LIMIT
            || now.duration_since(last_advance) >= IDLE_LIMIT
        {
            return Err("The trusted BitTorrent worker timed out".into());
        }
        let mut worked = false;
        if let Some(pipe) = &mut stdin {
            match pipe.write(&frame[sent..]) {
                Ok(0) if sent < frame.len() => {
                    return Err("The worker closed its input too soon".into());
                }
                Ok(n) => {
                    sent += n;
                    worked = true;
                }
                Err(error) if deferred(&error) => (),
                Err(_) => {
                    return Err("Could not send metainfo to the trusted BitTorrent worker".into());
                }
            }
        }
        if sent == frame.len() && stdin.is_some() {
            stdin = None;
        }
        if !output_done {
            match stdout.read(&mut buffer) {
                Ok(0) => {
                    response.finish()?;
                    output_done = true;
                }
                Ok(n) => {
                    if response.feed(&buffer[..n])? {
                        check()?;
                        last_advance = Instant::now();
                        progress(response.last);
                    }
                    worked = true;
                }
                Err(error) if deferred(&error) => (),
                Err(_) => {
                    return Err("Could not read the trusted BitTorrent worker response".into());
                }
            }
        }
        if exit.is_none() {
            exit = child.try_wait()?;
        }
        if let Some(status) = exit {
            if !status.success() {
                return Err(
                    "The trusted BitTorrent worker failed; no alternate transport was used".into(),
                );
            }
            if output_done {
                if sent != frame.len() {
                    return Err(
                        "The trusted BitTorrent worker exited before reading its request".into(),
                    );
                }
                return check();
            }
        }
        if !worked {
            std::thread::sleep(POLL_DELAY);
        }
    }
}

#[cfg(unix)]
fn deferred(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

#[cfg(unix)]
fn make_nonblocking(fd: RawFd) -> Result<(), String> {
    // SAFETY: fcntl receives an owned pipe fd and two flag values, without borrowed pointers.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err("Cannot poll the trusted BitTorrent worker pipes".into());
        }
    }
    Ok(())
}

#[cfg(unix)]
struct RunningChild {
    child: Child,
    reaped: bool,
}

#[cfg(unix)]
impl RunningChild {
    fn try_wait(&mut self) -> Result<Option<ExitStatus>, String> {
        let status = self.child.try_wait().map_err(io_error)?;
        self.reaped = status.is_some();
        Ok(status)
    }
}

#[cfg(unix)]
impl Drop for RunningChild {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        // SAFETY: this PID belongs to the unreaped child in this guard.
        let delivered = unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) } == 0;
        if delivered {
            let deadline = Instant::now() + SHUTDOWN_GRACE;
            while Instant::now() < deadline {
                match self.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => std::thread::sleep(POLL_DELAY),
                    Err(_) => break,
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Response {
    frame: [u8; MAX_FRAME],
    len: usize,
    count: usize,
    file_bytes: u64,
    last: u64,
    complete: bool,
}

impl Response {
    fn new(file_bytes: u64) -> Self {
        Self {
            frame: [0; MAX_FRAME],
            len: 0,
            count: 0,
            file_bytes,
            last: 0,
            complete: false,
        }
    }

    fn feed(&mut self, data: &[u8]) -> Result<bool, String> {
        let mut advanced = false;
        for byte in data {
            if self.complete {
                return Err("The trusted BitTorrent worker sent output after completion".into());
            }
            if *byte == b'\n' {
                self.count += 1;
                if self.count > MAX_FRAMES {
                    return Err("The trusted BitTorrent worker exceeded its output quota".into());
                }
                let line = &self.frame[..self.len];
                if line == b"D" {
                    self.complete = true;
                } else {
                    let bytes = line
                        .strip_prefix(b"P ")
                        .ok_or("Invalid BitTorrent worker response")?;
                    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
                        return Err("Invalid BitTorrent worker progress frame".into());
                    }
                    let value = std::str::from_utf8(bytes)
                        .map_err(|_| "Invalid BitTorrent worker progress frame")?
                        .parse::<u64>()
                        .map_err(|_| "Invalid BitTorrent worker progress frame")?;
                    if value < self.last || value > self.file_bytes {
                        return Err(
                            "The trusted BitTorrent worker reported invalid progress".into()
                        );
                    }
                    advanced |= value > self.last;
                    self.last = value;
                }
                self.len = 0;
            } else {
                if self.len == MAX_FRAME {
                    return Err(
                        "The trusted BitTorrent worker exceeded its response line limit".into(),
                    );
                }
                self.frame[self.len] = *byte;
                self.len += 1;
            }
        }
        Ok(advanced)
    }

    fn finish(&self) -> Result<(), String> {
        if self.len == 0 && self.complete {
            Ok(())
        } else {
            Err("The trusted BitTorrent worker stopped without a complete result".into())
        }
    }
}

#[cfg(test)]
mod tests;
