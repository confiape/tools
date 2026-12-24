//! Makes a PDF smaller: its photos with less quality, and the rest without
//! any loss. What is not surely safe to change stays as it is.

use std::collections::HashSet;

use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, Stream};
use serde::{Deserialize, Serialize};

use super::copy::Part;
use super::write;
use crate::error::{Error, Result};
use crate::files::picture::{container, pixels, pixels::Pixels, Resize};
use crate::files::{Input, Job, Made, names};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    /// Almost the same to the eye.
    Light,
    Medium,
    /// To send it or read it in a screen.
    Strong,
}

impl Level {
    /// Quality of the photos, and the longest side they keep.
    fn limits(self) -> (u8, u32) {
        match self {
            Self::Light => (85, 3500),
            Self::Medium => (72, 2200),
            Self::Strong => (55, 1400),
        }
    }
}

/// Smaller images are icons, for which it is not worth to lose quality.
const MIN_IMAGE: usize = 12 * 1024;

pub fn run(level: Level, input: &Input, job: &Job) -> Result<Made> {
    let pdf = super::open(input)?;
    if super::copy::is_signed(&pdf) {
        return Err(Error::new("Tiene una firma digital, que se perdería. No se cambió."));
    }
    let mut photos = 0;
    let mut change = |stream: &Stream<'_>, copy: &mut dyn FnMut(&MaybeRef<Object<'_>>, &mut Vec<u8>)| {
        let changed = photo(stream, level).inspect(|_| photos += 1);
        let (skip, extra, data) = match changed {
            Some((extra, data)) => (vec![&b"Length"[..], b"Filter", b"DecodeParms", b"Width", b"Height", b"F", b"DP"], extra, data),
            None => (vec![&b"Length"[..], b"Filter", b"DecodeParms", b"F", b"DP"], b"/Filter/FlateDecode".to_vec(), repack(stream)?),
        };
        let mut dict = Vec::new();
        for (key, value) in stream.dict().entries() {
            if !skip.contains(&key.as_ref()) {
                write::name(&mut dict, key.as_ref());
                copy(&value, &mut dict);
            }
        }
        dict.extend(extra);
        Some((dict, data))
    };
    let part = Part { pdf: &pdf, title: String::new(), pages: (0..pdf.pages().len()).collect(), turned: HashSet::new(), degrees: 0 };
    let mut made = super::save(&[part], false, &names::derived(&input.name, " (comprimido)", "pdf"), job, Some(&mut change))?;
    made.before = super::size(&pdf);
    if made.after as f64 > made.before as f64 * 0.97 {
        return Err(Error::new("Ya está bien comprimido: no se puede reducir de forma útil con esta opción. No se creó otro archivo."));
    }
    if photos == 0 {
        made.notes.push("Sin cambios en las imágenes: solo se empaquetó mejor".into());
    }
    Ok(made)
}

/// Names of the compressions of a stream, in order.
fn filters(dict: &Dict) -> Option<Vec<Vec<u8>>> {
    match dict.get::<Object>("Filter") {
        None => Some(Vec::new()),
        Some(Object::Name(name)) => Some(vec![name.as_ref().to_vec()]),
        Some(Object::Array(names)) => names.iter::<Object>().map(|name| if let Object::Name(name) = name { Some(name.as_ref().to_vec()) } else { None }).collect(),
        Some(_) => None,
    }
}

/// Better data for a stream that is not compressed, or is in an old way.
fn repack(stream: &Stream) -> Option<Vec<u8>> {
    const OLD: [&[u8]; 5] = [b"ASCIIHexDecode", b"ASCII85Decode", b"LZWDecode", b"RunLengthDecode", b"FlateDecode"];
    let filters = filters(stream.dict())?;
    // Some programs look for the metadata without understanding the rest.
    let is_metadata = stream.dict().get::<Name>("Type").is_some_and(|kind| kind.as_ref() == b"Metadata");
    if is_metadata || stream.dict().contains_key("F") || filters == [b"FlateDecode"] || !filters.iter().all(|filter| OLD.contains(&filter.as_slice())) {
        return None;
    }
    let raw = stream.raw_data();
    let packed = write::deflate(&stream.decoded().ok()?);
    (packed.len() < raw.len()).then_some(packed)
}

/// The new entries and data of a photo, if it can be made clearly smaller.
fn photo(stream: &Stream, level: Level) -> Option<(Vec<u8>, Vec<u8>)> {
    let dict = stream.dict();
    let raw = stream.raw_data();
    let is_image = dict.get::<Name>("Subtype").is_some_and(|kind| kind.as_ref() == b"Image");
    if !is_image || raw.len() < MIN_IMAGE || ["ImageMask", "Decode", "F", "SMaskInData"].iter().any(|key| dict.contains_key(key)) {
        return None;
    }
    // Hides the pixels of some colour, which would not be the same any more.
    if matches!(dict.get::<Object>("Mask"), Some(Object::Array(_))) || dict.get::<Stream>("SMask").is_some_and(|mask| mask.dict().contains_key("Matte")) {
        return None;
    }
    if dict.get::<u32>("BitsPerComponent") != Some(8) {
        return None;
    }
    let channels = match dict.get::<Object>("ColorSpace")? {
        Object::Name(name) => match name.as_ref() {
            b"DeviceRGB" => 3,
            b"DeviceGray" => 1,
            _ => return None,
        },
        Object::Array(space) => colours(&space)?,
        _ => return None,
    };
    let (width, height) = (dict.get::<u32>("Width")?, dict.get::<u32>("Height")?);
    pixels::check_size(width, height).ok()?;
    let filters = filters(dict)?;
    let image = match filters.iter().map(Vec::as_slice).collect::<Vec<_>>()[..] {
        [b"DCTDecode"] => {
            if dict.get::<Dict>("DecodeParms").is_some_and(|parameters| !parameters.is_empty()) || container::jpeg_channels(&raw)? != channels {
                return None;
            }
            let image = pixels::read_unturned(&raw).ok()?;
            (image.channels == channels && (image.width, image.height) == (width, height)).then_some(image)?
        }
        [b"FlateDecode"] => {
            let size = width as usize * height as usize * usize::from(channels);
            // Drawings and texts compress well this way, and would look worse as photos.
            if raw.len() * 100 < size * 35 {
                return None;
            }
            let mut data = stream.decoded().ok()?.into_owned();
            if data.len() < size {
                return None;
            }
            data.truncate(size);
            Pixels { width, height, channels, data, profile: None }
        }
        _ => return None,
    };
    let (quality, side) = level.limits();
    let (new_width, new_height) = pixels::new_size((width, height), Resize::Longest(side));
    let image = if new_width == width { image } else { image.resized(new_width, new_height).ok()? };
    let data = image.to_jpeg(quality).ok()?;
    if data.len() as f64 > raw.len() as f64 * 0.85 {
        return None;
    }
    Some((format!("/Width {new_width}/Height {new_height}/Filter/DCTDecode").into_bytes(), data))
}

/// Channels of a colour space with a profile, if JPEG can have them.
fn colours(space: &Array) -> Option<u8> {
    let mut parts = space.flex_iter();
    match parts.next::<Name>()?.as_ref() {
        b"ICCBased" => match parts.next::<Stream>()?.dict().get::<u32>("N")? {
            channels @ (1 | 3) => Some(channels as u8),
            _ => None,
        },
        b"CalRGB" => Some(3),
        b"CalGray" => Some(1),
        _ => None,
    }
}
