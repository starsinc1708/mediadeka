use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
};

use super::{EXE, EXE_LIMIT, Validation, copy_bounded, digest, failed};

#[cfg(target_os = "linux")]
const ARCHIVE_SHA256: &str = "c86b255aa7337862c1105c688eccd0f0a8629df96b5e49dfd359b218aea18446";
#[cfg(target_os = "macos")]
const ARCHIVE_SHA256: &str = "21cfc313cc669a2c24895a12456335d7e48b6d4265ee6d792b249fa14923f425";
#[cfg(target_os = "linux")]
const EXECUTABLE_SHA256: &str = "a035d5e450d86382eaffa770cdf8cf75b79f94c7fb537373aa2a568fa5ceb2b4";
#[cfg(target_os = "macos")]
const EXECUTABLE_SHA256: &str = "cfba4c88bdc3a6dd4f686f5821249238d46ad43560b030676678bbad66fe3889";
#[cfg(target_os = "linux")]
const PREVIOUS_EXECUTABLE_SHA256: &str =
    "853d0237924c3c051a11d5fef3b921f7e865b522834bc5d874770f6c3c04b8ae";
#[cfg(target_os = "macos")]
const PREVIOUS_EXECUTABLE_SHA256: &str =
    "4b1e791b0d58df77c3849b617fd03042c65ed3fbd970b4325d5c2fdf0f2cbc2a";

pub(super) fn extract(
    archive: &Path,
    destination: &Path,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    if digest(archive)? != ARCHIVE_SHA256 {
        return Err(crate::tr!("soloist.release-checksum-required").into());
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
        return Err(crate::tr!("soloist.archive-binary-missing").into());
    }
    Ok(())
}

pub(super) fn make_executable(path: &Path) -> Result<(), String> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(failed)
}

pub(super) fn validate_native(path: &Path, validation: Validation) -> Result<(), String> {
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
    if !native || !accepts_executable_digest(&digest(path)?, validation) {
        return Err(crate::tr!("soloist.release-binary-mismatch").into());
    }
    Ok(())
}

fn accepts_executable_digest(sha256: &str, validation: Validation) -> bool {
    sha256 == EXECUTABLE_SHA256
        || (matches!(validation, Validation::Installed) && sha256 == PREVIOUS_EXECUTABLE_SHA256)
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
    fn previous_digest_is_only_accepted_for_installed_soloist() {
        assert!(accepts_executable_digest(
            EXECUTABLE_SHA256,
            Validation::Installed,
        ));
        assert!(accepts_executable_digest(
            PREVIOUS_EXECUTABLE_SHA256,
            Validation::Installed,
        ));
        for validation in [Validation::ExistingForInstall, Validation::Download] {
            assert!(accepts_executable_digest(EXECUTABLE_SHA256, validation));
            assert!(!accepts_executable_digest(
                PREVIOUS_EXECUTABLE_SHA256,
                validation,
            ));
        }
        assert!(!accepts_executable_digest(
            ARCHIVE_SHA256,
            Validation::Installed,
        ));
    }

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
        validate_native(&installed.executable, Validation::ExistingForInstall).unwrap();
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
