#[cfg(windows)]
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

const UNAVAILABLE: &str = "Cannot resolve the trusted worker system directory";

#[cfg(windows)]
pub(super) fn worker_context(mut directory: Vec<u16>) -> Result<(Vec<u16>, Vec<u16>), String> {
    let mut buffer = vec![0_u16; 32_768];
    let length = unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    if length == 0 || length as usize >= buffer.len() {
        return Err(UNAVAILABLE.into());
    }
    let root = &buffer[..length as usize];
    let block = system_root_block(root)?;
    if directory.len() >= windows_sys::Win32::Foundation::MAX_PATH as usize {
        directory.clear();
        directory.extend_from_slice(root);
        directory.push(0);
    }
    Ok((block, directory))
}

fn system_root_block(directory: &[u16]) -> Result<Vec<u16>, String> {
    let [drive, 0x3a, 0x5c, ..] = directory else {
        return Err(UNAVAILABLE.into());
    };
    if !matches!(*drive, 0x41..=0x5a | 0x61..=0x7a) || directory.contains(&0) {
        return Err(UNAVAILABLE.into());
    }
    Ok("SystemRoot="
        .encode_utf16()
        .chain(directory.iter().copied())
        .chain([0, 0])
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_root_is_the_only_worker_environment_entry() {
        let root = r"E:\Система Windows";
        let block = system_root_block(&root.encode_utf16().collect::<Vec<_>>()).unwrap();
        assert_eq!(
            block,
            format!("SystemRoot={root}\0\0")
                .encode_utf16()
                .collect::<Vec<_>>()
        );
        for invalid in [
            "",
            "Windows",
            r"\\server\Windows",
            "C:\\Windows\0PATH=injected",
        ] {
            assert!(system_root_block(&invalid.encode_utf16().collect::<Vec<_>>()).is_err());
        }
    }
}
