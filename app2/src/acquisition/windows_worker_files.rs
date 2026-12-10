use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    mem::{offset_of, size_of},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL_SIZE_INFORMATION, AclSizeInformation,
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation,
        GetSecurityDescriptorControl, GetTokenInformation, IsValidAcl, IsValidSid, IsWellKnownSid,
        OBJECT_INHERIT_ACE, OWNER_SECURITY_INFORMATION, PSID, SE_DACL_PROTECTED,
        SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
        WinLocalSystemSid,
    },
    Storage::FileSystem::{
        CreateDirectoryW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, READ_CONTROL,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const UNSAFE_STAGE: &str =
    "The Windows worker checkpoint must be private and on a fixed local drive";
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const DRIVE_FIXED: u32 = 3;

pub(super) fn create_checkpoint(path: &Path) -> Result<(), String> {
    let owner = Owner::current()?;
    let sid = owner.sid()?;
    let mut system = "";
    if unsafe { IsWellKnownSid(owner.as_sid(), WinLocalSystemSid) } == 0 {
        system = "(A;OICI;FA;;;SY)";
    }
    let sddl: Vec<u16> = format!("O:{sid}D:P(A;OICI;FA;;;{sid}){system}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = Local(null_mut());
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor.0,
            null_mut(),
        )
    } == 0
    {
        return Err(UNSAFE_STAGE.into());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let parent = path.parent().ok_or(UNSAFE_STAGE)?;
    let (parent, _pinned) = pin_local_directory(parent, false)?;
    let path = parent.join(path.file_name().ok_or(UNSAFE_STAGE)?);
    let path = wide(&path)?;
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
        return Err("Cannot create the protected Windows worker checkpoint".into());
    }
    Ok(())
}

pub(super) fn pin_checkpoint(path: &Path) -> Result<(PathBuf, Vec<File>), String> {
    let (path, pinned) = pin_local_directory(path, true)?;
    let owner = Owner::current()?;
    owner.verify(pinned.last().ok_or(UNSAFE_STAGE)?)?;
    Ok((path, pinned))
}

fn pin_local_directory(path: &Path, read_control: bool) -> Result<(PathBuf, Vec<File>), String> {
    let lexical = std::fs::symlink_metadata(path).map_err(|_| UNSAFE_STAGE)?;
    if !path.is_absolute() || !plain_dir(&lexical) {
        return Err(UNSAFE_STAGE.into());
    }
    let path = path.canonicalize().map_err(|_| UNSAFE_STAGE)?;
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return Err(UNSAFE_STAGE.into()),
        },
        _ => return Err(UNSAFE_STAGE.into()),
    };
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return Err(UNSAFE_STAGE.into());
    }
    let parents: Vec<_> = path.ancestors().collect();
    let mut pinned = Vec::with_capacity(parents.len());
    for name in parents.into_iter().rev() {
        let access = FILE_LIST_DIRECTORY
            | FILE_READ_ATTRIBUTES
            | if name == path && read_control {
                READ_CONTROL
            } else {
                0
            };
        let open = OpenOptions::new()
            .access_mode(access)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(name)
            .map_err(|_| UNSAFE_STAGE)?;
        if !plain_dir(&open.metadata().map_err(|_| UNSAFE_STAGE)?) {
            return Err(UNSAFE_STAGE.into());
        }
        pinned.push(open);
    }
    Ok((path, pinned))
}

fn plain_dir(meta: &std::fs::Metadata) -> bool {
    meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn wide(path: &Path) -> Result<Vec<u16>, String> {
    let path: Vec<_> = path.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(UNSAFE_STAGE.into());
    }
    Ok(path.into_iter().chain([0]).collect())
}

struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

struct Owner {
    aligned_token_user: Vec<usize>,
}

impl Owner {
    fn current() -> Result<Self, String> {
        let mut token = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(UNSAFE_STAGE.into());
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let capacity = size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize;
        let mut aligned_token_user = vec![0; capacity.div_ceil(size_of::<usize>())];
        let mut written = 0;
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                aligned_token_user.as_mut_ptr().cast(),
                capacity as u32,
                &mut written,
            )
        } == 0
            || written < size_of::<TOKEN_USER>() as u32
        {
            return Err(UNSAFE_STAGE.into());
        }
        Ok(Self { aligned_token_user })
    }

    fn as_sid(&self) -> PSID {
        unsafe {
            (*self.aligned_token_user.as_ptr().cast::<TOKEN_USER>())
                .User
                .Sid
        }
    }

    fn sid(&self) -> Result<String, String> {
        let mut text = null_mut();
        if unsafe { ConvertSidToStringSidW(self.as_sid(), &mut text) } == 0 {
            return Err(UNSAFE_STAGE.into());
        }
        let _owned = Local(text.cast());
        for len in 0..192 {
            if unsafe { *text.add(len) } == 0 {
                return String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) })
                    .map_err(|_| UNSAFE_STAGE.into());
            }
        }
        Err(UNSAFE_STAGE.into())
    }

    fn verify(&self, dir: &File) -> Result<(), String> {
        let mut owner = null_mut();
        let mut acl = null_mut();
        let mut descriptor = Local(null_mut());
        let mut control = 0;
        let mut revision = 0;
        let status = unsafe {
            GetSecurityInfo(
                dir.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor.0,
            )
        };
        if status != 0
            || owner.is_null()
            || acl.is_null()
            || unsafe { EqualSid(owner, self.as_sid()) } == 0
            || unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) }
                == 0
            || control & SE_DACL_PROTECTED == 0
            || unsafe { IsValidAcl(acl) } == 0
        {
            return Err(UNSAFE_STAGE.into());
        }
        let mut info = ACL_SIZE_INFORMATION::default();
        if unsafe {
            GetAclInformation(
                acl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        } == 0
            || !(1..=2).contains(&info.AceCount)
        {
            return Err(UNSAFE_STAGE.into());
        }
        let mut owner_found = false;
        let mut system_found = false;
        for i in 0..info.AceCount {
            let mut raw = null_mut();
            if unsafe { GetAce(acl, i, &mut raw) } == 0 || raw.is_null() {
                return Err(UNSAFE_STAGE.into());
            }
            let header = unsafe { &*raw.cast::<ACE_HEADER>() };
            if header.AceType != ACCESS_ALLOWED_ACE_TYPE
                || u32::from(header.AceFlags) != CONTAINER_INHERIT_ACE | OBJECT_INHERIT_ACE
                || usize::from(header.AceSize) < offset_of!(ACCESS_ALLOWED_ACE, SidStart) + 8
                || unsafe { (*raw.cast::<ACCESS_ALLOWED_ACE>()).Mask } != FILE_ALL_ACCESS
            {
                return Err(UNSAFE_STAGE.into());
            }
            let sid = unsafe {
                raw.cast::<u8>()
                    .add(offset_of!(ACCESS_ALLOWED_ACE, SidStart))
            };
            let sub_authorities = usize::from(unsafe { *sid.add(1) });
            if 8 + 4 * sub_authorities
                > usize::from(header.AceSize) - offset_of!(ACCESS_ALLOWED_ACE, SidStart)
                || unsafe { IsValidSid(sid.cast()) } == 0
            {
                return Err(UNSAFE_STAGE.into());
            }
            if !owner_found && unsafe { EqualSid(sid.cast(), self.as_sid()) } != 0 {
                owner_found = true;
            } else if !system_found && unsafe { IsWellKnownSid(sid.cast(), WinLocalSystemSid) } != 0
            {
                system_found = true;
            } else {
                return Err(UNSAFE_STAGE.into());
            }
        }
        if owner_found
            && (system_found || unsafe { IsWellKnownSid(self.as_sid(), WinLocalSystemSid) } != 0)
        {
            return Ok(());
        }
        Err(UNSAFE_STAGE.into())
    }
}

#[cfg(test)]
mod tests {
    use super::{create_checkpoint, pin_checkpoint};

    #[test]
    fn ordinary_inherited_checkpoint_is_not_reused() {
        let temp = tempfile::tempdir().unwrap();
        let checkpoint = temp.path().join("checkpoint");
        std::fs::create_dir(&checkpoint).unwrap();
        assert!(pin_checkpoint(&checkpoint).is_err());
    }

    #[test]
    fn protected_checkpoint_cannot_be_renamed_while_pinned() {
        let temp = tempfile::tempdir().unwrap();
        let checkpoint = temp.path().join("checkpoint");
        let replacement = temp.path().join("replacement");
        create_checkpoint(&checkpoint).unwrap();
        let (resolved, pinned) = pin_checkpoint(&checkpoint).unwrap();
        assert_eq!(resolved, checkpoint.canonicalize().unwrap());
        std::fs::write(checkpoint.join("file"), b"owned").unwrap();
        assert!(std::fs::rename(&checkpoint, &replacement).is_err());
        drop(pinned);
        std::fs::rename(&checkpoint, &replacement).unwrap();
        assert_eq!(std::fs::read(replacement.join("file")).unwrap(), b"owned");
    }
}
