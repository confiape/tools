//! MediaExtractor and MediaCodec, by their C interface. The system runs them in
//! its own closed processes, so a damaged file cannot harm this one. They only
//! work in the process of the application, which has what the system calls back.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::ptr::{null, null_mut};

use super::{BT601, BT709, BT2020, Color, Picture, Sound, damaged, wait, without};
use crate::error::{Error, Result};
use crate::files::{Input, Job};

type Object = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct BufferInfo {
    offset: i32,
    size: i32,
    time: i64,
    flags: u32,
}

#[link(name = "mediandk")]
unsafe extern "C" {
    fn AMediaExtractor_new() -> Object;
    fn AMediaExtractor_delete(extractor: Object) -> c_int;
    fn AMediaExtractor_setDataSourceFd(extractor: Object, file: c_int, offset: i64, length: i64) -> c_int;
    fn AMediaExtractor_getTrackCount(extractor: Object) -> usize;
    fn AMediaExtractor_getTrackFormat(extractor: Object, track: usize) -> Object;
    fn AMediaExtractor_selectTrack(extractor: Object, track: usize) -> c_int;
    fn AMediaExtractor_seekTo(extractor: Object, time: i64, mode: c_int) -> c_int;
    fn AMediaExtractor_readSampleData(extractor: Object, to: *mut u8, size: usize) -> isize;
    fn AMediaExtractor_getSampleTime(extractor: Object) -> i64;
    fn AMediaExtractor_advance(extractor: Object) -> bool;
    fn AMediaFormat_delete(format: Object) -> c_int;
    fn AMediaFormat_getString(format: Object, name: *const c_char, out: *mut *const c_char) -> bool;
    fn AMediaFormat_getInt32(format: Object, name: *const c_char, out: *mut i32) -> bool;
    fn AMediaFormat_getInt64(format: Object, name: *const c_char, out: *mut i64) -> bool;
    fn AMediaFormat_setInt32(format: Object, name: *const c_char, value: i32);
    fn AMediaCodec_createCodecByName(name: *const c_char) -> Object;
    fn AMediaCodec_createDecoderByType(kind: *const c_char) -> Object;
    fn AMediaCodec_delete(codec: Object) -> c_int;
    fn AMediaCodec_configure(codec: Object, format: Object, surface: Object, crypto: Object, flags: u32) -> c_int;
    fn AMediaCodec_start(codec: Object) -> c_int;
    fn AMediaCodec_stop(codec: Object) -> c_int;
    fn AMediaCodec_dequeueInputBuffer(codec: Object, wait: i64) -> isize;
    fn AMediaCodec_getInputBuffer(codec: Object, at: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_queueInputBuffer(codec: Object, at: usize, offset: i64, size: usize, time: u64, flags: u32) -> c_int;
    fn AMediaCodec_dequeueOutputBuffer(codec: Object, info: *mut BufferInfo, wait: i64) -> isize;
    fn AMediaCodec_getOutputBuffer(codec: Object, at: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_releaseOutputBuffer(codec: Object, at: usize, render: bool) -> c_int;
    fn AMediaCodec_getOutputFormat(codec: Object) -> Object;
}

const END: u32 = 4;
const TICK: i64 = 20_000;
const SECOND: f64 = 1e6;

struct Format(Object);

impl Drop for Format {
    fn drop(&mut self) {
        // SAFETY: this is its only owner. It accepts null.
        unsafe { AMediaFormat_delete(self.0) };
    }
}

impl Format {
    fn number(&self, name: &CStr) -> Option<i32> {
        let mut value = 0;
        // SAFETY: both live during the call.
        (!self.0.is_null() && unsafe { AMediaFormat_getInt32(self.0, name.as_ptr(), &mut value) }).then_some(value)
    }

    fn size(&self, name: &CStr) -> Option<usize> {
        self.number(name)?.try_into().ok()
    }

    fn kind(&self) -> CString {
        let mut text = null();
        // SAFETY: the text belongs to the format, and is copied at once.
        unsafe {
            if !self.0.is_null() && AMediaFormat_getString(self.0, c"mime".as_ptr(), &mut text) && !text.is_null() { CStr::from_ptr(text).to_owned() } else { CString::default() }
        }
    }

    fn duration(&self) -> Option<f64> {
        let mut time = 0;
        // SAFETY: both live during the call.
        (unsafe { AMediaFormat_getInt64(self.0, c"durationUs".as_ptr(), &mut time) } && time > 0).then_some(time as f64 / SECOND)
    }
}

/// What a picture has. It can differ from what the decoder said before the first
/// one. Only Android 9 or later tells it.
fn format_of(codec: &Codec, at: usize) -> Option<Format> {
    type Get = unsafe extern "C" fn(Object, usize) -> Object;
    static GET: std::sync::OnceLock<Option<Get>> = std::sync::OnceLock::new();
    // SAFETY: the name is that of a function of the NDK with this signature, and the library stays loaded.
    let get = GET.get_or_init(|| unsafe {
        let found = libc::dlsym(libc::RTLD_DEFAULT, c"AMediaCodec_getBufferFormat".as_ptr());
        (!found.is_null()).then(|| std::mem::transmute::<*mut c_void, Get>(found))
    });
    // SAFETY: the codec is alive, and the format gets one owner.
    let format = Format(unsafe { (*get)?(codec.0, at) });
    (!format.0.is_null()).then_some(format)
}

struct Codec(Object);

impl Drop for Codec {
    fn drop(&mut self) {
        // SAFETY: this is its only owner, and it is not null.
        unsafe {
            AMediaCodec_stop(self.0);
            AMediaCodec_delete(self.0);
        }
    }
}

struct Extractor(Object);

impl Drop for Extractor {
    fn drop(&mut self) {
        // SAFETY: this is its only owner.
        unsafe { AMediaExtractor_delete(self.0) };
    }
}

struct Reader {
    codec: Codec,
    extractor: Extractor,
    /// What the decoder gives now.
    format: Format,
    duration: Option<f64>,
    has_sent_all: bool,
    is_over: bool,
    input: Input,
    _file: File,
}

impl Reader {
    fn new(input: &Input, what: &str, kind: &str, start: f64) -> Result<Self> {
        let file = input.open()?;
        let size = file.metadata().map_err(|error| Error::new(error.to_string()))?.len();
        // SAFETY: each object is checked before it is used, and has one owner.
        unsafe {
            let extractor = Extractor(AMediaExtractor_new());
            if extractor.0.is_null() || AMediaExtractor_setDataSourceFd(extractor.0, file.as_raw_fd(), 0, size as i64) != 0 {
                return Err(damaged(input));
            }
            let tracks = (0..AMediaExtractor_getTrackCount(extractor.0)).map(|at| (at, Format(AMediaExtractor_getTrackFormat(extractor.0, at))));
            let mut tracks = tracks.map(|(at, format)| (at, format.kind(), format)).filter(|(_, own, _)| own.to_string_lossy().starts_with(kind));
            let (track, own, format) = tracks.next().ok_or_else(|| without(what, input))?;
            AMediaExtractor_selectTrack(extractor.0, track);
            if start > 0.0 {
                // To the key picture before it.
                AMediaExtractor_seekTo(extractor.0, (start * SECOND) as i64, 0);
            }
            let codec = decoder(&own, &format).ok_or_else(|| Error::new(format!("Este teléfono no puede leer el formato de «{}» ({})", input.name, own.to_string_lossy())))?;
            Ok(Self { codec, extractor, duration: format.duration(), format: Format(null_mut()), has_sent_all: false, is_over: false, input: input.clone(), _file: file })
        }
    }

    /// Gives the decoder something to do, if it has where to put it.
    fn send(&mut self) -> Result<()> {
        while !self.has_sent_all {
            // SAFETY: the buffer is of the codec until it is given back, and has the size that it says.
            unsafe {
                let at = AMediaCodec_dequeueInputBuffer(self.codec.0, 0);
                let Ok(at) = usize::try_from(at) else { return Ok(()) };
                let mut size = 0;
                let buffer = AMediaCodec_getInputBuffer(self.codec.0, at, &mut size);
                let read = if buffer.is_null() { -1 } else { AMediaExtractor_readSampleData(self.extractor.0, buffer, size) };
                let time = AMediaExtractor_getSampleTime(self.extractor.0).max(0) as u64;
                self.has_sent_all = read < 0;
                let result = AMediaCodec_queueInputBuffer(self.codec.0, at, 0, read.max(0) as usize, time, if self.has_sent_all { END } else { 0 });
                if result != 0 {
                    return Err(damaged(&self.input));
                }
                if !self.has_sent_all {
                    AMediaExtractor_advance(self.extractor.0);
                }
            }
        }
        Ok(())
    }

    /// Time in seconds and content of the next piece.
    fn next(&mut self, job: &Job) -> Result<Option<(f64, Vec<u8>)>> {
        const FORMAT_CHANGED: isize = -2;
        const LATER: isize = -1;
        const BUFFERS_CHANGED: isize = -3;
        if self.is_over {
            return Ok(None);
        }
        wait(job, || {
            self.send()?;
            let mut info = BufferInfo::default();
            // SAFETY: the buffer is read before giving it back, and only the part that the codec says.
            unsafe {
                match AMediaCodec_dequeueOutputBuffer(self.codec.0, &mut info, TICK) {
                    FORMAT_CHANGED => self.format = Format(AMediaCodec_getOutputFormat(self.codec.0)),
                    LATER | BUFFERS_CHANGED => {}
                    at if at >= 0 => {
                        let mut size = 0;
                        let buffer = AMediaCodec_getOutputBuffer(self.codec.0, at as usize, &mut size);
                        let (offset, length) = (info.offset.max(0) as usize, info.size.max(0) as usize);
                        // On some versions the size is already the one of the content.
                        let data = if buffer.is_null() || length == 0 { Vec::new() } else { std::slice::from_raw_parts(buffer.add(offset), length.min(size.max(length))).to_vec() };
                        if let Some(format) = format_of(&self.codec, at as usize) {
                            self.format = format;
                        } else if self.format.0.is_null() {
                            self.format = Format(AMediaCodec_getOutputFormat(self.codec.0));
                        }
                        AMediaCodec_releaseOutputBuffer(self.codec.0, at as usize, false);
                        self.is_over = info.flags & END != 0;
                        if !data.is_empty() {
                            return Ok(Some(Some((info.time as f64 / SECOND, data))));
                        }
                        if self.is_over {
                            return Ok(Some(None));
                        }
                    }
                    _ => return Err(damaged(&self.input)),
                }
            }
            Ok(None)
        })
    }
}

/// The ones of Android itself first: the ones of each maker give the pictures in orders of their own.
fn decoder(kind: &CStr, format: &Format) -> Option<Codec> {
    let own: &[&CStr] = match kind.to_bytes() {
        b"video/avc" => &[c"c2.android.avc.decoder"],
        b"video/hevc" => &[c"c2.android.hevc.decoder"],
        b"video/x-vnd.on2.vp9" => &[c"c2.android.vp9.decoder"],
        b"video/x-vnd.on2.vp8" => &[c"c2.android.vp8.decoder"],
        b"video/av01" => &[c"c2.android.av1-dav1d.decoder", c"c2.android.av1.decoder"],
        _ => &[],
    };
    // YUV420Flexible, which in memory is one of the orders of `Pictures::next`.
    const FLEXIBLE: i32 = 0x7F42_0888;
    // SAFETY: the texts and the format live during the calls, and each codec has one owner.
    unsafe {
        if kind.to_bytes().starts_with(b"video/") {
            AMediaFormat_setInt32(format.0, c"color-format".as_ptr(), FLEXIBLE);
        }
        let candidates = own.iter().map(|name| Some(*name)).chain([None]);
        candidates.into_iter().find_map(|name| {
            let codec = match name {
                Some(name) => AMediaCodec_createCodecByName(name.as_ptr()),
                None => AMediaCodec_createDecoderByType(kind.as_ptr()),
            };
            let codec = (!codec.is_null()).then(|| Codec(codec))?;
            (AMediaCodec_configure(codec.0, format.0, null_mut(), null_mut(), 0) == 0 && AMediaCodec_start(codec.0) == 0).then_some(codec)
        })
    }
}

pub struct Pictures(Reader);

impl Pictures {
    /// From the key picture before `start`, in seconds.
    pub fn open(input: &Input, start: f64, _job: &Job) -> Result<Self> {
        Reader::new(input, "video", "video/", start).map(Self)
    }

    pub fn duration(&self) -> Option<f64> {
        self.0.duration
    }

    pub fn next(&mut self, job: &Job) -> Result<Option<Picture>> {
        const PLANAR: i32 = 19;
        const WIDE: i32 = 54;
        let Some((time, data)) = self.0.next(job)? else { return Ok(None) };
        let format = &self.0.format;
        let bad = || damaged(&self.0.input);
        let (full_width, full_height) = (format.size(c"width").ok_or_else(bad)?, format.size(c"height").ok_or_else(bad)?);
        let kind = format.number(c"color-format");
        let unit = if kind == Some(WIDE) { 2 } else { 1 };
        let stride = format.size(c"stride").filter(|&stride| stride > 0).unwrap_or(full_width * unit);
        // Some give the rows of their own memory, and the picture without the ones that are left over.
        let fits = |rows: &usize| *rows > 0 && stride * rows * 3 / 2 <= data.len();
        let rows = format.size(c"slice-height").filter(fits).unwrap_or(full_height);
        let mut planes = match kind {
            Some(PLANAR) => Picture::apart(stride, rows, stride.div_ceil(2)),
            _ => Picture::half_joined(stride, rows, kind == Some(WIDE)),
        };
        // The part with the picture. Its last point is in it.
        let edge = |name: &CStr| format.size(name);
        let (left, top) = (edge(c"crop-left").unwrap_or(0) & !1, edge(c"crop-top").unwrap_or(0) & !1);
        let right = edge(c"crop-right").map_or(full_width, |right| right + 1);
        let bottom = edge(c"crop-bottom").map_or(full_height, |bottom| bottom + 1);
        let size = (right.checked_sub(left).ok_or_else(bad)?, bottom.checked_sub(top).ok_or_else(bad)?);
        for (at, plane) in planes.iter_mut().enumerate() {
            let half = if at == 0 { 1 } else { 2 };
            plane.start += top / half * plane.stride + left / half * plane.step;
        }
        let known = match format.number(c"color-standard") {
            Some(1) => BT709,
            Some(2 | 4) => BT601,
            Some(6) => BT2020,
            _ => Color::usual(size.1),
        };
        let color = Color { full: format.number(c"color-range") == Some(1), ..known };
        Picture::new(time, size, data, planes, color).map(Some)
    }
}

pub struct Sounds(Reader);

impl Sounds {
    pub fn open(input: &Input, _job: &Job) -> Result<Self> {
        Reader::new(input, "sonido", "audio/", 0.0).map(Self)
    }

    pub fn duration(&self) -> Option<f64> {
        self.0.duration
    }

    pub fn next(&mut self, job: &Job) -> Result<Option<Sound>> {
        const FLOAT: i32 = 4;
        let Some((_, data)) = self.0.next(job)? else { return Ok(None) };
        let format = &self.0.format;
        let samples = match format.number(c"pcm-encoding") {
            Some(FLOAT) => data.as_chunks().0.iter().map(|bytes| f32::from_ne_bytes(*bytes)).collect(),
            _ => data.as_chunks().0.iter().map(|bytes| f32::from(i16::from_ne_bytes(*bytes)) / 32768.0).collect(),
        };
        Ok(Some(Sound { rate: format.number(c"sample-rate").unwrap_or(0) as u32, channels: format.number(c"channel-count").unwrap_or(0) as u16, samples }))
    }
}
