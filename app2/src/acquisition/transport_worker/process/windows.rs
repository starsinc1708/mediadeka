mod environment;

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    mem::{align_of, size_of},
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::mpsc::{self, TryRecvError},
    thread,
    time::Instant,
};

use sha2::{Digest, Sha256};
use windows_sys::Win32::{
    Foundation::{
        DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle,
    },
    System::{
        JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Pipes::CreatePipe,
        Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
            GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
            LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
            PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
            WaitForSingleObject,
        },
    },
};

use super::{IDLE_LIMIT, MAX_READ_BUFFER, POLL_DELAY, Response, TRANSFER_LIMIT};

const MAX_WORKER: u64 = 64 * 1024 * 1024;
const IMAGE_LOAD_NO_REMOTE: u64 = 1 << 52;
const IMAGE_LOAD_NO_LOW_LABEL: u64 = 1 << 56;
const IMAGE_LOAD_PREFER_SYSTEM32: u64 = 1 << 60;
const IMAGE_LOAD_POLICY: u64 =
    IMAGE_LOAD_NO_REMOTE | IMAGE_LOAD_NO_LOW_LABEL | IMAGE_LOAD_PREFER_SYSTEM32;

pub(in crate::acquisition::transport_worker) struct WindowsTransfer<'a> {
    pub(in crate::acquisition::transport_worker) executable: &'a Path,
    pub(in crate::acquisition::transport_worker) sha256: [u8; 32],
    pub(in crate::acquisition::transport_worker) scratch: &'a Path,
    pub(in crate::acquisition::transport_worker) runner: &'a File,
    pub(in crate::acquisition::transport_worker) frame: &'a [u8],
    pub(in crate::acquisition::transport_worker) file_bytes: u64,
}

pub(in crate::acquisition::transport_worker) fn download_windows(
    transfer: WindowsTransfer<'_>,
    check: &mut impl FnMut() -> Result<(), String>,
    progress: &mut impl FnMut(u64),
) -> Result<(), String> {
    let WindowsTransfer {
        executable,
        sha256,
        scratch,
        runner,
        frame,
        file_bytes,
    } = transfer;
    check()?;
    let (path, _image, _directories) = verify_image(executable, sha256, check)?;
    check()?;
    let (child, input, output) = Worker::spawn(&path, scratch, runner)?;
    thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(2);
        let writer = thread::Builder::new()
            .name("torrent-worker-stdin".into())
            .spawn_scoped(scope, move || (&input).write_all(frame))
            .map_err(|_| "Cannot start the trusted worker input pipe")?;
        let reader = thread::Builder::new()
            .name("torrent-worker-stdout".into())
            .spawn_scoped(scope, move || {
                let mut output = output;
                loop {
                    let mut data = [0; MAX_READ_BUFFER];
                    let count = match output.read(&mut data) {
                        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(0),
                        value => value,
                    };
                    let eof = matches!(count, Ok(0) | Err(_));
                    if send.send(count.map(|n| (n, data))).is_err() || eof {
                        break;
                    }
                }
            });
        let result = if reader.is_ok() {
            observe(&child, &receive, file_bytes, check, progress)
        } else {
            Err("Cannot start the trusted worker output pipe".into())
        };
        drop(receive);
        drop(child);
        let written = writer
            .join()
            .map_err(|_| "Trusted worker input failed")?
            .map_err(|_| "Could not send metainfo to the trusted worker".to_owned());
        if let Ok(reader) = reader {
            reader.join().map_err(|_| "Trusted worker output failed")?;
        }
        result.and(written)
    })
}

fn observe(
    child: &Worker,
    receive: &mpsc::Receiver<std::io::Result<(usize, [u8; MAX_READ_BUFFER])>>,
    file_bytes: u64,
    check: &mut impl FnMut() -> Result<(), String>,
    progress: &mut impl FnMut(u64),
) -> Result<(), String> {
    let mut response = Response::new(file_bytes);
    let mut output_done = false;
    let start = Instant::now();
    let mut last_advance = start;
    loop {
        check()?;
        let now = Instant::now();
        if now.duration_since(start) >= TRANSFER_LIMIT
            || now.duration_since(last_advance) >= IDLE_LIMIT
        {
            return Err("The trusted BitTorrent worker timed out".into());
        }
        if !output_done {
            match receive.try_recv() {
                Ok(Ok((0, _))) => {
                    response.finish()?;
                    output_done = true;
                }
                Ok(Ok((n, buffer))) => {
                    if response.feed(&buffer[..n])? {
                        check()?;
                        last_advance = Instant::now();
                        progress(response.last);
                    }
                }
                Err(TryRecvError::Empty) => (),
                _ => return Err("Could not read the trusted BitTorrent worker response".into()),
            }
        }
        if let Some(exit) = child.exit()? {
            if exit != 0 {
                return Err(
                    "The trusted BitTorrent worker failed; no alternate transport was used".into(),
                );
            }
            if output_done {
                return check();
            }
        }
        thread::sleep(POLL_DELAY);
    }
}

fn verify_image(
    path: &Path,
    expected: [u8; 32],
    check: &mut impl FnMut() -> Result<(), String>,
) -> Result<(std::path::PathBuf, File, Vec<File>), String> {
    if !path.is_absolute()
        || &path.file_name().unwrap_or_default().to_string_lossy()[..]
            != "mediadeka-torrent-worker.exe"
    {
        return Err("The bundled BitTorrent worker path is unsafe".into());
    }
    let directory = path
        .parent()
        .ok_or("Cannot locate the Windows worker directory")?;
    let directory = directory
        .canonicalize()
        .map_err(|_| "Cannot resolve the Windows worker directory")?;
    if !matches!(
        directory.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
    ) {
        return Err("The Windows worker must be on a local disk".into());
    }
    let mut directories = Vec::new();
    for ancestor in directory.ancestors() {
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(ancestor)
            .map_err(|_| "Cannot pin the Windows worker directory")?;
        let metadata = handle
            .metadata()
            .map_err(|_| "Cannot pin the Windows worker directory")?;
        use std::os::windows::fs::MetadataExt;
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("The Windows worker directory must not be a reparse point".into());
        }
        directories.push(handle);
    }
    let path = directory.join("mediadeka-torrent-worker.exe");
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .map_err(|_| "The bundled BitTorrent worker is missing or unsafe")?;
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: handles and writable output are valid for the duration of this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0
        || information.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)
            != 0
        || information.nNumberOfLinks != 1
    {
        return Err("The bundled BitTorrent worker is missing or unsafe".into());
    }
    let length = (u64::from(information.nFileSizeHigh) << 32) | u64::from(information.nFileSizeLow);
    if !(64..=MAX_WORKER).contains(&length) {
        return Err("The bundled BitTorrent worker size is invalid".into());
    }
    let mut dos = [0_u8; 64];
    file.read_exact(&mut dos)
        .map_err(|_| "Cannot verify the Windows BitTorrent worker")?;
    let pe = u32::from_le_bytes(dos[60..64].try_into().map_err(|_| "Invalid PE")?);
    if dos[..2] != *b"MZ" || u64::from(pe) + 6 > length {
        return Err("The bundled BitTorrent worker is not a native Windows executable".into());
    }
    file.seek(std::io::SeekFrom::Start(u64::from(pe)))
        .map_err(|_| "Cannot verify the Windows BitTorrent worker")?;
    let mut signature = [0_u8; 6];
    file.read_exact(&mut signature)
        .map_err(|_| "Cannot verify the Windows BitTorrent worker")?;
    if signature != *b"PE\0\0\x64\x86" {
        return Err("The bundled BitTorrent worker is not Windows x64".into());
    }
    file.rewind()
        .map_err(|_| "Cannot verify the Windows BitTorrent worker")?;
    let mut hasher = Sha256::new();
    let mut got = 0;
    let mut bytes = vec![0_u8; MAX_READ_BUFFER];
    loop {
        check()?;
        let count = file
            .read(&mut bytes)
            .map_err(|_| "Cannot hash the Windows worker")?;
        got += count as u64;
        if got > length {
            return Err("The bundled BitTorrent worker changed".into());
        }
        if count == 0 {
            break;
        }
        hasher.update(&bytes[..count]);
    }
    if got != length || <[u8; 32]>::from(hasher.finalize()) != expected {
        return Err("The bundled BitTorrent worker does not match this Mediadeka build".into());
    }
    Ok((path, file, directories))
}

struct AttributeList {
    _buffer: Vec<usize>,
    ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl AttributeList {
    fn new() -> Result<Self, String> {
        let mut bytes = 0;
        // SAFETY: null requests the required buffer size before initialization.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut bytes) };
        if bytes == 0 || bytes > 64 * 1024 {
            return Err("Cannot configure the trusted worker attributes".into());
        }
        let mut buffer = vec![0_usize; bytes.div_ceil(align_of::<usize>())];
        let ptr = buffer.as_mut_ptr().cast();
        // SAFETY: aligned allocated storage remains live until DeleteProcThreadAttributeList.
        if unsafe { InitializeProcThreadAttributeList(ptr, 3, 0, &mut bytes) } == 0 {
            return Err("Cannot configure the trusted worker attributes".into());
        }
        Ok(Self {
            _buffer: buffer,
            ptr,
        })
    }

    fn set<T>(&self, attribute: u32, values: &[T]) -> Result<(), String> {
        // SAFETY: CreateProcessW uses the supplied handle arrays while they remain in Worker::spawn.
        if unsafe {
            UpdateProcThreadAttribute(
                self.ptr,
                0,
                attribute as usize,
                values.as_ptr().cast(),
                std::mem::size_of_val(values),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err("Cannot configure the trusted worker attributes".into());
        }
        Ok(())
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: ptr identifies the initialized attribute list still owned by _buffer.
        unsafe { DeleteProcThreadAttributeList(self.ptr) };
    }
}

struct Worker {
    job: Option<OwnedHandle>,
    process: OwnedHandle,
}

impl Worker {
    fn spawn(path: &Path, scratch: &Path, runner: &File) -> Result<(Self, File, File), String> {
        // SAFETY: null parameters create an unnamed, non-inheritable Job Object.
        let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        // SAFETY: job is live and limits matches the declared ABI and byte count.
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err("Cannot contain the trusted BitTorrent worker".into());
        }
        let (child_stdin, parent_stdin) = pipe()?;
        let (parent_stdout, child_stdout) = pipe()?;
        let quiet = File::options()
            .write(true)
            .open(r"\\.\NUL")
            .map_err(|_| "Cannot configure trusted worker diagnostics")?;
        let child_stdin = inheritable(&child_stdin)?;
        let child_stdout = inheritable(&child_stdout)?;
        let child_stderr = inheritable(&quiet)?;
        let lease = inheritable(runner)?;

        let handles = [
            child_stdin.as_raw_handle(),
            child_stdout.as_raw_handle(),
            child_stderr.as_raw_handle(),
            lease.as_raw_handle(),
        ];
        let jobs = [job.as_raw_handle()];
        let mitigation = [IMAGE_LOAD_POLICY];
        let list = AttributeList::new()?;
        list.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        list.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
        list.set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &mitigation)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = list.ptr;

        let path = wide(path)?;
        let (environment, working_directory) = environment::worker_context(wide(scratch)?)?;
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: absolute NUL-terminated paths and all handles/attributes outlive CreateProcessW.
        if unsafe {
            CreateProcessW(
                path.as_ptr(),
                null_mut(),
                null(),
                null(),
                1,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                environment.as_ptr().cast(),
                working_directory.as_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        } == 0
        {
            return Err("Cannot launch the trusted worker within its Job Object".into());
        }
        let child = Self {
            job: Some(job),
            process: owned(info.hProcess)?,
        };
        drop(owned(info.hThread)?);
        Ok((child, File::from(parent_stdin), File::from(parent_stdout)))
    }

    fn exit(&self) -> Result<Option<u32>, String> {
        // SAFETY: the process handle is live and GetExitCodeProcess writes a single u32.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: the process handle and output pointer are valid.
                if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
                    return Err("Cannot verify worker process termination".into());
                }
                Ok(Some(code))
            }
            _ => Err("Cannot observe worker process termination".into()),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let running =
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } != WAIT_OBJECT_0;
        if let Some(job) = self.job.take() {
            if running {
                unsafe { TerminateJobObject(job.as_raw_handle(), 23) };
            }
            drop(job);
        }
        if running {
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) };
        }
    }
}

fn wide(path: &Path) -> Result<Vec<u16>, String> {
    let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
    if !path.is_absolute() || wide.contains(&0) {
        return Err("The trusted worker path must be absolute".into());
    }
    wide.push(0);
    Ok(wide)
}

fn owned(handle: HANDLE) -> Result<OwnedHandle, String> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err("Cannot create a trusted worker handle".into());
    }
    // SAFETY: the successful Win32 API call transfers exclusive ownership of the handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn inheritable(source: &impl AsRawHandle) -> Result<OwnedHandle, String> {
    let mut copy = null_mut();
    // SAFETY: source is live; both process pseudo-handles refer to this process.
    if unsafe {
        let current = GetCurrentProcess();
        DuplicateHandle(
            current,
            source.as_raw_handle(),
            current,
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        return Err("Cannot prepare trusted worker handles".into());
    }
    owned(copy)
}

fn pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: both output pointers are writable and null security attributes prevent inheritance by default.
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return Err("Cannot create trusted worker pipe".into());
    }
    Ok((owned(read)?, owned(write)?))
}
