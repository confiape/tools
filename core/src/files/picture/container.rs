//! The parts of JPEG, PNG and WebP files. Removing the metadata copies the rest
//! byte by byte, so the pixels are not compressed again.

use super::Kind;
use crate::error::{Error, Result};

fn broken() -> Error {
    Error::new("La imagen está dañada o incompleta")
}

/// Kinds of data that are not needed to show the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    Exif,
    Xmp,
    Iptc,
    Comment,
    Other,
    /// What comes after the end of the image.
    Trailer,
}

impl Extra {
    pub fn name(self) -> &'static str {
        match self {
            Self::Exif => "EXIF",
            Self::Xmp => "XMP",
            Self::Iptc => "IPTC",
            Self::Comment => "Comentarios y textos",
            Self::Other => "Otros datos de la cámara o del programa",
            Self::Trailer => "Datos después del final, como miniaturas o un video corto",
        }
    }
}

/// Copy without metadata, and what the user should know about it.
pub fn strip(data: &[u8], kind: Kind) -> Result<(Vec<u8>, Vec<String>)> {
    let orientation = orientation(data);
    let (clean, removed) = split(data, kind, orientation)?;
    let mut notes = Vec::new();
    notes.push(match removed.is_empty() {
        true => "no tenía metadatos".into(),
        false => format!("se quitó: {}", removed.iter().map(|extra| extra.name()).collect::<Vec<_>>().join(", ")),
    });
    if orientation > 1 {
        notes.push("conserva solo el dato de orientación, para que se siga viendo derecha".into());
    }
    Ok((clean, notes))
}

/// What an image has besides itself.
pub fn extras(data: &[u8], kind: Kind) -> Vec<Extra> {
    split(data, kind, 1).map(|(_, removed)| removed).unwrap_or_default()
}

/// A JPEG for a PDF, which has its own way to turn it: without metadata.
pub fn bare_jpeg(data: &[u8]) -> Result<Vec<u8>> {
    split(data, Kind::Jpeg, 1).map(|(clean, _)| clean)
}

/// Colours of a JPEG: 1 for gray, 3 for YCbCr or RGB, 4 for inks.
pub fn jpeg_channels(data: &[u8]) -> Option<u8> {
    let mut at = 2;
    loop {
        let mark = *data.get(at + 1)?;
        match (data.get(at)?, mark) {
            (0xff, 0xff) => at += 1,
            (0xff, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) => return data.get(at + 9).copied(),
            (0xff, 1..=0xd9) if mark < 0xc0 || mark > 0xcf && mark < 0xda => at += 2,
            (0xff, _) => at += 2 + usize::from(u16::from_be_bytes([*data.get(at + 2)?, *data.get(at + 3)?])),
            _ => return None,
        }
    }
}

/// How the camera was held: from 1, as it is, to 8.
pub fn orientation(data: &[u8]) -> u8 {
    let read = exif::Reader::new().continue_on_error(true).read_from_container(&mut std::io::Cursor::new(data));
    let read = read.or_else(|error| error.distill_partial_result(|_| {}));
    let value = read.ok().and_then(|exif| exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?.value.get_uint(0));
    value.filter(|value| (1..=8).contains(value)).unwrap_or(1) as u8
}

/// The shortest EXIF there is, with only the orientation.
fn orientation_exif(orientation: u8) -> Vec<u8> {
    let mut out = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    out.extend([orientation, 0, 0, 0, 0, 0, 0]);
    out
}

fn split(data: &[u8], kind: Kind, orientation: u8) -> Result<(Vec<u8>, Vec<Extra>)> {
    let mut removed = Vec::new();
    let mut note = |extra| {
        if !removed.contains(&extra) {
            removed.push(extra);
        }
    };
    let clean = match kind {
        Kind::Jpeg => jpeg(data, orientation, &mut note),
        Kind::Png => png(data, orientation, &mut note),
        Kind::Webp => webp(data, orientation, &mut note),
        _ => return Err(Error::new(format!("Los metadatos se pueden quitar de JPEG, PNG y WebP, no de {}", kind.name()))),
    };
    clean.ok_or_else(broken).map(|clean| (clean, removed))
}

fn jpeg(data: &[u8], orientation: u8, note: &mut dyn FnMut(Extra)) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    out.extend(data.strip_prefix(b"\xff\xd8").map(|_| b"\xff\xd8")?);
    let mut pending = (orientation > 1).then(|| {
        let exif = orientation_exif(orientation);
        [b"\xff\xe1", &(exif.len() as u16 + 8).to_be_bytes()[..], b"Exif\0\0", &exif].concat()
    });
    let mut at = 2;
    loop {
        // Marks can have any number of 0xff before.
        if *data.get(at)? != 0xff {
            return None;
        }
        while *data.get(at + 1)? == 0xff {
            at += 1;
        }
        let mark = data[at + 1];
        if mark == 0xd9 {
            out.extend(b"\xff\xd9");
            if data[at + 2..].iter().any(|&byte| byte != 0) {
                note(Extra::Trailer);
            }
            return Some(out);
        }
        if matches!(mark, 0x01 | 0xd0..=0xd7) {
            out.extend(&data[at..at + 2]);
            at += 2;
            continue;
        }
        let length = usize::from(u16::from_be_bytes([*data.get(at + 2)?, *data.get(at + 3)?]));
        let end = at + 2 + length;
        let body = data.get(at + 4..end)?;
        let mut kept: Option<&[u8]> = Some(&data[at..end]);
        // Without its small picture.
        let plain;
        match mark {
            0xe0 if body.starts_with(b"JFIF\0") && body.len() >= 14 => {
                if body.len() > 14 {
                    plain = [b"\xff\xe0\0\x10", &body[..12], b"\0\0"].concat();
                    kept = Some(&plain);
                }
            }
            // Colour profile, and how the colours are stored.
            0xe2 if body.starts_with(b"ICC_PROFILE\0") => {}
            0xee if body.starts_with(b"Adobe") => {}
            0xe0..=0xef | 0xfe => {
                note(match mark {
                    0xe1 if body.starts_with(b"Exif\0") => Extra::Exif,
                    0xe1 if body.starts_with(b"http://ns.adobe.com/") => Extra::Xmp,
                    0xed => Extra::Iptc,
                    0xfe => Extra::Comment,
                    _ => Extra::Other,
                });
                kept = None;
            }
            _ => {}
        }
        if mark != 0xe0
            && let Some(exif) = pending.take()
        {
            out.extend(exif);
        }
        out.extend(kept.unwrap_or_default());
        at = end;
        if mark == 0xda {
            // The pixels: up to the next mark that is not one of theirs.
            let start = at;
            loop {
                at += data.get(at..)?.iter().position(|&byte| byte == 0xff)?;
                match *data.get(at + 1)? {
                    0 | 0xd0..=0xd7 => at += 2,
                    0xff => at += 1,
                    _ => break,
                }
            }
            out.extend(&data[start..at]);
        }
    }
}

fn png(data: &[u8], orientation: u8, note: &mut dyn FnMut(Extra)) -> Option<Vec<u8>> {
    const KEPT: [&[u8; 4]; 20] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sBIT", b"sRGB", b"cICP", b"mDCV", b"cLLI", b"bKGD", b"pHYs", b"hIST", b"sPLT", b"acTL", b"fcTL", b"fdAT",
    ];
    let start = b"\x89PNG\r\n\x1a\n";
    let mut out = Vec::with_capacity(data.len());
    out.extend(data.strip_prefix(start).map(|_| start)?);
    let mut at = start.len();
    loop {
        let length = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
        let name: &[u8; 4] = data.get(at + 4..at + 8)?.try_into().ok()?;
        let end = at.checked_add(length)?.checked_add(12)?;
        let whole = data.get(at..end)?;
        if KEPT.contains(&name) {
            out.extend(whole);
        } else {
            let body = &whole[8..];
            note(match name {
                b"eXIf" => Extra::Exif,
                b"iTXt" if body.starts_with(b"XML:com.adobe.xmp") => Extra::Xmp,
                b"tEXt" | b"zTXt" | b"iTXt" => Extra::Comment,
                _ => Extra::Other,
            });
        }
        if name == b"IHDR" && orientation > 1 {
            let exif = orientation_exif(orientation);
            let mut crc = flate2::Crc::new();
            crc.update(b"eXIf");
            crc.update(&exif);
            for part in [&(exif.len() as u32).to_be_bytes()[..], b"eXIf", &exif, &crc.sum().to_be_bytes()] {
                out.extend(part);
            }
        }
        at = end;
        if name == b"IEND" {
            if at < data.len() {
                note(Extra::Trailer);
            }
            return Some(out);
        }
    }
}

const WEBP_EXIF: u8 = 0x08;
const WEBP_XMP: u8 = 0x04;
const WEBP_ALPHA: u8 = 0x10;
const WEBP_PROFILE: u8 = 0x20;

fn webp_chunks(data: &[u8]) -> Option<Vec<(&[u8; 4], &[u8])>> {
    let size = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
    let mut rest = data.get(12..(size + 8).min(data.len()))?;
    let mut chunks = Vec::new();
    while rest.len() >= 8 {
        let length = u32::from_le_bytes(rest[4..8].try_into().ok()?) as usize;
        chunks.push((rest[..4].try_into().ok()?, rest.get(8..8 + length)?));
        rest = rest.get(8 + length + length % 2..).unwrap_or_default();
    }
    Some(chunks)
}

fn webp_file(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (name, content) in chunks {
        body.extend(*name);
        body.extend((content.len() as u32).to_le_bytes());
        body.extend(*content);
        if content.len() % 2 == 1 {
            body.push(0);
        }
    }
    [b"RIFF", &(body.len() as u32).to_le_bytes()[..], &body].concat()
}

fn webp(data: &[u8], orientation: u8, note: &mut dyn FnMut(Extra)) -> Option<Vec<u8>> {
    let mut chunks = webp_chunks(data)?;
    chunks.retain(|(name, _)| {
        let extra = match *name {
            b"VP8X" | b"ICCP" | b"ANIM" | b"ANMF" | b"ALPH" | b"VP8 " | b"VP8L" => return true,
            b"EXIF" => Extra::Exif,
            b"XMP " => Extra::Xmp,
            _ => Extra::Other,
        };
        note(extra);
        false
    });
    let size = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize + 8;
    if data.len() > size + 1 {
        note(Extra::Trailer);
    }
    let exif = orientation_exif(orientation);
    let mut header = Vec::new();
    // Only the extended format can have metadata, so without it there is nothing else to change.
    if let Some((b"VP8X", first)) = chunks.first() {
        header.extend(*first);
        *header.first_mut()? &= !(WEBP_EXIF | WEBP_XMP);
        if orientation > 1 {
            header[0] |= WEBP_EXIF;
            chunks.push((b"EXIF", &exif));
        }
        chunks[0].1 = &header;
    }
    chunks.iter().any(|(name, _)| matches!(*name, b"VP8 " | b"VP8L" | b"ANMF")).then(|| webp_file(&chunks))
}

/// Adds a colour profile to a file that was just made.
pub fn add_webp_profile(data: &[u8], profile: &[u8], (width, height): (u32, u32), has_alpha: bool) -> Result<Vec<u8>> {
    let mut chunks = webp_chunks(data).ok_or_else(broken)?;
    chunks.retain(|(name, _)| *name != b"VP8X");
    let mut header = vec![WEBP_PROFILE | if has_alpha { WEBP_ALPHA } else { 0 }, 0, 0, 0];
    for side in [width, height] {
        header.extend(&(side - 1).to_le_bytes()[..3]);
    }
    chunks.splice(0..0, [(b"VP8X", &header[..]), (b"ICCP", profile)]);
    Ok(webp_file(&chunks))
}

#[cfg(test)]
pub mod tests {
    use super::super::pixels::{self, Pixels};
    use super::super::tests::sample;
    use super::*;

    /// EXIF with camera, position and orientation, as a phone writes it.
    pub fn camera_exif(orientation: u16) -> Vec<u8> {
        use exif::{Field, In, Rational, Tag, Value, experimental::Writer};
        let rational = |parts: &[(u32, u32)]| Value::Rational(parts.iter().map(|&(num, denom)| Rational { num, denom }).collect());
        let ascii = |text: &str| Value::Ascii(vec![text.as_bytes().to_vec()]);
        let fields = [
            (Tag::Make, ascii("Cámara Ñandú")),
            (Tag::Model, ascii("X-100")),
            (Tag::Orientation, Value::Short(vec![orientation])),
            (Tag::DateTimeOriginal, ascii("2026:05:01 10:20:30")),
            (Tag::ExposureTime, rational(&[(1, 125)])),
            (Tag::FNumber, rational(&[(28, 10)])),
            (Tag::Flash, Value::Short(vec![1])),
            (Tag::GPSLatitudeRef, ascii("S")),
            (Tag::GPSLatitude, rational(&[(12, 1), (3, 1), (0, 1)])),
            (Tag::GPSLongitudeRef, ascii("W")),
            (Tag::GPSLongitude, rational(&[(77, 1), (1, 1), (4800, 100)])),
        ]
        .map(|(tag, value)| Field { tag, ifd_num: In::PRIMARY, value });
        let mut writer = Writer::new();
        fields.iter().for_each(|field| writer.push_field(field));
        let mut out = std::io::Cursor::new(Vec::new());
        writer.write(&mut out, false).unwrap();
        out.into_inner()
    }

    fn with_jpeg_parts(jpeg: &[u8], parts: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = jpeg[..2].to_vec();
        for (mark, body) in parts {
            out.extend([0xff, *mark]);
            out.extend((body.len() as u16 + 2).to_be_bytes());
            out.extend(*body);
        }
        out.extend(&jpeg[2..]);
        out
    }

    pub fn camera_jpeg(orientation: u16) -> Vec<u8> {
        let mut profile = vec![0; 200];
        profile[16..20].copy_from_slice(b"RGB ");
        let plain = Pixels { profile: Some(profile), ..sample(40, 24, false) }.to_jpeg(80).unwrap();
        let exif = [b"Exif\0\0", &camera_exif(orientation)[..]].concat();
        let mut jpeg = with_jpeg_parts(&plain, &[(0xe1, &exif), (0xe1, b"http://ns.adobe.com/xap/1.0/\0<x/>"), (0xed, b"Photoshop 3.0\0secreto"), (0xfe, b"hola"), (0xe2, b"MPF\0abc")]);
        jpeg.extend(b"\xff\xd8 otra foto secreta \xff\xd9");
        jpeg
    }

    pub fn camera_png() -> Vec<u8> {
        let png = sample(40, 24, true).to_png().unwrap();
        let mut out = png[..33].to_vec();
        for (name, body) in [(b"eXIf", camera_exif(6)), (b"tEXt", b"Author\0secreto".to_vec()), (b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x/>".to_vec()), (b"pHYs", b"\0\0\x0b\x13\0\0\x0b\x13\x01".to_vec())] {
            let mut crc = flate2::Crc::new();
            crc.update(name);
            crc.update(&body);
            for part in [&(body.len() as u32).to_be_bytes()[..], name, &body, &crc.sum().to_be_bytes()] {
                out.extend(part);
            }
        }
        out.extend(&png[33..]);
        out.extend(b"secreto");
        out
    }

    pub fn camera_webp() -> Vec<u8> {
        let image = Pixels { profile: Some([&[0; 16][..], b"RGB ", &[0; 80]].concat()), ..sample(40, 24, true) };
        let webp = image.to_webp(80, false).unwrap();
        let mut chunks = webp_chunks(&webp).unwrap();
        let mut header = chunks[0].1.to_vec();
        header[0] |= WEBP_EXIF | WEBP_XMP;
        chunks[0].1 = &header;
        let exif = camera_exif(8);
        chunks.push((b"EXIF", &exif));
        chunks.push((b"XMP ", b"<secreto/>"));
        webp_file(&chunks)
    }

    fn contains(data: &[u8], text: &[u8]) -> bool {
        data.windows(text.len()).any(|part| part == text)
    }

    #[test]
    fn removes_everything_but_the_image() {
        for (name, data, kind, turned) in [("jpeg", camera_jpeg(6), Kind::Jpeg, 6), ("jpeg", camera_jpeg(1), Kind::Jpeg, 1), ("png", camera_png(), Kind::Png, 6), ("webp", camera_webp(), Kind::Webp, 8)] {
            assert_eq!(orientation(&data), turned, "{name}");
            let (clean, notes) = strip(&data, kind).unwrap();
            for secret in [&b"secret"[..], b"2026", b"X-100", b"adobe", b"MPF"] {
                assert!(!contains(&clean, secret), "{name}: {}", String::from_utf8_lossy(secret));
            }
            assert!(notes[0].contains("EXIF, ") && notes[0].contains("XMP"), "{notes:?}");
            assert_eq!(notes.len(), if turned > 1 { 2 } else { 1 });
            // It looks the same, to the last pixel, and is seen from the same side.
            let (before, after) = (pixels::read(&data, kind).unwrap(), pixels::read(&clean, kind).unwrap());
            assert!(before.data == after.data && before.profile == after.profile, "{name}");
            assert_eq!((after.width, after.height), if turned > 1 { (24, 40) } else { (40, 24) }, "{name}");
            assert_eq!(orientation(&clean), turned);
            // Nothing else to remove, and it does not change again.
            let left = extras(&clean, kind);
            assert!(left == if turned > 1 { vec![Extra::Exif] } else { vec![] }, "{name} {left:?}");
            assert_eq!(strip(&clean, kind).unwrap().0, clean);
        }
    }

    #[test]
    fn keeps_the_compressed_pixels_byte_by_byte() {
        let plain = sample(60, 40, false).to_jpeg(70).unwrap();
        let dirty = with_jpeg_parts(&plain, &[(0xe1, b"Exif\0\0basura"), (0xfe, b"x")]);
        assert_eq!(strip(&dirty, Kind::Jpeg).unwrap().0, plain);
        let png = sample(60, 40, true).to_png().unwrap();
        assert_eq!(strip(&png, Kind::Png).unwrap(), (png.clone(), vec!["no tenía metadatos".to_owned()]));
    }

    #[test]
    fn cut_files_are_errors() {
        for (data, kind) in [(camera_jpeg(6), Kind::Jpeg), (camera_png(), Kind::Png), (camera_webp(), Kind::Webp)] {
            for length in (0..data.len() - 40).step_by(7) {
                let _ = strip(&data[..length], kind);
                let _ = extras(&data[..length], kind);
            }
            assert!(strip(&data[..60], kind).is_err());
        }
        assert!(strip(b"GIF89a", Kind::Gif).unwrap_err().message.contains("no de GIF"));
    }
}
