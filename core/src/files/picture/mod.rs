//! Images: reading, writing in another format or size, and their metadata.

pub mod container;
pub mod metadata;
pub mod pixels;

use std::io::Write;

use serde::{Deserialize, Serialize};

use super::{Found, Input, Job, Made, names, unwritable};
use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    /// Reads the metadata.
    Inspect,
    /// Copies the image without its metadata.
    Strip,
    Convert(Options),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    /// The one of the original when it can be written, or the closest one.
    Same,
    Jpeg,
    Png,
    Webp,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Resize {
    Keep,
    Percent(u32),
    /// Fits in a square of this side. Never makes it bigger, but a drawing has no size of its own.
    Longest(u32),
    Width(u32),
    Height(u32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Options {
    pub format: Format,
    /// From 1 to 100, for JPEG and WebP.
    pub quality: u8,
    /// Keeps every pixel of a WebP, whatever the quality says.
    pub lossless: bool,
    pub resize: Resize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Jpeg,
    Png,
    Webp,
    Gif,
    Bmp,
    Tiff,
    Ico,
    Svg,
    /// HEIC and AVIF, which only the system can read.
    Heif,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Webp => "WebP",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::Tiff => "TIFF",
            Self::Ico => "ICO",
            Self::Svg => "SVG",
            Self::Heif => "HEIC",
        }
    }

    /// Format from the content. The extension can be wrong.
    pub fn of(data: &[u8]) -> Option<Self> {
        let starts = |mark: &[u8]| data.starts_with(mark);
        Some(match data {
            _ if starts(b"\xff\xd8\xff") => Self::Jpeg,
            _ if starts(b"\x89PNG\r\n\x1a\n") => Self::Png,
            _ if starts(b"RIFF") && data.get(8..12) == Some(b"WEBP") => Self::Webp,
            _ if starts(b"GIF87a") || starts(b"GIF89a") => Self::Gif,
            _ if starts(b"BM") && data.len() > 26 => Self::Bmp,
            _ if starts(b"II*\0") || starts(b"MM\0*") => Self::Tiff,
            _ if starts(b"\0\0\x01\0") => Self::Ico,
            _ if is_heif(data) => Self::Heif,
            _ if is_svg(data) => Self::Svg,
            _ => return None,
        })
    }
}

/// Containers of the family of MP4 whose content is a HEIC or AVIF image.
pub fn is_heif(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") && data.get(8..12).is_some_and(|brand| [b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"mif1", b"msf1", b"avif", b"avis"].iter().any(|known| *known == brand))
}

fn is_svg(data: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&data[..data.len().min(8192)]);
    let text = start.trim_start_matches(['\u{feff}', ' ', '\n', '\r', '\t']);
    text.starts_with('<') && (text.contains("<svg") || text.contains(":svg"))
}

pub fn run(task: &Task, input: &Input, job: &Job) -> Result<Found> {
    let data = input.map()?;
    match task {
        Task::Inspect => metadata::read(&data).map(Found::Metadata),
        Task::Strip => {
            let kind = Kind::of(&data).ok_or_else(unknown)?;
            let (clean, notes) = container::strip(&data, kind)?;
            let name = names::derived(&input.name, " (sin metadatos)", extension(kind));
            Ok(Found::Made(save(job, &name, &clean, data.len(), notes)?))
        }
        Task::Convert(options) => convert(options, input, &data, job).map(Found::Made),
    }
}

pub(super) fn unknown() -> Error {
    Error::new("No es una imagen de un formato conocido")
}

fn extension(kind: Kind) -> &'static str {
    match kind {
        Kind::Jpeg => "jpg",
        Kind::Webp => "webp",
        _ => "png",
    }
}

fn save(job: &Job, name: &str, bytes: &[u8], before: usize, notes: Vec<String>) -> Result<Made> {
    let (mut file, path) = job.create(name)?;
    file.write_all(bytes).map_err(|error| unwritable(&error))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Made { name, count: 1, before: before as u64, after: bytes.len() as u64, notes })
}

fn convert(options: &Options, input: &Input, data: &[u8], job: &Job) -> Result<Made> {
    let kind = Kind::of(data).ok_or_else(unknown)?;
    let output = match (options.format, kind) {
        (Format::Jpeg, _) | (Format::Same, Kind::Jpeg | Kind::Heif) => Kind::Jpeg,
        (Format::Webp, _) | (Format::Same, Kind::Webp) => Kind::Webp,
        (Format::Png, _) | (Format::Same, _) => Kind::Png,
    };
    let mut notes = Vec::new();
    job.progress(0, 4, "")?;
    let mut image = if kind == Kind::Svg { pixels::draw_svg(data, options.resize)? } else { pixels::read(data, kind)? };
    if pixels::is_animated(data, kind) {
        notes.push("tiene animación: se guardó solo la primera imagen".into());
    }
    job.progress(1, 4, "")?;
    let size = (image.width, image.height);
    if kind != Kind::Svg {
        let (width, height) = pixels::new_size(size, options.resize);
        if (width, height) != size {
            image = image.resized(width, height)?;
        }
    }
    job.progress(2, 4, "")?;
    if output == Kind::Jpeg && image.has_transparency() {
        notes.push("la parte transparente quedó blanca".into());
    }
    let mut bytes = match output {
        Kind::Jpeg => image.to_jpeg(options.quality)?,
        Kind::Webp => image.to_webp(options.quality, options.lossless)?,
        _ => image.to_png()?,
    };
    let is_same_size = kind != Kind::Svg && (image.width, image.height) == size;
    // It was already compressed as much or more: only the metadata goes.
    if output == kind && is_same_size && bytes.len() >= data.len() {
        let (clean, _) = container::strip(data, kind)?;
        if clean.len() <= bytes.len() {
            bytes = clean;
            notes.push("ya estaba comprimida: conserva sus píxeles exactos".into());
        }
    }
    notes.push(format!("{} × {} px", image.width, image.height));
    save(job, &names::derived(&input.name, "", extension(output)), &bytes, data.len(), notes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::disk::tests::Scratch;
    use super::pixels::Pixels;
    use super::super::{Task as Any, perform};
    use super::*;

    /// Photo-like picture, with alpha when asked.
    pub fn sample(width: u32, height: u32, alpha: bool) -> Pixels {
        let channels = if alpha { 4 } else { 3 };
        let mut data = Vec::with_capacity((width * height * channels) as usize);
        let mut noise = 12345_u32;
        for y in 0..height {
            for x in 0..width {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let grain = (noise >> 28) as u8;
                data.extend([(x * 255 / width) as u8 / 2 + grain, (y * 255 / height) as u8 / 2 + grain, ((x + y) % 200) as u8]);
                if alpha {
                    data.push(if x < width / 2 { 255 } else { 0 });
                }
            }
        }
        Pixels { width, height, channels: channels as u8, data, profile: None }
    }

    fn convert_one(scratch: &Scratch, name: &str, content: &[u8], options: Options) -> std::result::Result<(Made, Vec<u8>), String> {
        let path = scratch.file(name, content);
        let out = scratch.0.join("out");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir(&out).unwrap();
        let Found::Made(made) = perform(Any::Picture(Task::Convert(options)), &[Input::from_path(&path)], &out).remove(0)? else { panic!() };
        let bytes = std::fs::read(out.join(&made.name)).unwrap();
        assert_eq!(bytes.len() as u64, made.after);
        Ok((made, bytes))
    }

    const SAME: Options = Options { format: Format::Same, quality: 75, lossless: false, resize: Resize::Keep };

    #[test]
    fn converts_between_formats() {
        let scratch = Scratch::new();
        let picture = sample(300, 200, false);
        let png = picture.to_png().unwrap();
        for (format, kind, name) in [(Format::Jpeg, Kind::Jpeg, "foto.jpg"), (Format::Webp, Kind::Webp, "foto.webp"), (Format::Same, Kind::Png, "foto.png")] {
            let (made, bytes) = convert_one(&scratch, "foto.png", &png, Options { format, ..SAME }).unwrap();
            assert_eq!((made.name.as_str(), Kind::of(&bytes)), (name, Some(kind)));
            let back = pixels::read(&bytes, kind).unwrap();
            assert_eq!((back.width, back.height), (300, 200));
            let difference: u64 = back.data.iter().zip(&picture.data).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
            assert!(difference / (picture.data.len() as u64) < 12, "{name}: {difference}");
        }
        let (_, bytes) = convert_one(&scratch, "foto.png", &png, Options { format: Format::Webp, lossless: true, ..SAME }).unwrap();
        assert_eq!(pixels::read(&bytes, Kind::Webp).unwrap().data, picture.data);
    }

    #[test]
    fn resizes() {
        let scratch = Scratch::new();
        let jpeg = sample(400, 200, false).to_jpeg(80).unwrap();
        for (resize, size) in [(Resize::Percent(50), "200 × 100"), (Resize::Longest(100), "100 × 50"), (Resize::Longest(4000), "400 × 200"), (Resize::Width(40), "40 × 20"), (Resize::Height(300), "600 × 300"), (Resize::Percent(0), "1 × 1")] {
            let (made, _) = convert_one(&scratch, "a.jpg", &jpeg, Options { resize, ..SAME }).unwrap();
            assert_eq!(made.notes.last().unwrap(), &format!("{size} px"));
        }
        assert!(convert_one(&scratch, "a.jpg", &jpeg, Options { resize: Resize::Width(200_000), ..SAME }).unwrap_err().contains("demasiado grande"));
    }

    #[test]
    fn never_makes_a_compressed_image_bigger() {
        let scratch = Scratch::new();
        let jpeg = sample(300, 200, false).to_jpeg(30).unwrap();
        let (made, bytes) = convert_one(&scratch, "a.jpeg", &jpeg, Options { quality: 95, ..SAME }).unwrap();
        assert!(made.after <= made.before && made.notes[0].contains("ya estaba comprimida"));
        assert_eq!(pixels::read(&bytes, Kind::Jpeg).unwrap().data, pixels::read(&jpeg, Kind::Jpeg).unwrap().data);
    }

    #[test]
    fn fills_transparency_with_white_in_jpeg() {
        let scratch = Scratch::new();
        let png = sample(64, 64, true).to_png().unwrap();
        let (made, bytes) = convert_one(&scratch, "a.png", &png, Options { format: Format::Jpeg, quality: 95, ..SAME }).unwrap();
        assert!(made.notes[0].contains("transparente"));
        let back = pixels::read(&bytes, Kind::Jpeg).unwrap();
        assert!(back.data[back.data.len() - 3..].iter().all(|&value| value > 245));
        let (_, bytes) = convert_one(&scratch, "a.png", &png, Options { format: Format::Webp, ..SAME }).unwrap();
        assert_eq!(*pixels::read(&bytes, Kind::Webp).unwrap().data.last().unwrap(), 0);
    }

    #[test]
    fn draws_svg_at_any_size() {
        let scratch = Scratch::new();
        let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="10" fill="#f00"/><image href="/etc/passwd" width="5" height="5"/></svg>"##;
        for (resize, size) in [(Resize::Keep, (20, 10)), (Resize::Width(400), (400, 200)), (Resize::Longest(1000), (1000, 500)), (Resize::Percent(300), (60, 30))] {
            let (made, bytes) = convert_one(&scratch, "dibujo.svg", svg, Options { resize, ..SAME }).unwrap();
            assert_eq!(made.name, "dibujo.png");
            let image = pixels::read(&bytes, Kind::Png).unwrap();
            assert_eq!((image.width, image.height), size);
            assert_eq!((&image.data[..4], image.data.last()), (&[255, 0, 0, 255][..], Some(&0)));
        }
        assert!(convert_one(&scratch, "a.svg", b"<svg", SAME).is_err());
    }

    #[test]
    fn rejects_what_is_not_an_image() {
        let scratch = Scratch::new();
        let jpeg = sample(200, 200, false).to_jpeg(80).unwrap();
        for (name, content, message) in [
            ("a.png", &b"hola"[..], "formato conocido"),
            ("a.png", b"\x89PNG\r\n\x1a\nbasura", "dañada"),
            ("a.jpg", &jpeg[..300], "dañada"),
            ("a.gif", b"GIF89a", "dañada"),
            ("a.heic", b"\0\0\0\x18ftypheic\0\0\0\0mif1heic", "HEIC"),
        ] {
            let error = convert_one(&scratch, name, content, SAME).unwrap_err();
            assert!(error.contains(message), "{name}: {error}");
        }
        // 60000 x 60000 with no data: it must not ask for that memory.
        let mut huge = sample(4, 4, false).to_png().unwrap();
        huge[16..24].copy_from_slice(&[0, 0, 0xea, 0x60, 0, 0, 0xea, 0x60]);
        let mut crc = flate2::Crc::new();
        crc.update(&huge[12..29]);
        huge[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        assert!(convert_one(&scratch, "a.png", &huge, SAME).unwrap_err().contains("demasiado grande"));
    }
}
