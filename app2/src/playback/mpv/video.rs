use std::{
    ffi::{CStr, CString, c_int, c_void},
    ptr::{self, NonNull},
};

use super::{FORMAT_DOUBLE, FORMAT_FLAG, FORMAT_NONE, Mpv, VIDEO_POSITION_REQUEST};
use crate::playback::video::{ChapterInfo, HardwareDecode, TrackInfo, TrackKind};

const API_TYPE: c_int = 1;
const SW_SIZE: c_int = 17;
const SW_FORMAT: c_int = 18;
const SW_STRIDE: c_int = 19;
const SW_POINTER: c_int = 20;
const UPDATE_FRAME: u64 = 1;
const ALIGNMENT: usize = 64;

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}

impl Param {
    fn new<T>(kind: c_int, data: *const T) -> Self {
        Self {
            kind,
            data: data.cast_mut().cast(),
        }
    }

    const END: Self = Self {
        kind: 0,
        data: ptr::null_mut(),
    };
}

type Create = unsafe extern "C" fn(*mut *mut c_void, super::Handle, *mut Param) -> c_int;
type Update = unsafe extern "C" fn(*mut c_void) -> u64;
type Render = unsafe extern "C" fn(*mut c_void, *mut Param) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);

pub(in crate::playback) struct SoftwareVideo<'a> {
    mpv: &'a Mpv,
    context: NonNull<c_void>,
    update: Update,
    render: Render,
    free: Free,
    scratch: Vec<u8>,
}

impl Mpv {
    pub(in crate::playback) fn open_video() -> Result<Self, String> {
        Self::open_video_with(false)
    }

    pub(in crate::playback) fn open_torrserver_video() -> Result<Self, String> {
        Self::open_video_with(true)
    }

    fn open_video_with(network: bool) -> Result<Self, String> {
        let protocols = if network {
            c"format_whitelist=[ass,avi,matroska,microdvd,mov,mpeg,mpegts,mpl2,ogg,sami,srt,stl,subviewer,subviewer1,vplayer,webvtt],protocol_whitelist=[http,tcp]"
        } else {
            c"format_whitelist=[ass,avi,matroska,microdvd,mov,mpeg,mpegts,mpl2,ogg,sami,srt,stl,subviewer,subviewer1,vplayer,webvtt],protocol_whitelist=file"
        };
        let mut options = vec![
            (c"vid", c"auto"),
            (c"vo", c"libmpv"),
            (c"pause", c"yes"),
            (c"keep-open", c"yes"),
            (c"hwdec", c"auto-safe"),
            (c"audio-fallback-to-null", c"yes"),
            (c"autoload-files", c"no"),
            (c"access-references", c"no"),
            (c"network-timeout", c"15"),
            (c"demuxer", c"lavf"),
            (c"demuxer-lavf-o", protocols),
        ];
        if network {
            options.push((c"tls-verify", c"yes"));
            options.push((c"http-proxy", c"none"));
            options.push((c"stream-lavf-o", c"protocol_whitelist=[http,tcp]"));
        }
        let mpv = Self::initialize(&options)?;
        for (name, format) in [
            (c"pause", FORMAT_FLAG),
            (c"time-pos", FORMAT_DOUBLE),
            (c"duration", FORMAT_DOUBLE),
            (c"seekable", FORMAT_FLAG),
            (c"eof-reached", FORMAT_FLAG),
            (c"hwdec-current", FORMAT_NONE),
            (c"video-out-params/aspect", FORMAT_DOUBLE),
        ] {
            mpv.check(unsafe {
                (mpv.api.mpv_observe_property)(mpv.raw(), 0, name.as_ptr(), format)
            })?;
        }
        Ok(mpv)
    }

    pub(in crate::playback) fn video_command(&self, argv: &[&str]) -> Result<(), String> {
        self.command_with(argv, |arguments| unsafe {
            (self.api.mpv_command_async)(self.raw(), 1, arguments)
        })
    }

    pub(in crate::playback) fn request_video_position(&self) -> Result<(), String> {
        self.check(unsafe {
            (self.api.mpv_get_property_async)(
                self.raw(),
                VIDEO_POSITION_REQUEST,
                c"time-pos".as_ptr(),
                FORMAT_DOUBLE,
            )
        })
    }

    pub(in crate::playback) fn video_tracks(&self) -> Vec<TrackInfo> {
        let count = self.integer(c"track-list/count").unwrap_or(0);
        let mut tracks = Vec::new();
        for index in 0..count {
            let Some(kind) =
                self.track_property(index, "type")
                    .and_then(|kind| match kind.as_str() {
                        "audio" => Some(TrackKind::Audio),
                        "sub" => Some(TrackKind::Subtitle),
                        _ => None,
                    })
            else {
                continue;
            };
            if self.track_flag(index, "albumart").unwrap_or(false) {
                continue;
            }
            let Some(id) = self.track_integer(index, "id") else {
                continue;
            };
            tracks.push(TrackInfo {
                id,
                kind,
                title: self.track_property(index, "title"),
                lang: self.track_property(index, "lang"),
                codec: self.track_property(index, "codec"),
                selected: self.track_flag(index, "selected").unwrap_or(false),
                external: self.track_flag(index, "external").unwrap_or(false),
                default: self.track_flag(index, "default").unwrap_or(false),
            });
        }
        tracks
    }

    pub(in crate::playback) fn video_chapters(&self) -> Vec<ChapterInfo> {
        let count = self.integer(c"chapter-list/count").unwrap_or(0);
        (0..count)
            .filter_map(|index| {
                let name = CString::new(format!("chapter-list/{index}/time")).ok()?;
                let time = self.double(&name)?;
                Some(ChapterInfo {
                    index: (index as usize),
                    title: self.chapter_property(index, "title"),
                    position_ms: (time.max(0.) * 1000.).round() as u64,
                })
            })
            .collect()
    }

    pub(in crate::playback) fn hardware_decode(&self) -> HardwareDecode {
        HardwareDecode::report(
            self.string(c"hwdec-current").as_deref(),
            self.string(c"hwdec-interop").as_deref(),
        )
    }

    pub(in crate::playback) fn select_track(
        &self,
        name: &CStr,
        id: Option<i64>,
    ) -> Result<(), String> {
        match id {
            Some(id) => self.set(name, &id.to_string()),
            None => self.set_option(name, c"no"),
        }
    }

    pub(in crate::playback) fn add_subtitle(&self, path: &str) -> Result<(), String> {
        self.command(&["sub-add", path, "select"])
    }

    fn track_property(&self, index: i64, field: &str) -> Option<String> {
        let name = CString::new(format!("track-list/{index}/{field}")).ok()?;
        self.string(&name)
    }

    fn track_integer(&self, index: i64, field: &str) -> Option<i64> {
        let name = CString::new(format!("track-list/{index}/{field}")).ok()?;
        self.integer(&name).ok()
    }

    fn track_flag(&self, index: i64, field: &str) -> Option<bool> {
        let name = CString::new(format!("track-list/{index}/{field}")).ok()?;
        self.flag(&name)
    }

    fn chapter_property(&self, index: i64, field: &str) -> Option<String> {
        let name = CString::new(format!("chapter-list/{index}/{field}")).ok()?;
        self.string(&name)
    }
}

impl<'a> SoftwareVideo<'a> {
    pub(in crate::playback) fn new(mpv: &'a Mpv) -> Result<Self, String> {
        let symbol = |name: &CStr| {
            mpv.api
                ._library
                .symbol(name)
                .ok_or_else(|| format!("В libmpv отсутствует {}.", name.to_string_lossy()))
        };
        let create = unsafe {
            std::mem::transmute::<*mut c_void, Create>(symbol(c"mpv_render_context_create")?)
        };
        let update = unsafe {
            std::mem::transmute::<*mut c_void, Update>(symbol(c"mpv_render_context_update")?)
        };
        let render = unsafe {
            std::mem::transmute::<*mut c_void, Render>(symbol(c"mpv_render_context_render")?)
        };
        let free = unsafe {
            std::mem::transmute::<*mut c_void, Free>(symbol(c"mpv_render_context_free")?)
        };
        let mut context = ptr::null_mut();
        let mut params = [Param::new(API_TYPE, c"sw".as_ptr()), Param::END];
        mpv.check(unsafe { create(&mut context, mpv.raw(), params.as_mut_ptr()) })?;
        Ok(Self {
            mpv,
            context: NonNull::new(context).ok_or("Недоступен вывод видео libmpv.")?,
            update,
            render,
            free,
            scratch: Vec::new(),
        })
    }

    pub(in crate::playback) fn frame(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Option<Vec<u8>>, String> {
        if unsafe { (self.update)(self.context.as_ptr()) } & UPDATE_FRAME == 0 {
            return Ok(None);
        }
        let size = [width as c_int, height as c_int];
        let row_bytes = width as usize * 4;
        let stride = row_bytes.next_multiple_of(ALIGNMENT);
        let len = stride * height as usize;
        self.scratch.resize(len + ALIGNMENT - 1, 0);
        let start = self.scratch.as_ptr().align_offset(ALIGNMENT);
        let scratch = &mut self.scratch[start..start + len];
        let mut params = [
            Param::new(SW_SIZE, size.as_ptr()),
            Param::new(SW_FORMAT, c"bgr0".as_ptr()),
            Param::new(SW_STRIDE, &stride),
            Param::new(SW_POINTER, scratch.as_mut_ptr()),
            Param::END,
        ];
        self.mpv
            .check(unsafe { (self.render)(self.context.as_ptr(), params.as_mut_ptr()) })?;
        let mut pixels = Vec::with_capacity(row_bytes * height as usize);
        for row in scratch.chunks_exact(stride) {
            pixels.extend_from_slice(&row[..row_bytes]);
        }
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(Some(pixels))
    }
}

impl Drop for SoftwareVideo<'_> {
    fn drop(&mut self) {
        unsafe { (self.free)(self.context.as_ptr()) }
    }
}
