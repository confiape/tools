//! GStreamer, if it is installed. It is looked for when it is needed, so the
//! program does not depend on it. The names and types are the ones of its C interface.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use super::{BT601, BT709, BT2020, Color, Picture, Sound, damaged, wait, without};
use crate::error::{Error, Result};
use crate::files::{Input, Job};

type Object = *mut c_void;

macro_rules! library {
    ($($name:ident: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        struct Library { $($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)* }

        impl Library {
            fn load() -> Option<Self> {
                // SAFETY: the libraries stay open, and each name has the type of its documentation.
                unsafe {
                    for file in [c"libgstreamer-1.0.so.0", c"libgstapp-1.0.so.0"] {
                        if libc::dlopen(file.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL).is_null() {
                            return None;
                        }
                    }
                    Some(Self { $($name: {
                        let found = libc::dlsym(libc::RTLD_DEFAULT, concat!(stringify!($name), "\0").as_ptr().cast());
                        if found.is_null() {
                            return None;
                        }
                        std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($argument),*) $(-> $result)?>(found)
                    },)* })
                }
            }
        }
    };
}

library! {
    gst_init_check: fn(*mut c_int, *mut c_void, *mut *mut GError) -> c_int;
    gst_parse_launch: fn(*const c_char, *mut *mut GError) -> Object;
    gst_bin_get_by_name: fn(Object, *const c_char) -> Object;
    gst_util_set_object_arg: fn(Object, *const c_char, *const c_char);
    gst_element_set_state: fn(Object, c_int) -> c_int;
    gst_element_get_bus: fn(Object) -> Object;
    gst_element_seek_simple: fn(Object, c_int, c_int, i64) -> c_int;
    gst_element_query_duration: fn(Object, c_int, *mut i64) -> c_int;
    gst_bus_timed_pop_filtered: fn(Object, u64, c_int) -> *mut Message;
    gst_message_parse_error: fn(*mut Message, *mut *mut GError, *mut *mut c_char);
    gst_app_sink_try_pull_preroll: fn(Object, u64) -> Object;
    gst_app_sink_try_pull_sample: fn(Object, u64) -> Object;
    gst_app_sink_is_eos: fn(Object) -> c_int;
    gst_sample_get_buffer: fn(Object) -> *mut Buffer;
    gst_sample_get_caps: fn(Object) -> Object;
    gst_sample_get_segment: fn(Object) -> *const c_void;
    gst_segment_to_stream_time: fn(*const c_void, c_int, u64) -> u64;
    gst_caps_get_structure: fn(Object, u32) -> Object;
    gst_structure_get_int: fn(Object, *const c_char, *mut c_int) -> c_int;
    gst_structure_get_string: fn(Object, *const c_char) -> *const c_char;
    gst_buffer_map: fn(*mut Buffer, *mut Map, c_int) -> c_int;
    gst_buffer_unmap: fn(*mut Buffer, *mut Map);
    gst_mini_object_unref: fn(*mut c_void);
    gst_object_unref: fn(Object);
    g_error_free: fn(*mut GError);
    g_free: fn(*mut c_void);
}

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

/// The common start of messages, buffers and samples.
#[repr(C)]
struct MiniObject {
    kind: usize,
    counts: [c_int; 2],
    flags: u32,
    functions: [*const c_void; 3],
    private: u32,
    data: *const c_void,
}

#[repr(C)]
struct Message {
    object: MiniObject,
    kind: c_int,
}

#[repr(C)]
struct Buffer {
    object: MiniObject,
    pool: *const c_void,
    time: u64,
}

#[repr(C)]
struct Map {
    memory: *const c_void,
    flags: c_int,
    data: *const u8,
    size: usize,
    most: usize,
    reserved: [*const c_void; 8],
}

const STATE_NULL: c_int = 1;
const STATE_PAUSED: c_int = 3;
const STATE_PLAYING: c_int = 4;
const FORMAT_TIME: c_int = 3;
/// The seek empties what was read, and goes to the key picture before the place.
const SEEK_BEFORE_KEY: c_int = 1 | 4 | 32;
const MESSAGE_ERROR: c_int = 2;
const UNKNOWN: u64 = u64::MAX;
const TICK: u64 = 100_000_000;
const SECOND: f64 = 1e9;

fn library() -> Result<&'static Library> {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    let library = LIBRARY.get_or_init(|| {
        let library = Library::load()?;
        // SAFETY: it accepts that there are no arguments and that nobody wants the error.
        (unsafe { (library.gst_init_check)(null_mut(), null_mut(), null_mut()) } != 0).then_some(library)
    });
    library.as_ref().ok_or_else(|| missing("GStreamer, que lee los videos y el audio,"))
}

fn missing(what: &str) -> Error {
    Error::new(format!("Falta {what} en este sistema. En Debian y Ubuntu se instala con: sudo apt install gstreamer1.0-plugins-good gstreamer1.0-libav"))
}

/// Reads one kind of content of a file.
struct Reader {
    library: &'static Library,
    pipeline: Object,
    sink: Object,
    bus: Object,
    input: Input,
    what: &'static str,
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: these are the references that this has, or null.
        unsafe {
            if !self.pipeline.is_null() {
                (self.library.gst_element_set_state)(self.pipeline, STATE_NULL);
            }
            for object in [self.bus, self.sink, self.pipeline] {
                if !object.is_null() {
                    (self.library.gst_object_unref)(object);
                }
            }
        }
    }
}

/// Reference to a sample, which has the content and what it is.
struct Sample<'a>(&'a Reader, Object);

impl Drop for Sample<'_> {
    fn drop(&mut self) {
        // SAFETY: it is not null, and this is its only reference here.
        unsafe { (self.0.library.gst_mini_object_unref)(self.1) }
    }
}

impl Reader {
    fn new(input: &Input, job: &Job, what: &'static str, content: &str, start: f64) -> Result<Self> {
        let library = library()?;
        let path = input.path().ok_or_else(|| damaged(input))?;
        let path = std::path::absolute(&path).ok().and_then(|path| CString::new(path.into_os_string().into_encoded_bytes()).ok()).ok_or_else(|| damaged(input))?;
        // The decoders of the graphics card take much more memory, and some fail.
        let line = format!("filesrc name=source ! decodebin force-sw-decoders=true expose-all-streams=false caps={content}");
        let mut reader = Self { library, pipeline: null_mut(), sink: null_mut(), bus: null_mut(), input: input.clone(), what };
        let line = CString::new(line).expect("it has no zeros");
        // SAFETY: every text ends in zero and lives during its call, and the objects live while the reader does.
        unsafe {
            let mut error = null_mut();
            reader.pipeline = (library.gst_parse_launch)(line.as_ptr(), &mut error);
            if !error.is_null() {
                let text = CStr::from_ptr((*error).message).to_string_lossy().into_owned();
                (library.g_error_free)(error);
                eprintln!("gstreamer: {text}");
                return Err(missing("una parte de GStreamer"));
            }
            if reader.pipeline.is_null() {
                return Err(missing("una parte de GStreamer"));
            }
            reader.sink = (library.gst_bin_get_by_name)(reader.pipeline, c"sink".as_ptr());
            reader.bus = (library.gst_element_get_bus)(reader.pipeline);
            let source = (library.gst_bin_get_by_name)(reader.pipeline, c"source".as_ptr());
            // The path is a value of its own, so it cannot change the line above.
            let quoted = quote(&path);
            (library.gst_util_set_object_arg)(source, c"location".as_ptr(), quoted.as_ptr());
            (library.gst_object_unref)(source);
            (library.gst_element_set_state)(reader.pipeline, STATE_PAUSED);
            wait(job, || {
                let sample = (library.gst_app_sink_try_pull_preroll)(reader.sink, TICK);
                if !sample.is_null() {
                    (library.gst_mini_object_unref)(sample);
                    return Ok(Some(()));
                }
                reader.check()?;
                if (library.gst_app_sink_is_eos)(reader.sink) != 0 { Err(without(what, input)) } else { Ok(None) }
            })?;
            // Some files cannot be searched. Those are read from the start.
            if start > 0.0 && (library.gst_element_seek_simple)(reader.pipeline, FORMAT_TIME, SEEK_BEFORE_KEY, (start * SECOND) as i64) == 0 {
                eprintln!("gstreamer: it cannot seek");
            }
            (library.gst_element_set_state)(reader.pipeline, STATE_PLAYING);
        }
        Ok(reader)
    }

    /// Fails if the pipeline did.
    fn check(&self) -> Result<()> {
        const STREAM_UNKNOWN: c_int = 4;
        const STREAM_NO_CODEC: c_int = 6;
        const CORE_MISSING_PLUGIN: c_int = 12;
        // SAFETY: the bus lives with the reader, and what it gives is freed here.
        unsafe {
            let message = (self.library.gst_bus_timed_pop_filtered)(self.bus, 0, MESSAGE_ERROR);
            if message.is_null() {
                return Ok(());
            }
            let (mut error, mut detail) = (null_mut::<GError>(), null_mut());
            if (*message).kind == MESSAGE_ERROR {
                (self.library.gst_message_parse_error)(message, &mut error, &mut detail);
            }
            (self.library.gst_mini_object_unref)(message.cast());
            if error.is_null() {
                return Err(damaged(&self.input));
            }
            let (code, text) = ((*error).code, CStr::from_ptr((*error).message).to_string_lossy().into_owned());
            let detail_text = if detail.is_null() { String::new() } else { CStr::from_ptr(detail).to_string_lossy().into_owned() };
            (self.library.g_error_free)(error);
            (self.library.g_free)(detail.cast());
            eprintln!("gstreamer: {text} ({detail_text})");
            // It lists every content that nothing could turn into what was asked for.
            let lists = |kind: &str| detail_text.contains(&format!("({kind}/"));
            Err(match (self.what, code) {
                (_, STREAM_UNKNOWN) => damaged(&self.input),
                ("sonido", _) if lists("audio") => missing("el decodificador de este audio"),
                ("video", _) if lists("video") => missing("el decodificador de este video"),
                _ if lists("audio") || lists("video") || lists("image") => without(self.what, &self.input),
                (_, CORE_MISSING_PLUGIN | STREAM_NO_CODEC) => missing("el lector de este formato"),
                _ => damaged(&self.input),
            })
        }
    }

    fn next(&self, job: &Job) -> Result<Option<Sample<'_>>> {
        wait(job, || {
            // SAFETY: the sink lives with the reader.
            let sample = unsafe { (self.library.gst_app_sink_try_pull_sample)(self.sink, TICK) };
            if !sample.is_null() {
                return Ok(Some(Some(Sample(self, sample))));
            }
            self.check()?;
            // SAFETY: as before.
            Ok((unsafe { (self.library.gst_app_sink_is_eos)(self.sink) } != 0).then_some(None))
        })
    }

    fn duration(&self) -> Option<f64> {
        let mut time = 0;
        // SAFETY: the pipeline lives with the reader.
        (unsafe { (self.library.gst_element_query_duration)(self.pipeline, FORMAT_TIME, &mut time) } != 0 && time > 0).then_some(time as f64 / SECOND)
    }
}

/// As a value that GStreamer reads, which has its own escapes.
fn quote(path: &CStr) -> CString {
    let mut quoted = vec![b'"'];
    for &byte in path.to_bytes() {
        if matches!(byte, b'"' | b'\\') || !(0x20..0x80).contains(&byte) {
            quoted.extend(format!("\\{byte:03o}").bytes());
        } else {
            quoted.push(byte);
        }
    }
    quoted.push(b'"');
    CString::new(quoted).expect("the path has no zeros")
}

impl Sample<'_> {
    fn number(&self, name: &CStr) -> usize {
        let mut value = 0;
        // SAFETY: the structure belongs to the sample.
        unsafe { (self.0.library.gst_structure_get_int)(self.structure(), name.as_ptr(), &mut value) };
        value.try_into().unwrap_or(0)
    }

    fn text(&self, name: &CStr) -> String {
        // SAFETY: the text belongs to the structure, and is copied before anything else.
        unsafe {
            let text = (self.0.library.gst_structure_get_string)(self.structure(), name.as_ptr());
            if text.is_null() { String::new() } else { CStr::from_ptr(text).to_string_lossy().into_owned() }
        }
    }

    fn structure(&self) -> Object {
        // SAFETY: a sample of a sink with formats always has one.
        unsafe { (self.0.library.gst_caps_get_structure)((self.0.library.gst_sample_get_caps)(self.1), 0) }
    }

    /// Time in seconds from the start of the file, and the content.
    fn content(&self) -> Option<(f64, Vec<u8>)> {
        let library = self.0.library;
        // SAFETY: the buffer belongs to the sample, and it is only read while it is mapped.
        unsafe {
            let buffer = (library.gst_sample_get_buffer)(self.1);
            if buffer.is_null() {
                return None;
            }
            let mut map = Map { memory: null(), flags: 0, data: null(), size: 0, most: 0, reserved: [null(); 8] };
            if (library.gst_buffer_map)(buffer, &mut map, 1) == 0 {
                return None;
            }
            let data = if map.size == 0 { Vec::new() } else { std::slice::from_raw_parts(map.data, map.size).to_vec() };
            (library.gst_buffer_unmap)(buffer, &mut map);
            let time = (library.gst_segment_to_stream_time)((library.gst_sample_get_segment)(self.1), FORMAT_TIME, (*buffer).time);
            Some((if time == UNKNOWN { 0.0 } else { time as f64 / SECOND }, data))
        }
    }
}

pub struct Pictures(Reader);

impl Pictures {
    /// From the key picture before `start`, in seconds.
    pub fn open(input: &Input, start: f64, job: &Job) -> Result<Self> {
        let content = "video/x-raw(ANY) ! videoconvert ! appsink name=sink sync=false max-buffers=2 enable-last-sample=false caps=video/x-raw,format=(string){I420,NV12}";
        Reader::new(input, job, "video", content, start).map(Self)
    }

    pub fn duration(&self) -> Option<f64> {
        self.0.duration()
    }

    pub fn next(&mut self, job: &Job) -> Result<Option<Picture>> {
        let Some(sample) = self.0.next(job)? else { return Ok(None) };
        let (width, height) = (sample.number(c"width"), sample.number(c"height"));
        let Some((time, data)) = sample.content() else { return Err(damaged(&self.0.input)) };
        // The layout that GStreamer documents for each format.
        let stride = width.next_multiple_of(4);
        let rows = height.next_multiple_of(2);
        let planes = if sample.text(c"format") == "NV12" { Picture::half_joined(stride, rows, false) } else { Picture::apart(stride, rows, width.next_multiple_of(2).div_ceil(2).next_multiple_of(4)) };
        Picture::new(time, (width, height), data, planes, color(&sample.text(c"colorimetry"), height)).map(Some)
    }
}

/// From a name such as "bt709", or its four numbers.
fn color(text: &str, height: usize) -> Color {
    let mut parts = text.split(':');
    let range = parts.next().unwrap_or_default();
    match (range, parts.next()) {
        ("bt601", _) => BT601,
        ("bt709", _) => BT709,
        (name, None) if name.starts_with("bt2020") || name.starts_with("bt2100") => BT2020,
        ("sRGB", None) => Color { full: true, ..BT601 },
        (range, matrix) => {
            let known = match matrix {
                Some("3") => BT709,
                Some("4") => BT601,
                Some("6") => BT2020,
                _ => Color::usual(height),
            };
            Color { full: range == "1", ..known }
        }
    }
}

pub struct Sounds(Reader);

impl Sounds {
    pub fn open(input: &Input, job: &Job) -> Result<Self> {
        let content = "audio/x-raw(ANY) ! audioconvert ! appsink name=sink sync=false max-buffers=16 enable-last-sample=false caps=audio/x-raw,format=(string)F32LE,layout=(string)interleaved";
        Reader::new(input, job, "sonido", content, 0.0).map(Self)
    }

    pub fn duration(&self) -> Option<f64> {
        self.0.duration()
    }

    pub fn next(&mut self, job: &Job) -> Result<Option<Sound>> {
        let Some(sample) = self.0.next(job)? else { return Ok(None) };
        let Some((_, data)) = sample.content() else { return Err(damaged(&self.0.input)) };
        let samples = data.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect();
        Ok(Some(Sound { rate: sample.number(c"rate") as u32, channels: sample.number(c"channels") as u16, samples }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_names_of_the_colors() {
        assert_eq!(color("bt709", 100), BT709);
        assert_eq!(color("1:4:0:0", 1080), Color { full: true, ..BT601 });
        assert_eq!(color("2:3:7:1", 100), BT709);
        assert_eq!(color("", 1080), BT709);
        assert_eq!(color("bt2100-pq", 1080), BT2020);
    }

    #[test]
    fn quotes_any_path() {
        assert_eq!(quote(c"/a \"b\"\\ñ"), CString::new("\"/a \\042b\\042\\134\\303\\261\"").unwrap());
    }
}
