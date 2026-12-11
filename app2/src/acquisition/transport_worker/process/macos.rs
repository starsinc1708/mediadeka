use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        io::{AsRawFd, RawFd},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use sha2::{Digest, Sha256};

const MAX_WORKER: u64 = 64 * 1024 * 1024;
const NAME: &str = "mediadeka-torrent-worker";
const MACH_MAGIC: u32 = 0xfeed_facf;
const MACH_ARM64: u32 = 0x0100_000c;
const MACH_EXECUTE: u32 = 2;
pub(super) const OWNER_READY: &[u8] = b"W\n";

pub(super) struct PreparedMacWorker {
    executable: PathBuf,
    _image: tempfile::TempDir,
    owner: UnixStream,
    inherited: UnixStream,
}

impl PreparedMacWorker {
    pub(super) fn from_bundle(
        application: &Path,
        expected: [u8; 32],
        check: &mut impl FnMut() -> Result<(), String>,
    ) -> Result<Self, String> {
        let directory = application
            .parent()
            .filter(|directory| directory.ends_with("Contents/MacOS"))
            .ok_or("Cannot locate the Mediadeka macOS bundle")?;
        let source = directory.join(NAME);
        let mut input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&source)
            .map_err(|_| "The bundled BitTorrent worker is missing")?;
        let file = input.metadata().map_err(error)?;
        let named = fs::symlink_metadata(source).map_err(error)?;
        if !regular_executable(&file)
            || !regular_executable(&named)
            || file.dev() != named.dev()
            || file.ino() != named.ino()
            || file.len() & 3 != 0
            || !(32..=MAX_WORKER).contains(&file.len())
        {
            return Err("The bundled macOS BitTorrent worker is unsafe".into());
        }

        let mut header = [0; 32];
        input.read_exact(&mut header).map_err(error)?;
        if !arm64_mach_executable(&header) {
            return Err("The bundled macOS BitTorrent worker must be a thin ARM64 Mach-O".into());
        }
        input.rewind().map_err(error)?;
        let image = tempfile::Builder::new()
            .prefix("mediadeka-torrent-launch-")
            .tempdir()
            .map_err(error)?;
        let executable = image.path().join(NAME);
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&executable)
            .map_err(error)?;
        copy_paired_bytes(&mut input, &mut output, file.len(), expected, check)?;
        output
            .set_permissions(fs::Permissions::from_mode(0o500))
            .map_err(error)?;
        output.sync_all().map_err(error)?;
        drop(output);

        let (owner, inherited) = UnixStream::pair().map_err(error)?;
        Ok(Self {
            executable,
            _image: image,
            owner,
            inherited,
        })
    }

    pub(super) fn command(&self, scratch: &Path, runner: &File) -> Result<Command, String> {
        let inherited = self.inherited.as_raw_fd();
        let owner_write = self.owner.as_raw_fd();
        let runner = runner.as_raw_fd();
        if inherited < 3 || owner_write < 3 || runner < 3 {
            return Err("Invalid BitTorrent worker liveness descriptors".into());
        }
        let expected_parent = std::process::id() as libc::pid_t;
        let mut command = Command::new(&self.executable);
        command
            .arg("--owner-fd")
            .arg(inherited.to_string())
            .env_clear()
            .current_dir(scratch)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // SAFETY: this pre-exec only calls async-signal-safe syscalls using copied scalar values.
        unsafe {
            command.pre_exec(move || {
                if libc::getppid() != expected_parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                if libc::close(owner_write) != 0 {
                    return Err(io::Error::last_os_error());
                }
                inherit(inherited)?;
                inherit(runner)?;
                Ok(())
            });
        }
        Ok(command)
    }
}

fn regular_executable(meta: &Metadata) -> bool {
    meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o022 == 0 && meta.mode() & 0o111 != 0
}

fn arm64_mach_executable(header: &[u8; 32]) -> bool {
    let words = header.as_chunks::<4>().0;
    u32::from_le_bytes(words[0]) == MACH_MAGIC
        && u32::from_le_bytes(words[1]) == MACH_ARM64
        && u32::from_le_bytes(words[3]) == MACH_EXECUTE
}

fn copy_paired_bytes(
    input: &mut impl Read,
    output: &mut impl Write,
    expected_len: u64,
    expected: [u8; 32],
    check: &mut impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut bytes = 0;
    loop {
        check()?;
        let n = input.read(&mut buffer).map_err(error)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > expected_len {
            return Err("The bundled BitTorrent worker changed while staging".into());
        }
        sha.update(&buffer[..n]);
        output.write_all(&buffer[..n]).map_err(error)?;
    }
    if bytes != expected_len || <[u8; 32]>::from(sha.finalize()) != expected {
        return Err("The bundled BitTorrent worker does not match this Mediadeka build".into());
    }
    check()
}

fn inherit(fd: RawFd) -> io::Result<()> {
    // SAFETY: fd is an existing pre-exec descriptor and fcntl only accepts scalar flags.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn error(e: io::Error) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_thin_arm64_executable_is_an_acceptable_helper_image() {
        let mut body = [0; 32];
        body[..4].copy_from_slice(&MACH_MAGIC.to_le_bytes());
        body[4..8].copy_from_slice(&MACH_ARM64.to_le_bytes());
        body[12..16].copy_from_slice(&MACH_EXECUTE.to_le_bytes());
        assert!(arm64_mach_executable(&body));
        body[4..8].copy_from_slice(&0x0100_0007_u32.to_le_bytes());
        assert!(!arm64_mach_executable(&body));
        body[..4].copy_from_slice(b"\x7fELF");
        assert!(!arm64_mach_executable(&body));
    }

    #[test]
    fn copied_worker_bytes_must_match_the_embedded_digest() {
        let source = b"fixture";
        let digest = Sha256::digest(source).into();
        let mut output = Vec::new();
        copy_paired_bytes(&mut &source[..], &mut output, 7, digest, &mut || Ok(())).unwrap();
        assert_eq!(output, source);
        assert!(
            copy_paired_bytes(&mut &source[..], &mut output, 6, digest, &mut || Ok(())).is_err()
        );
        assert!(
            copy_paired_bytes(&mut &source[..], &mut output, 7, [0; 32], &mut || Ok(())).is_err()
        );
    }
}
