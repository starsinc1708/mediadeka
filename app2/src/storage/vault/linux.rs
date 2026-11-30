use std::{
    ffi::{CString, c_char, c_int, c_void},
    io,
    ptr::{self, NonNull},
    slice,
    sync::OnceLock,
};

use libloading::Library;

pub(super) use super::unix::guard;

pub(super) const BLOB_LIMIT: usize = 2560;
const SCHEMA_FLAGS_NONE: c_int = 0;
const SCHEMA_ATTRIBUTE_STRING: c_int = 0;
const END_ATTRIBUTES: *const c_char = ptr::null();

type Schema = *mut c_void;
type Value = *mut c_void;
type GLibError = *mut c_void;
type Cancellable = *mut c_void;
type Lookup = unsafe extern "C" fn(Schema, Cancellable, *mut GLibError, ...) -> Value;
type Store = unsafe extern "C" fn(
    Schema,
    *const c_char,
    *const c_char,
    Value,
    Cancellable,
    *mut GLibError,
    ...
) -> c_int;
type Clear = unsafe extern "C" fn(Schema, Cancellable, *mut GLibError, ...) -> c_int;

struct Api {
    schema_new: unsafe extern "C" fn(*const c_char, c_int, ...) -> Schema,
    schema_unref: unsafe extern "C" fn(Schema),
    value_new: unsafe extern "C" fn(*const c_char, isize, *const c_char) -> Value,
    value_get: unsafe extern "C" fn(Value, *mut usize) -> *const u8,
    value_unref: unsafe extern "C" fn(Value),
    error_free: unsafe extern "C" fn(GLibError),
    lookup: Lookup,
    store: Store,
    clear: Clear,
    _library: Library,
}

impl Api {
    fn get() -> io::Result<&'static Self> {
        static API: OnceLock<io::Result<Api>> = OnceLock::new();
        API.get_or_init(Self::load)
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), error.to_string()))
    }

    fn load() -> io::Result<Self> {
        // SAFETY: Load the system libsecret ABI by its versioned soname. This intentionally
        // defers the dependency so a guest profile can run without a vault installed.
        let library = unsafe { Library::new("libsecret-1.so.0") }.map_err(|_| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Установите libsecret и запустите службу Secret Service.",
            )
        })?;
        // SAFETY: The types above match the libsecret and GLib C declarations. The handle
        // remains open in Api for the lifetime of the copied function pointers.
        unsafe {
            Ok(Self {
                schema_new: symbol(&library, b"secret_schema_new\0")?,
                schema_unref: symbol(&library, b"secret_schema_unref\0")?,
                value_new: symbol(&library, b"secret_value_new\0")?,
                value_get: symbol(&library, b"secret_value_get\0")?,
                value_unref: symbol(&library, b"secret_value_unref\0")?,
                error_free: symbol(&library, b"g_error_free\0")?,
                lookup: symbol(&library, b"secret_password_lookup_binary_sync\0")?,
                store: symbol(&library, b"secret_password_store_binary_sync\0")?,
                clear: symbol(&library, b"secret_password_clear_sync\0")?,
                _library: library,
            })
        }
    }

    fn schema(&self) -> io::Result<OwnedPointer> {
        // SAFETY: The schema owns its name and attribute definition. C varargs end with NULL.
        let schema = unsafe {
            (self.schema_new)(
                c"io.github.starsinc1708.Mediadeka.Account".as_ptr(),
                SCHEMA_FLAGS_NONE,
                c"target".as_ptr(),
                SCHEMA_ATTRIBUTE_STRING,
                END_ATTRIBUTES,
            )
        };
        OwnedPointer::new(schema, self.schema_unref).ok_or_else(unavailable)
    }

    fn check(&self, error: GLibError) -> io::Result<()> {
        if error.is_null() {
            return Ok(());
        }
        // SAFETY: libsecret returns an owned GError in the out parameter on failure.
        unsafe { (self.error_free)(error) };
        Err(unavailable())
    }
}

unsafe fn symbol<T: Copy>(library: &Library, name: &[u8]) -> io::Result<T> {
    // SAFETY: The constructor supplies a NUL-terminated libsecret symbol name and its exact type.
    unsafe { library.get::<T>(name) }
        .map(|symbol| *symbol)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Установленный libsecret не поддерживает бинарные данные входа.",
            )
        })
}

struct OwnedPointer {
    pointer: NonNull<c_void>,
    release: unsafe extern "C" fn(*mut c_void),
}

impl OwnedPointer {
    fn new(pointer: *mut c_void, release: unsafe extern "C" fn(*mut c_void)) -> Option<Self> {
        NonNull::new(pointer).map(|pointer| Self { pointer, release })
    }

    fn as_ptr(&self) -> *mut c_void {
        self.pointer.as_ptr()
    }
}

impl Drop for OwnedPointer {
    fn drop(&mut self) {
        // SAFETY: The pointer has one owned libsecret reference and release matches its type.
        unsafe { (self.release)(self.as_ptr()) };
    }
}

pub(super) fn read(target: &str) -> io::Result<Option<Vec<u8>>> {
    let api = Api::get()?;
    let schema = api.schema()?;
    let target = attribute(target)?;
    let mut error = ptr::null_mut();
    // SAFETY: The schema, attribute string and error output are live through the synchronous call.
    let value = unsafe {
        (api.lookup)(
            schema.as_ptr(),
            ptr::null_mut(),
            &mut error,
            c"target".as_ptr(),
            target.as_ptr(),
            END_ATTRIBUTES,
        )
    };
    let value = OwnedPointer::new(value, api.value_unref);
    api.check(error)?;
    let Some(value) = value else {
        return Ok(None);
    };
    let mut length = 0;
    // SAFETY: The bytes are owned by the live SecretValue, and length is its writable output.
    let bytes = unsafe { (api.value_get)(value.as_ptr(), &mut length) };
    if length == 0 {
        return Ok(Some(Vec::new()));
    }
    if bytes.is_null() || length > BLOB_LIMIT {
        return Err(super::invalid_blob());
    }
    // SAFETY: The foreign slice is initialized for this length until value's reference is released.
    Ok(Some(
        unsafe { slice::from_raw_parts(bytes, length) }.to_vec(),
    ))
}

pub(super) fn write(target: &str, value: &[u8]) -> io::Result<()> {
    let api = Api::get()?;
    let schema = api.schema()?;
    let target = attribute(target)?;
    // SAFETY: value_new copies the live bytes with the passed explicit length.
    let secret = unsafe {
        (api.value_new)(
            value.as_ptr().cast(),
            value.len() as isize,
            c"application/octet-stream".as_ptr(),
        )
    };
    let secret = OwnedPointer::new(secret, api.value_unref).ok_or_else(unavailable)?;
    let mut error = ptr::null_mut();
    // SAFETY: The pointers are live, NULL selects the persistent default collection, and the
    // one attribute is passed using the string type declared by the schema.
    let stored = unsafe {
        (api.store)(
            schema.as_ptr(),
            ptr::null(),
            c"Mediadeka".as_ptr(),
            secret.as_ptr(),
            ptr::null_mut(),
            &mut error,
            c"target".as_ptr(),
            target.as_ptr(),
            END_ATTRIBUTES,
        )
    };
    api.check(error)?;
    if stored == 0 {
        Err(unavailable())
    } else {
        Ok(())
    }
}

pub(super) fn delete(target: &str) -> io::Result<()> {
    let api = Api::get()?;
    let schema = api.schema()?;
    let attribute_value = attribute(target)?;
    let mut error = ptr::null_mut();
    // SAFETY: The schema and attribute outlive the synchronous call. The target is exact.
    let cleared = unsafe {
        (api.clear)(
            schema.as_ptr(),
            ptr::null_mut(),
            &mut error,
            c"target".as_ptr(),
            attribute_value.as_ptr(),
            END_ATTRIBUTES,
        )
    };
    api.check(error)?;
    // Secret Service clears unlocked items. If nothing was removed, check that the target
    // is actually absent so a temporary lock does not look like successful deletion.
    if cleared == 0 && read(target)?.is_some() {
        return Err(unavailable());
    }
    Ok(())
}

fn attribute(target: &str) -> io::Result<CString> {
    CString::new(target).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Некорректный адрес данных входа.",
        )
    })
}

fn unavailable() -> io::Error {
    io::Error::other("Secret Service недоступна. Проверьте, что хранилище ключей разблокировано.")
}
