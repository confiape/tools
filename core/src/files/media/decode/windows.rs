//! Media Foundation. Its libraries are opened when they are needed: some
//! editions of Windows do not have them, and the window does not use them.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::VT_UI8;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, HRESULT, Interface, PCWSTR, s, w};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

use super::{BT601, BT709, BT2020, Color, Picture, Sound, damaged, without};
use crate::error::{Error, Result};
use crate::files::{Input, Job};

/// In parts of 100 nanoseconds.
const SECOND: f64 = 1e7;

type Failed = windows::core::Error;

/// The functions of the libraries that are not of an object.
struct Library {
    create_attributes: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT,
    create_type: unsafe extern "system" fn(*mut *mut c_void) -> HRESULT,
    create_reader: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT,
}

impl Library {
    fn load() -> Option<Self> {
        // SAFETY: the names are of the system and end in zero, and each function has the type of its documentation.
        // The libraries stay open.
        unsafe {
            let open = |name: PCWSTR| LoadLibraryExW(name.0, std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            let (platform, reader) = (open(w!("mfplat.dll")), open(w!("mfreadwrite.dll")));
            if platform.is_null() || reader.is_null() {
                return None;
            }
            type Any = unsafe extern "system" fn() -> isize;
            let start = std::mem::transmute::<Any, unsafe extern "system" fn(u32, u32) -> HRESULT>(GetProcAddress(platform, s!("MFStartup").0)?);
            let library = Self {
                create_attributes: std::mem::transmute::<Any, unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT>(GetProcAddress(platform, s!("MFCreateAttributes").0)?),
                create_type: std::mem::transmute::<Any, unsafe extern "system" fn(*mut *mut c_void) -> HRESULT>(GetProcAddress(platform, s!("MFCreateMediaType").0)?),
                create_reader: std::mem::transmute::<Any, unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT>(GetProcAddress(reader, s!("MFCreateSourceReaderFromURL").0)?),
            };
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            start(MF_VERSION, MFSTARTUP_LITE).is_ok().then_some(library)
        }
    }

    /// An object that a function makes in its last argument.
    fn make<T: Interface>(action: impl FnOnce(*mut *mut c_void) -> HRESULT) -> windows::core::Result<T> {
        let mut object = std::ptr::null_mut();
        action(&mut object).ok()?;
        if object.is_null() {
            return Err(Failed::from_hresult(MF_E_INVALIDMEDIATYPE));
        }
        // SAFETY: the function gave an object of this type, and its only reference.
        Ok(unsafe { T::from_raw(object) })
    }

    fn new_type(&self) -> windows::core::Result<IMFMediaType> {
        // SAFETY: the place for the object is valid.
        Self::make(|out| unsafe { (self.create_type)(out) })
    }

    fn open(&self, input: &Input) -> windows::core::Result<IMFSourceReader> {
        let path = input.path().and_then(|path| std::path::absolute(path).ok()).unwrap_or_default();
        // Media Foundation does not take the paths that start like this.
        let text = path.as_os_str().encode_wide().collect::<Vec<u16>>();
        let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
        let text: Vec<u16> = text.strip_prefix(&prefix[..]).unwrap_or(&text).iter().copied().chain([0]).collect();
        // SAFETY: the text ends in zero, and it and the attributes live during the call.
        unsafe {
            let attributes: IMFAttributes = Self::make(|out| (self.create_attributes)(out, 1))?;
            // The graphics card gives the pictures in its own memory.
            attributes.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1)?;
            Self::make(|out| (self.create_reader)(PCWSTR(text.as_ptr()), attributes.as_raw(), out))
        }
    }
}

struct Reader {
    reader: IMFSourceReader,
    stream: u32,
    input: Input,
    /// What the decoder gives now.
    format: IMFMediaType,
    duration: Option<f64>,
}

impl Reader {
    /// `formats` are the ones that can be read, the best one first.
    fn new(input: &Input, what: &str, stream: MF_SOURCE_READER_CONSTANTS, major: &GUID, formats: &[GUID], start: f64) -> Result<Self> {
        let library = Library::load().ok_or_else(|| Error::new("A este Windows le falta Media Foundation, que lee los videos y el audio. En las ediciones N se instala en Configuración → Aplicaciones → Características opcionales → Media Feature Pack."))?;
        let reader = library.open(input).map_err(|error| {
            eprintln!("media foundation: {error}");
            damaged(input)
        })?;
        let stream = stream.0 as u32;
        // SAFETY: calls to objects that live here, with pointers to values that live during each call.
        unsafe {
            let native = reader.GetNativeMediaType(stream, 0).map_err(|_| without(what, input))?;
            let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            let choose = |format: &GUID| -> windows::core::Result<()> {
                let wanted = library.new_type()?;
                wanted.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
                wanted.SetGUID(&MF_MT_SUBTYPE, format)?;
                reader.SetCurrentMediaType(stream, None, &wanted)
            };
            let mut last = None;
            if !formats.iter().any(|format| choose(format).inspect_err(|error| last = Some(error.clone())).is_ok()) {
                eprintln!("media foundation: {last:?}");
                return Err(no_decoder(&native, input));
            }
            reader.SetStreamSelection(stream, true).map_err(|_| damaged(input))?;
            if start > 0.0 {
                // To the key picture before it. Some files cannot be searched, and are read from the start.
                let _ = reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((start * SECOND) as i64));
            }
            let duration = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|value| {
                let value = &value.Anonymous.Anonymous;
                (value.vt == VT_UI8).then(|| value.Anonymous.uhVal)
            });
            let format = reader.GetCurrentMediaType(stream).map_err(|_| damaged(input))?;
            Ok(Self { reader, stream, input: input.clone(), format, duration: duration.filter(|&time| time > 0).map(|time| time as f64 / SECOND) })
        }
    }

    /// Time in seconds and content of the next piece.
    fn next(&mut self, job: &Job) -> Result<Option<(f64, Vec<u8>)>> {
        loop {
            job.check()?;
            let (mut flags, mut time, mut sample) = (0, 0, None);
            // SAFETY: the pointers are to values that live during the calls, and the content is only read while it is locked.
            unsafe {
                let result = self.reader.ReadSample(self.stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample));
                if let Err(error) = result {
                    eprintln!("media foundation: {error}");
                    return Err(damaged(&self.input));
                }
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(damaged(&self.input));
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    self.format = self.reader.GetCurrentMediaType(self.stream).map_err(|_| damaged(&self.input))?;
                }
                if let Some(sample) = sample {
                    let copy = || -> windows::core::Result<Vec<u8>> {
                        let buffer = sample.ConvertToContiguousBuffer()?;
                        let (mut data, mut size) = (std::ptr::null_mut(), 0);
                        buffer.Lock(&mut data, None, Some(&mut size))?;
                        let content = if data.is_null() { Vec::new() } else { std::slice::from_raw_parts(data, size as usize).to_vec() };
                        buffer.Unlock()?;
                        Ok(content)
                    };
                    return Ok(Some((time as f64 / SECOND, copy().map_err(|_| damaged(&self.input))?)));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Ok(None);
                }
            }
        }
    }

    fn number(&self, name: &GUID) -> Option<u32> {
        // SAFETY: the format lives here.
        unsafe { self.format.GetUINT32(name) }.ok()
    }
}

/// Windows does not have all of them, and offers the rest in its store.
fn no_decoder(native: &IMFMediaType, input: &Input) -> Error {
    // SAFETY: the type lives during the call.
    let kind = unsafe { native.GetGUID(&MF_MT_SUBTYPE) }.unwrap_or_default();
    let letters: String = kind.data1.to_le_bytes().iter().map(|&byte| char::from(byte)).filter(char::is_ascii_alphanumeric).collect();
    let extension = match letters.to_ascii_uppercase().as_str() {
        "HEVC" | "HVC1" | "HEV1" | "HEVS" => "Extensiones de vídeo HEVC",
        "AV01" => "AV1 Video Extension",
        "VP80" | "VP90" => "Extensiones de vídeo VP9",
        _ => return Error::new(format!("Windows no puede leer el formato de «{}»{}", input.name, if letters.len() == 4 { format!(" ({letters})") } else { String::new() })),
    };
    Error::new(format!("Windows no tiene el decodificador de «{}» ({letters}). Se instala desde Microsoft Store: «{extension}».", input.name))
}

pub struct Pictures(Reader);

impl Pictures {
    /// From the key picture before `start`, in seconds.
    pub fn open(input: &Input, start: f64, _job: &Job) -> Result<Self> {
        Reader::new(input, "video", MF_SOURCE_READER_FIRST_VIDEO_STREAM, &MFMediaType_Video, &[MFVideoFormat_NV12, MFVideoFormat_P010], start).map(Self)
    }

    pub fn duration(&self) -> Option<f64> {
        self.0.duration
    }

    pub fn next(&mut self, job: &Job) -> Result<Option<Picture>> {
        let Some((time, data)) = self.0.next(job)? else { return Ok(None) };
        let format = &self.0.format;
        // SAFETY: the format lives here, and the area is of the size that is told.
        let (size, kind, area) = unsafe {
            let mut area = MFVideoArea::default();
            let bytes = std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), size_of::<MFVideoArea>());
            let has_area = format.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None).is_ok();
            (format.GetUINT64(&MF_MT_FRAME_SIZE), format.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default(), has_area.then_some(area))
        };
        let size = size.map_err(|_| damaged(&self.0.input))?;
        let (full_width, full_height) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
        let is_wide = kind == MFVideoFormat_P010;
        // Once joined in one buffer, the rows have no more than their width, unless it says another one.
        let least = full_width * if is_wide { 2 } else { 1 };
        let told = self.0.number(&MF_MT_DEFAULT_STRIDE).map(|stride| stride as i32).and_then(|stride| usize::try_from(stride).ok());
        let stride = told.filter(|&stride| stride >= least && stride.saturating_mul(full_height) / 2 * 3 <= data.len()).unwrap_or(least);
        let mut planes = Picture::half_joined(stride, full_height, is_wide);
        let mut shown = (full_width, full_height);
        if let Some(area) = area
            && area.Area.cx > 0
            && area.Area.cy > 0
        {
            let (left, top) = ((area.OffsetX.value.max(0) as usize) & !1, (area.OffsetY.value.max(0) as usize) & !1);
            for (at, plane) in planes.iter_mut().enumerate() {
                let half = if at == 0 { 1 } else { 2 };
                plane.start += top / half * plane.stride + left / half * plane.step;
            }
            shown = (area.Area.cx as usize, area.Area.cy as usize);
        }
        let known = match self.0.number(&MF_MT_YUV_MATRIX) {
            // The values of MFVideoTransferMatrix.
            Some(1) => BT709,
            Some(2) => BT601,
            Some(4 | 5) => BT2020,
            _ => Color::usual(shown.1),
        };
        let color = Color { full: self.0.number(&MF_MT_VIDEO_NOMINAL_RANGE) == Some(MFNominalRange_0_255.0 as u32), ..known };
        Picture::new(time, shown, data, planes, color).map(Some)
    }
}

pub struct Sounds(Reader);

impl Sounds {
    pub fn open(input: &Input, _job: &Job) -> Result<Self> {
        Reader::new(input, "sonido", MF_SOURCE_READER_FIRST_AUDIO_STREAM, &MFMediaType_Audio, &[MFAudioFormat_Float, MFAudioFormat_PCM], 0.0).map(Self)
    }

    pub fn duration(&self) -> Option<f64> {
        self.0.duration
    }

    pub fn next(&mut self, job: &Job) -> Result<Option<Sound>> {
        let Some((_, data)) = self.0.next(job)? else { return Ok(None) };
        // SAFETY: the format lives here.
        let is_float = unsafe { self.0.format.GetGUID(&MF_MT_SUBTYPE) }.is_ok_and(|kind| kind == MFAudioFormat_Float);
        let samples = match (is_float, self.0.number(&MF_MT_AUDIO_BITS_PER_SAMPLE)) {
            (true, _) => data.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect(),
            (_, Some(16)) => data.as_chunks().0.iter().map(|bytes| f32::from(i16::from_le_bytes(*bytes)) / 32768.0).collect(),
            (_, Some(24)) => data.as_chunks::<3>().0.iter().map(|bytes| (i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) as f64 / 2_147_483_648.0) as f32).collect(),
            (_, Some(32)) => data.as_chunks().0.iter().map(|bytes| (f64::from(i32::from_le_bytes(*bytes)) / 2_147_483_648.0) as f32).collect(),
            _ => return Err(damaged(&self.0.input)),
        };
        Ok(Some(Sound { rate: self.0.number(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(0), channels: self.0.number(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(0) as u16, samples }))
    }
}
