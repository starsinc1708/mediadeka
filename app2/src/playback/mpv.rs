mod library;
mod video;

use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_char, c_int, c_ulong, c_void},
    ptr::{self, NonNull},
    sync::Arc,
};

use crate::storage::AudioStaging;

use super::{AudioDevice, AudioQuality, DEFAULT_AUDIO_DEVICE, SignalFormat, relay::Relay};
use library::Library;
pub(super) use video::SoftwareVideo;

// ABI from the libmpv SDK's mpv/client.h. The handle and all calls stay on the
// playback worker. Returned event data is copied before calling wait_event again.
const FORMAT_NONE: c_int = 0;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const VIDEO_POSITION_REQUEST: u64 = 2;
const ERROR_OPTION_NOT_FOUND: c_int = -5;
const MIN_CLIENT_VERSION: c_ulong = (2 << 16) | 3;

type Handle = *mut c_void;

#[repr(C)]
struct RawEvent {
    id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *const c_void,
}

#[repr(C)]
struct PropertyEvent {
    name: *const c_char,
    format: c_int,
    data: *const c_void,
}

#[repr(C)]
struct EndFileEvent {
    reason: c_int,
    error: c_int,
    playlist_entry_id: i64,
    playlist_insert_id: i64,
    playlist_insert_num_entries: c_int,
}

#[repr(C)]
struct HookEvent {
    name: *const c_char,
    id: u64,
}

pub(super) enum Event {
    Start(i64),
    End { id: i64, result: Result<(), String> },
    Loaded,
    AudioChanged,
    Seek,
    Restarted,
    Paused(bool),
    Buffering(bool),
    Position(f64),
    VideoPosition(Result<f64, String>),
    Duration(Option<f64>),
    Seekable(bool),
    VideoAspect(Option<f64>),
    HardwareChanged,
    Eof(bool),
    CommandError(String),
    Volume(f64),
    Devices,
    Device,
    DecodeError,
    Overflow,
    StartHook(u64),
    UnexpectedStop,
    Other,
}

macro_rules! mpv_api {
    ($($name:ident: $ty:ty),* $(,)?) => {
        struct Api {
            $($name: $ty,)*
            _library: Library,
        }

        impl Api {
            fn load() -> Result<Self, String> {
                let library = Library::load()?;
                $(
                    // The SDK declares this symbol with the signature given below.
                    let $name = {
                        let name = CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes())
                            .expect("static libmpv symbol");
                        let address = library.symbol(name)
                            .ok_or_else(|| crate::trf!("playback.mpv-symbol-missing", name = stringify!($name)))?;
                        unsafe { std::mem::transmute::<*mut c_void, $ty>(address) }
                    };
                )*
                Ok(Self { $($name,)* _library: library })
            }
        }
    };
}

mpv_api! {
    mpv_client_api_version: unsafe extern "C" fn() -> c_ulong,
    mpv_create: unsafe extern "C" fn() -> Handle,
    mpv_initialize: unsafe extern "C" fn(Handle) -> c_int,
    mpv_terminate_destroy: unsafe extern "C" fn(Handle),
    mpv_error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    mpv_set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    mpv_command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    mpv_command_async: unsafe extern "C" fn(Handle, u64, *const *const c_char) -> c_int,
    mpv_get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    mpv_get_property_async: unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int,
    mpv_get_property_string: unsafe extern "C" fn(Handle, *const c_char) -> *mut c_char,
    mpv_set_property_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    mpv_observe_property: unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int,
    mpv_request_log_messages: unsafe extern "C" fn(Handle, *const c_char) -> c_int,
    mpv_wait_event: unsafe extern "C" fn(Handle, f64) -> *const RawEvent,
    mpv_hook_add: unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int,
    mpv_hook_continue: unsafe extern "C" fn(Handle, u64) -> c_int,
    mpv_free: unsafe extern "C" fn(*mut c_void),
}

pub(super) struct Mpv {
    api: Api,
    handle: NonNull<c_void>,
    pub(super) equalizer: RefCell<Option<super::EqPreset>>,
    pub(super) loudness: Cell<Option<super::Normalization>>,
    gapless_hook: Cell<bool>,
    staged_audio: RefCell<Option<Arc<AudioStaging>>>,
}

impl Mpv {
    pub(super) fn open() -> Result<Self, String> {
        let options: &[(&CStr, &CStr)] = if Self::capture_uses_null_output() {
            &[(c"ao", c"null")]
        } else {
            &[]
        };
        let mpv = Self::initialize(options)?;
        for (name, format) in [
            (c"pause", FORMAT_FLAG),
            (c"paused-for-cache", FORMAT_FLAG),
            (c"time-pos", FORMAT_DOUBLE),
            (c"duration", FORMAT_DOUBLE),
            (c"seekable", FORMAT_FLAG),
            (c"volume", FORMAT_DOUBLE),
            (c"audio-device-list", FORMAT_NONE),
            (c"audio-device", FORMAT_NONE),
            (c"audio-params", FORMAT_NONE),
            (c"audio-out-params", FORMAT_NONE),
        ] {
            // libmpv copies the property name while registering this observation.
            let result =
                unsafe { (mpv.api.mpv_observe_property)(mpv.raw(), 0, name.as_ptr(), format) };
            mpv.check(result)?;
        }
        Ok(mpv)
    }

    pub(super) fn playback_output(&self) -> Option<String> {
        let output = self.string(c"current-ao")?;
        let null = output == "null";
        (null == Self::capture_uses_null_output()).then_some(output)
    }

    fn capture_uses_null_output() -> bool {
        cfg!(all(windows, feature = "capture"))
            && std::env::var("MEDIADEKA_LOCALIZATION_CAPTURE").as_deref() == Ok("1")
    }

    pub(super) fn open_stream_probe(local_file: bool) -> Result<Self, String> {
        let protocols = if local_file {
            c"protocol_whitelist=file"
        } else {
            c"protocol_whitelist=[http,https,tcp,tls,httpproxy,crypto]"
        };
        let mut options = vec![
            (c"ao", c"null"),
            (c"pause", c"yes"),
            (c"cache", c"no"),
            (c"autoload-files", c"no"),
            (c"network-timeout", c"1"),
            (c"demuxer", c"lavf"),
            (c"demuxer-lavf-o", protocols),
        ];
        if local_file {
            options.push((c"access-references", c"no"));
        }
        Self::initialize(&options)
    }

    pub(super) fn open_pcm_decode(
        output: &str,
        sample_rate_hz: u32,
        max_seconds: u32,
    ) -> Result<Self, String> {
        let output = CString::new(output).map_err(|_| "Недопустимый путь проверки аудио.")?;
        let rate = CString::new(sample_rate_hz.to_string()).expect("numeric sample rate");
        let end = CString::new(max_seconds.to_string()).expect("numeric duration");
        let mpv = Self::initialize(&[
            (c"ao", c"pcm"),
            (c"gapless-audio", c"no"),
            (c"ao-pcm-file", &output),
            (c"ao-pcm-waveheader", c"no"),
            (c"ao-pcm-append", c"yes"),
            (c"audio-format", c"s16"),
            (c"audio-samplerate", &rate),
            (c"audio-channels", c"stereo"),
            (c"autoload-files", c"no"),
            (c"pause", c"yes"),
            (c"end", &end),
            (c"demuxer", c"lavf"),
            // Only standalone audio containers are accepted into the profile cache.
            // A remote playlist must not open other resources during validation.
            (
                c"demuxer-lavf-o",
                c"format_whitelist=[aac,aiff,ape,asf,caf,flac,matroska,mov,mp3,ogg,tta,wav,wv],protocol_whitelist=file",
            ),
        ])?;
        // Request only errors. The log text can contain paths and is not retained.
        mpv.check(unsafe { (mpv.api.mpv_request_log_messages)(mpv.raw(), c"error".as_ptr()) })?;
        Ok(mpv)
    }

    fn initialize(options: &[(&CStr, &CStr)]) -> Result<Self, String> {
        let api = Api::load()?;
        // Both symbols are available before creating a handle. libmpv major
        // versions are ABI incompatible, and playlist entry IDs require 2.3.
        let version = unsafe { (api.mpv_client_api_version)() };
        if version >> 16 != MIN_CLIENT_VERSION >> 16 || version < MIN_CLIENT_VERSION {
            return Err(crate::trf!(
                "playback.mpv-api-incompatible",
                major = version >> 16,
                minor = version & 0xffff,
            ));
        }
        let handle = NonNull::new(unsafe { (api.mpv_create)() })
            .ok_or(crate::tr!("playback.mpv-init-failed"))?;
        let mpv = Self {
            api,
            handle,
            equalizer: RefCell::new(None),
            loudness: Cell::new(None),
            gapless_hook: Cell::new(false),
            staged_audio: RefCell::new(None),
        };
        let defaults = [
            (c"config", c"no"),
            (c"vid", c"no"),
            (c"idle", c"yes"),
            (c"network-timeout", c"15"),
            (c"audio-fallback-to-null", c"no"),
        ];
        let set_option = |name: &CStr, value: &CStr| {
            // The handle is created but not initialized, and arguments live for the call.
            unsafe { (mpv.api.mpv_set_option_string)(mpv.raw(), name.as_ptr(), value.as_ptr()) }
        };
        for (name, value) in defaults.into_iter().chain(options.iter().copied()) {
            mpv.check(set_option(name, value))?;
        }
        // Audio-only distributions can compile out scripting or Lua's ytdl hook.
        // Disable each feature when present and accept its absence in that build.
        for name in [c"load-scripts", c"ytdl"] {
            let result = set_option(name, c"no");
            if result != ERROR_OPTION_NOT_FOUND {
                mpv.check(result)?;
            }
        }
        // The handle remains live until Drop, including when initialize fails.
        mpv.check(unsafe { (mpv.api.mpv_initialize)(mpv.raw()) })?;
        Ok(mpv)
    }

    pub(super) fn load_with_headers(
        &self,
        input: &str,
        position: f64,
        headers: &[(String, String)],
    ) -> Result<i64, String> {
        self.command(&["stop"])?;
        self.set(c"pause", "no")?;
        self.enqueue_with_headers(input, position, headers)
    }

    pub(super) fn retain_staged_audio(&self, lease: Option<Arc<AudioStaging>>) {
        debug_assert!(!self.has_staged_audio());
        self.staged_audio.replace(lease);
    }

    pub(super) fn has_staged_audio(&self) -> bool {
        self.staged_audio.borrow().is_some()
    }

    pub(super) fn staged_audio_ended(&self) {
        self.staged_audio.take();
    }

    pub(super) fn enqueue(&self, input: &str, position: f64) -> Result<i64, String> {
        self.enqueue_with_headers(input, position, &[])
    }

    pub(super) fn load_relay(
        &self,
        relay: &Relay,
        position: f64,
        paused: bool,
    ) -> Result<i64, String> {
        const STREAM: &str = "protocol_whitelist=[http,tcp]";
        const DEMUXER: &str = "format_whitelist=[aac,aiff,ape,asf,caf,flac,matroska,mov,mp3,ogg,tta,wav,wv],protocol_whitelist=[http,tcp]";
        let options = format!(
            "start={position:.3},autoload-files=no,access-references=no,http-proxy=none,demuxer=lavf,stream-lavf-o=%{}%{STREAM},demuxer-lavf-o=%{}%{DEMUXER}",
            STREAM.len(),
            DEMUXER.len()
        );
        self.command(&["stop"])?;
        self.set_option(c"pause", if paused { c"yes" } else { c"no" })?;
        self.enqueue_options(&format!("ffmpeg://{}", relay.input()), Some(&options))
    }

    pub(super) fn append_audio(&self, input: &str) -> Result<i64, String> {
        if !self.gapless_hook.get() {
            self.check(unsafe {
                (self.api.mpv_hook_add)(self.raw(), 0, c"on_before_start_file".as_ptr(), 0)
            })?;
            self.gapless_hook.set(true);
        }
        let _ = self.set_option(c"prefetch-playlist", c"yes");
        let result = self.append_audio_id(input);
        if result.is_err() {
            self.end_gapless_prefetch();
        }
        result
    }

    fn append_audio_id(&self, input: &str) -> Result<i64, String> {
        self.command(&["loadfile", input, "append"])?;
        let last = self
            .integer(c"playlist/count")?
            .checked_sub(1)
            .filter(|index| *index >= 0)
            .ok_or("libmpv не подтвердил следующий трек.")?;
        self.playlist_id(last)
    }

    pub(super) fn end_gapless_prefetch(&self) {
        let _ = self.set_option(c"prefetch-playlist", c"no");
    }

    pub(super) fn remove_audio(&self, id: i64) -> Result<(), String> {
        let count = self.integer(c"playlist/count")?;
        for index in 0..count {
            if self.playlist_id(index)? == id {
                return self.command(&["playlist-remove", &index.to_string()]);
            }
        }
        Ok(())
    }

    fn playlist_id(&self, index: i64) -> Result<i64, String> {
        let property = CString::new(format!("playlist/{index}/id"))
            .map_err(|_| crate::tr!("playback.invalid-queue-position"))?;
        self.integer(&property)
    }

    pub(super) fn current_playlist_id(&self) -> Option<i64> {
        let index = self
            .integer(c"playlist-current-pos")
            .ok()
            .filter(|index| *index >= 0)?;
        self.playlist_id(index).ok()
    }

    pub(super) fn continue_start(&self, hook: u64) -> Result<(), String> {
        self.check(unsafe { (self.api.mpv_hook_continue)(self.raw(), hook) })
    }

    pub(super) fn enqueue_with_headers(
        &self,
        input: &str,
        position: f64,
        headers: &[(String, String)],
    ) -> Result<i64, String> {
        let options = file_options(position, headers)?;
        self.enqueue_options(input, options.as_deref())
    }

    fn enqueue_options(&self, input: &str, options: Option<&str>) -> Result<i64, String> {
        // Appending to an empty, idle mpv playlist gives us the entry ID before
        // a fast decoder error or a later replacement can change the entry.
        if let Some(options) = options {
            self.command(&["loadfile", input, "append", "-1", options])?;
        } else {
            self.command(&["loadfile", input, "append"])?;
        }
        let id = self.integer(c"playlist/0/id")?;
        self.command(&["playlist-play-index", "0"])?;
        Ok(id)
    }

    pub(super) fn command(&self, argv: &[&str]) -> Result<(), String> {
        self.command_with(argv, |arguments| unsafe {
            (self.api.mpv_command)(self.raw(), arguments)
        })
    }

    fn command_with(
        &self,
        argv: &[&str],
        call: impl FnOnce(*const *const c_char) -> c_int,
    ) -> Result<(), String> {
        let strings: Vec<_> = argv
            .iter()
            .map(|arg| CString::new(*arg))
            .collect::<Result<_, _>>()
            .map_err(|_| crate::tr!("playback.invalid-parameter-character"))?;
        let arguments: Vec<_> = strings
            .iter()
            .map(|arg| arg.as_ptr())
            .chain([ptr::null()])
            .collect();
        self.check(call(arguments.as_ptr()))
    }

    pub(super) fn set(&self, name: &CStr, value: &str) -> Result<(), String> {
        let value = CString::new(value).map_err(|_| crate::tr!("playback.invalid-parameter"))?;
        self.set_option(name, &value)
    }

    pub(super) fn set_option(&self, name: &CStr, value: &CStr) -> Result<(), String> {
        // Both strings stay valid until libmpv finishes the operation.
        self.check(unsafe {
            (self.api.mpv_set_property_string)(self.raw(), name.as_ptr(), value.as_ptr())
        })
    }

    pub(super) fn set_blend_gain(&self, amplitude: f64) -> Result<(), String> {
        if amplitude <= 0. {
            return self.set_option(c"mute", c"yes");
        }
        let gain = (20. * amplitude.min(1.).log10()).max(-96.);
        self.set(c"volume-gain", &format!("{gain:.2}"))?;
        self.set_option(c"mute", c"no")
    }
}

fn file_options(position: f64, headers: &[(String, String)]) -> Result<Option<String>, String> {
    let mut options = Vec::new();
    if position > 0. {
        options.push(format!("start={position:.3}"));
    }
    if !headers.is_empty() {
        let mut fields = String::new();
        for (name, value) in headers {
            if !valid_header_name(name)
                || value
                    .bytes()
                    .any(|byte| byte < 0x20 || byte == 0x7f || byte == b',')
            {
                return Err(crate::tr!("playback.invalid-http-header").into());
            }
            if !fields.is_empty() {
                fields.push(',');
            }
            fields.push_str(name);
            fields.push_str(": ");
            fields.push_str(value);
        }
        options.push(format!("http-header-fields={fields}"));
    }
    Ok((!options.is_empty()).then(|| options.join(",")))
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

impl Mpv {
    pub(super) fn integer(&self, name: &CStr) -> Result<i64, String> {
        let mut output = 0_i64;
        // FORMAT_INT64 requires writable i64 storage for the duration of the call.
        let result = unsafe {
            (self.api.mpv_get_property)(
                self.raw(),
                name.as_ptr(),
                FORMAT_INT64,
                ptr::from_mut(&mut output).cast(),
            )
        };
        self.check(result).map(|()| output)
    }

    pub(super) fn flag(&self, name: &CStr) -> Option<bool> {
        let mut output = 0_i32;
        // FORMAT_FLAG requires writable C int storage for the duration of the call.
        let result = unsafe {
            (self.api.mpv_get_property)(
                self.raw(),
                name.as_ptr(),
                FORMAT_FLAG,
                ptr::from_mut(&mut output).cast(),
            )
        };
        (result >= 0).then_some(output != 0)
    }

    pub(super) fn double(&self, name: &CStr) -> Option<f64> {
        let mut output = 0_f64;
        // FORMAT_DOUBLE requires writable f64 storage for the duration of the call.
        let result = unsafe {
            (self.api.mpv_get_property)(
                self.raw(),
                name.as_ptr(),
                FORMAT_DOUBLE,
                ptr::from_mut(&mut output).cast(),
            )
        };
        (result >= 0 && output.is_finite()).then_some(output)
    }

    pub(super) fn string(&self, name: &CStr) -> Option<String> {
        // A non-null result is a string allocated by libmpv, freed after copying.
        unsafe {
            let result = NonNull::new((self.api.mpv_get_property_string)(
                self.raw(),
                name.as_ptr(),
            ))?;
            let value = CStr::from_ptr(result.as_ptr())
                .to_string_lossy()
                .into_owned();
            (self.api.mpv_free)(result.as_ptr().cast());
            Some(value)
        }
    }

    pub(super) fn audio_quality(&self) -> Option<AudioQuality> {
        let sample_rate = self
            .double(c"audio-params/samplerate")
            .and_then(positive_u32)?;
        self.quality_with_rate(sample_rate)
    }

    pub(super) fn source_quality(&self) -> Option<AudioQuality> {
        let sample_rate = self
            .double(c"current-tracks/audio/demux-samplerate")
            .and_then(positive_u32)
            .unwrap_or_default();
        self.quality_with_rate(sample_rate)
    }

    fn quality_with_rate(&self, sample_rate_hz: u32) -> Option<AudioQuality> {
        let codec = self
            .string(c"current-tracks/audio/codec")
            .or_else(|| self.string(c"audio-codec-name"))?;
        let bitrate_bps = self
            .double(c"audio-bitrate")
            .and_then(positive_u32)
            .or_else(|| {
                self.double(c"current-tracks/audio/demux-bitrate")
                    .and_then(positive_u32)
            });
        Some(AudioQuality::new(codec, bitrate_bps, sample_rate_hz))
    }

    pub(super) fn decoded_signal(&self) -> Option<SignalFormat> {
        self.signal_format(
            c"audio-params/format",
            c"audio-params/samplerate",
            c"audio-params/channel-count",
            c"audio-params/channels",
        )
    }

    pub(super) fn output_signal(&self) -> Option<SignalFormat> {
        self.signal_format(
            c"audio-out-params/format",
            c"audio-out-params/samplerate",
            c"audio-out-params/channel-count",
            c"audio-out-params/channels",
        )
    }

    fn signal_format(
        &self,
        format: &CStr,
        sample_rate: &CStr,
        channels: &CStr,
        channel_layout: &CStr,
    ) -> Option<SignalFormat> {
        Some(SignalFormat {
            sample_format: self.string(format)?,
            sample_rate_hz: self.double(sample_rate).and_then(positive_u32)?,
            channels: self.double(channels).and_then(positive_u32)?,
            channel_layout: self.string(channel_layout),
        })
    }

    pub(super) fn devices(&self) -> Result<Vec<AudioDevice>, String> {
        let count = self.integer(c"audio-device-list/count")?;
        let mut devices = Vec::new();
        for index in 0..count {
            let name = format!("audio-device-list/{index}");
            let name_path =
                CString::new(format!("{name}/name")).map_err(|error| error.to_string())?;
            let Some(id) = self.string(&name_path) else {
                continue;
            };
            if id == DEFAULT_AUDIO_DEVICE {
                devices.push(AudioDevice {
                    id,
                    label: crate::tr!("playback.system-device").into(),
                });
            } else if platform_audio_device(&id) {
                let label_path = CString::new(format!("{name}/description"))
                    .map_err(|error| error.to_string())?;
                let label = self.string(&label_path).unwrap_or_else(|| id.clone());
                devices.push(AudioDevice { id, label });
            }
        }
        Ok(devices)
    }

    pub(super) fn next_event(&self) -> Option<Event> {
        self.wait_event(0.)
    }

    pub(super) fn wait_event(&self, seconds: f64) -> Option<Event> {
        // The next wait invalidates the event and its payload. This method
        // copies payload fields or text without retaining any borrowed pointers.
        let event = unsafe { (self.api.mpv_wait_event)(self.raw(), seconds).as_ref()? };
        Some(match event.id {
            0 => return None, // MPV_EVENT_NONE
            1 => Event::UnexpectedStop,
            2 => Event::DecodeError, // Only the offline verifier subscribes to MPV_EVENT_LOG_MESSAGE.
            3 if event.reply_userdata == VIDEO_POSITION_REQUEST => {
                Event::VideoPosition(self.check(event.error).and_then(|()| {
                    unsafe { event.data.cast::<PropertyEvent>().as_ref() }
                        .and_then(PropertyEvent::double)
                        .ok_or_else(|| "libmpv не подтвердил позицию видео.".into())
                }))
            }
            5 if event.error < 0 => Event::CommandError(self.error(event.error)),
            6 if !event.data.is_null() => Event::Start(unsafe { *event.data.cast::<i64>() }),
            7 if !event.data.is_null() => {
                // MPV_EVENT_END_FILE points to mpv_event_end_file.
                let end = unsafe { &*event.data.cast::<EndFileEvent>() };
                let result = match end.reason {
                    0 => Ok(()),                        // EOF, as opposed to a stop from another file
                    2 | 3 => return Some(Event::Other), // STOP or QUIT
                    4 => Err(self.error(end.error)),
                    _ => Err(crate::tr!("playback.unsupported-source").into()),
                };
                Event::End {
                    id: end.playlist_entry_id,
                    result,
                }
            }
            8 => Event::Loaded,
            18 => Event::AudioChanged,
            20 => Event::Seek,
            21 => Event::Restarted,
            22 if !event.data.is_null() => {
                // MPV_EVENT_PROPERTY_CHANGE points to mpv_event_property.
                let change = unsafe { &*event.data.cast::<PropertyEvent>() };
                property(change)
            }
            24 => Event::Overflow,
            25 => Event::StartHook(unsafe { event.data.cast::<HookEvent>().as_ref()? }.id),
            _ => Event::Other,
        })
    }

    fn raw(&self) -> Handle {
        self.handle.as_ptr()
    }

    fn check(&self, code: c_int) -> Result<(), String> {
        if code < 0 {
            Err(self.error(code))
        } else {
            Ok(())
        }
    }

    fn error(&self, code: c_int) -> String {
        // This is a static error description without the potentially sensitive media URL.
        let text = unsafe { CStr::from_ptr((self.api.mpv_error_string)(code)) }.to_string_lossy();
        format!("libmpv: {text} ({code})")
    }
}

fn positive_u32(value: f64) -> Option<u32> {
    (1.0..=f64::from(u32::MAX))
        .contains(&value)
        .then(|| value.round() as u32)
}

fn platform_audio_device(id: &str) -> bool {
    #[cfg(windows)]
    const DRIVERS: &[&str] = &["wasapi/"];
    #[cfg(target_os = "macos")]
    const DRIVERS: &[&str] = &["coreaudio/"];
    #[cfg(all(unix, not(target_os = "macos")))]
    const DRIVERS: &[&str] = &["pipewire/", "pulse/", "alsa/", "jack/"];
    DRIVERS.iter().any(|driver| id.starts_with(driver))
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // Destroy the uniquely owned handle and its workers before unloading the library.
        unsafe { (self.api.mpv_terminate_destroy)(self.raw()) };
    }
}

fn property(change: &PropertyEvent) -> Event {
    // An observation with MPV_FORMAT_NONE or an unavailable property has no data.
    let flag = || {
        change.format == FORMAT_FLAG
            && !change.data.is_null()
            && unsafe { *change.data.cast::<c_int>() != 0 }
    };
    // libmpv guarantees a NUL-terminated name for property observations.
    match unsafe { CStr::from_ptr(change.name) }.to_bytes() {
        b"pause" => Event::Paused(flag()),
        b"paused-for-cache" => Event::Buffering(flag()),
        b"time-pos" => change.double().map_or(Event::Other, Event::Position),
        b"duration" => Event::Duration(change.double()),
        b"seekable" => Event::Seekable(flag()),
        b"video-out-params/aspect" => Event::VideoAspect(change.double()),
        b"hwdec-current" => Event::HardwareChanged,
        b"eof-reached" => Event::Eof(flag()),
        b"volume" => change.double().map_or(Event::Other, Event::Volume),
        b"audio-device-list" => Event::Devices,
        b"audio-device" => Event::Device,
        b"audio-params" | b"audio-out-params" => Event::AudioChanged,
        _ => Event::Other,
    }
}

impl PropertyEvent {
    fn double(&self) -> Option<f64> {
        (self.format == FORMAT_DOUBLE && !self.data.is_null())
            .then(|| unsafe { *self.data.cast::<f64>() })
            .filter(|value| value.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_file_options_combine_position_and_headers() {
        assert_eq!(file_options(0.0, &[]).unwrap(), None);
        assert_eq!(
            file_options(1.5, &[]).unwrap().as_deref(),
            Some("start=1.500")
        );
        assert_eq!(
            file_options(
                0.0,
                &[(
                    "Authorization".into(),
                    "MediaBrowser Token=\"fixture-token\"".into(),
                )]
            )
            .unwrap()
            .as_deref(),
            Some("http-header-fields=Authorization: MediaBrowser Token=\"fixture-token\"")
        );
        assert_eq!(
            file_options(2.0, &[("Authorization".into(), "Bearer token".into())])
                .unwrap()
                .as_deref(),
            Some("start=2.000,http-header-fields=Authorization: Bearer token")
        );
    }

    #[test]
    fn unsafe_header_names_and_values_are_rejected() {
        for (name, value) in [
            ("Bad Name", "value"),
            ("X-Header", "a,b"),
            ("X-Header", "line\r\nInjected"),
            ("", "value"),
        ] {
            assert!(
                file_options(0.0, &[(name.into(), value.into())]).is_err(),
                "{name}: {value}"
            );
        }
    }
}
