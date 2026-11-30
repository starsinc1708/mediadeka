use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
};

use super::{EXE, EXE_LIMIT, copy_bounded, digest, failed};

// The vendor's distribution URL is moving. Verify the archive and executable
// of the approved build before running them, and refresh these together.
#[cfg(target_os = "linux")]
const ARCHIVE_SHA256: &str = "bece04a8be94690e9a080e725258ae55c71911f6eb073a8f398804608b611150";
#[cfg(target_os = "macos")]
const ARCHIVE_SHA256: &str = "a3b3b76311ff1d823735af86a33d8cf266a3a658c8333460b77cf76d8e1e9997";
#[cfg(target_os = "linux")]
const EXECUTABLE_SHA256: &str = "853d0237924c3c051a11d5fef3b921f7e865b522834bc5d874770f6c3c04b8ae";
#[cfg(target_os = "macos")]
const EXECUTABLE_SHA256: &str = "4b1e791b0d58df77c3849b617fd03042c65ed3fbd970b4325d5c2fdf0f2cbc2a";

pub(super) fn extract(
    archive: &Path,
    destination: &Path,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    if digest(archive)? != ARCHIVE_SHA256 {
        return Err(
            "Spotify обновил Soloist. Для этой сборки нужна проверенная контрольная сумма.".into(),
        );
    }
    let output = File::create(destination).map_err(failed)?;
    // Extract the one known member to a stream. Tar cannot create paths from
    // archive entries or set their modes in the profile.
    let mut tar = Command::new("/usr/bin/tar")
        .env_remove("TAR_OPTIONS")
        .env_remove("GZIP")
        .arg("-xOzf")
        .arg(archive)
        .arg(EXE)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let stream = tar.stdout.take().expect("piped tar output");
    let result = copy_bounded(stream, output, EXE_LIMIT, cancelled);
    if result.is_err() {
        let _ = tar.kill();
    }
    let status = tar.wait().map_err(failed)?;
    if !status.success() || result? == 0 {
        return Err("Архив Soloist не содержит исполняемого файла.".into());
    }
    Ok(())
}

pub(super) fn make_executable(path: &Path) -> Result<(), String> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(failed)
}

pub(super) fn validate_native(path: &Path, _: bool) -> Result<(), String> {
    let mut header = [0; 20];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(failed)?;
    #[cfg(target_os = "linux")]
    let native = header.starts_with(b"\x7fELF\x02\x01\x01")
        && matches!(le_u16(&header[16..18]), 2 | 3)
        && le_u16(&header[18..20]) == 62;
    #[cfg(target_os = "macos")]
    let native = header.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        && u32::from_le_bytes(header[4..8].try_into().unwrap()) == 0x0100000c
        && u32::from_le_bytes(header[12..16].try_into().unwrap()) == 2;
    if !native || digest(path)? != EXECUTABLE_SHA256 {
        return Err(
            "Исполняемый файл Soloist не соответствует проверенной сборке для системы.".into(),
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn le_u16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes.try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::soloist::daemon::prepare_key;
    use crate::soloist::install::{inspect, install};

    #[test]
    #[ignore = "downloads and executes Spotify's official native Soloist --version"]
    fn live_desktop_install_from_spotify_cdn() {
        let profile = tempfile::tempdir().unwrap();
        let cancelled = AtomicBool::new(false);
        let installed = install(profile.path(), &cancelled).unwrap();
        assert_eq!(
            inspect(profile.path()).unwrap().unwrap().version,
            installed.version
        );
        validate_native(&installed.executable, true).unwrap();
        let data = tempfile::tempdir().unwrap();
        let stored = data.path().join("credentials/api_key");
        let temporary = prepare_key(
            &installed,
            data.path(),
            "mediadeka-synthetic-local-key-check",
            &cancelled,
        )
        .unwrap();
        assert_eq!(
            fs::metadata(&stored).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(temporary);
        assert!(!stored.exists());
        println!(
            "Spotify CDN native binary installed and executed, version {}",
            installed.version
        );
    }
}
