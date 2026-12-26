//! An image in memory: from any format, to JPEG, PNG or WebP.

use std::io::Cursor;

use image::codecs::{bmp::BmpDecoder, gif::GifDecoder, ico::IcoDecoder, jpeg::JpegDecoder, png::PngDecoder, tiff::TiffDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, Limits};

use super::{Kind, Resize, container};
use crate::error::{Error, Result};

/// More than the biggest cameras of phones. In memory, 3 or 4 bytes for each pixel.
const MAX_PIXELS: u64 = if cfg!(target_os = "android") { 120_000_000 } else { 250_000_000 };
const MAX_SIDE: u32 = 65_000;

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    /// Gray, RGB or RGBA: 1, 3 or 4 bytes for each pixel.
    pub channels: u8,
    pub data: Vec<u8>,
    /// Colour profile of the original.
    pub profile: Option<Vec<u8>>,
}

fn broken(error: impl std::fmt::Display) -> Error {
    eprintln!("image: {error}");
    Error::new("La imagen está dañada o tiene algo que no se admite")
}

pub fn check_size(width: u32, height: u32) -> Result<()> {
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::new(format!("La imagen es demasiado grande: {width} × {height} px. El máximo es {} megapíxeles.", MAX_PIXELS / 1_000_000)));
    }
    if width == 0 || height == 0 { Err(broken("no size")) } else { Ok(()) }
}

/// Reads the image as it has to be seen: turned as its camera says.
pub fn read(data: &[u8], kind: Kind) -> Result<Pixels> {
    let source = Cursor::new(data);
    match kind {
        Kind::Jpeg => decode(JpegDecoder::new(source).map_err(broken)?),
        Kind::Png => decode(PngDecoder::new(source).map_err(broken)?),
        Kind::Webp => decode(WebPDecoder::new(source).map_err(broken)?),
        Kind::Gif => decode(GifDecoder::new(source).map_err(broken)?),
        Kind::Bmp => decode(BmpDecoder::new(source).map_err(broken)?),
        Kind::Tiff => decode(TiffDecoder::new(source).map_err(broken)?),
        Kind::Ico => match largest_icon(data).filter(|icon| icon.starts_with(b"\x89PNG")) {
            // The other decoder refuses the ones without transparency, which are common.
            Some(png) => decode(PngDecoder::new(Cursor::new(png)).map_err(broken)?),
            None => decode(IcoDecoder::new(source).map_err(broken)?),
        },
        Kind::Svg => draw_svg(data, Resize::Keep),
        Kind::Heif => Err(Error::new(if cfg!(target_os = "android") {
            "Este teléfono no puede leer esta imagen HEIC o AVIF"
        } else {
            "Las imágenes HEIC y AVIF solo se pueden leer en Android, si el teléfono las admite"
        })),
    }
}

/// Each icon has 16 bytes in the table: its sides, where 0 is 256, its colours, its size and its place.
fn largest_icon(data: &[u8]) -> Option<&[u8]> {
    let count = u16::from_le_bytes(*data.get(4..6)?.first_chunk()?) as usize;
    let icons = data.get(6..)?.as_chunks::<16>().0.iter().take(count);
    let icon = icons.max_by_key(|icon| (icon[0].wrapping_sub(1), u16::from_le_bytes([icon[6], icon[7]])))?;
    let [size, start] = [8, 12].map(|at| u32::from_le_bytes([icon[at], icon[at + 1], icon[at + 2], icon[at + 3]]) as usize);
    data.get(start..start.checked_add(size)?)
}

/// Reads a JPEG as it is stored, without turning it.
pub fn read_unturned(data: &[u8]) -> Result<Pixels> {
    let mut image = decode_with(JpegDecoder::new(Cursor::new(data)).map_err(broken)?, false)?;
    image.profile = None;
    Ok(image)
}

fn decode(decoder: impl ImageDecoder) -> Result<Pixels> {
    decode_with(decoder, true)
}

fn decode_with(mut decoder: impl ImageDecoder, turns: bool) -> Result<Pixels> {
    let (width, height) = decoder.dimensions();
    check_size(width, height)?;
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_PIXELS * 8);
    decoder.set_limits(limits).map_err(broken)?;
    let profile = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().map_err(broken)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(broken)?;
    if turns {
        image.apply_orientation(orientation);
    }
    let (width, height) = (image.width(), image.height());
    let (channels, data) = match image {
        DynamicImage::ImageLuma8(image) => (1, image.into_raw()),
        DynamicImage::ImageLuma16(_) => (1, image.into_luma8().into_raw()),
        DynamicImage::ImageRgb8(image) => (3, image.into_raw()),
        DynamicImage::ImageRgb16(_) | DynamicImage::ImageRgb32F(_) => (3, image.into_rgb8().into_raw()),
        _ => (4, image.into_rgba8().into_raw()),
    };
    // One for another kind of colour, such as the inks of a CMYK image, does not describe these pixels.
    let space: &[u8] = if channels == 1 { b"GRAY" } else { b"RGB " };
    let profile = profile.filter(|profile| profile.get(16..20) == Some(space));
    Ok(Pixels { width, height, channels, data, profile })
}

/// Colour profile of a JPEG in RGB or gray.
pub fn jpeg_profile(data: &[u8]) -> Option<Vec<u8>> {
    let profile = JpegDecoder::new(Cursor::new(data)).ok()?.icc_profile().ok()??;
    let space: &[u8] = if container::jpeg_channels(data)? == 1 { b"GRAY" } else { b"RGB " };
    (profile.get(16..20) == Some(space)).then_some(profile)
}

pub fn is_animated(data: &[u8], kind: Kind) -> bool {
    match kind {
        Kind::Gif => GifDecoder::new(Cursor::new(data)).is_ok_and(|decoder| decoder.into_frames().take(2).filter(std::result::Result::is_ok).count() == 2),
        Kind::Webp => WebPDecoder::new(Cursor::new(data)).is_ok_and(|decoder| decoder.has_animation()),
        Kind::Png => PngDecoder::new(Cursor::new(data)).is_ok_and(|decoder| decoder.is_apng().unwrap_or(false)),
        _ => false,
    }
}

/// Size after a change, with the same proportion.
pub fn new_size((width, height): (u32, u32), resize: Resize) -> (u32, u32) {
    let scaled = |factor: f64| {
        let side = |side: u32| (f64::from(side) * factor).round().clamp(1.0, f64::from(u32::MAX)) as u32;
        (side(width), side(height))
    };
    match resize {
        Resize::Keep => (width, height),
        Resize::Percent(percent) => scaled(f64::from(percent) / 100.0),
        Resize::Longest(side) if side >= width.max(height) => (width, height),
        Resize::Longest(side) => scaled(f64::from(side) / f64::from(width.max(height))),
        Resize::Width(side) => (side.max(1), scaled(f64::from(side) / f64::from(width)).1),
        Resize::Height(side) => (scaled(f64::from(side) / f64::from(height)).0, side.max(1)),
    }
}

/// Draws a vector image. What it takes from other files or from the network is left out.
pub fn draw_svg(data: &[u8], resize: Resize) -> Result<Pixels> {
    use resvg::{tiny_skia, usvg};

    let wrong = |error: usvg::Error| {
        eprintln!("svg: {error}");
        Error::new("El SVG está mal formado")
    };
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if data.windows(5).any(|part| part == b"<text") || data.windows(5).any(|part| part == b":text") {
        let fonts = options.fontdb_mut();
        fonts.load_system_fonts();
        if cfg!(target_os = "android") {
            fonts.load_fonts_dir("/system/fonts");
            fonts.set_sans_serif_family("Roboto");
            fonts.set_serif_family("Noto Serif");
            fonts.set_monospace_family("Droid Sans Mono");
        }
    }
    let tree = usvg::Tree::from_data(data, &options).map_err(wrong)?;
    let natural = tree.size();
    let (width, height) = (f64::from(natural.width()), f64::from(natural.height()));
    let factor = match resize {
        Resize::Keep => 1.0,
        Resize::Percent(percent) => f64::from(percent.max(1)) / 100.0,
        Resize::Longest(side) => f64::from(side) / width.max(height),
        Resize::Width(side) => f64::from(side) / width,
        Resize::Height(side) => f64::from(side) / height,
    };
    let side = |value: f64| (value * factor).round().clamp(1.0, 1e9) as u32;
    let (width_px, height_px) = (side(width), side(height));
    check_size(width_px, height_px)?;
    let mut canvas = tiny_skia::Pixmap::new(width_px, height_px).ok_or_else(|| broken("no canvas"))?;
    let scale = tiny_skia::Transform::from_scale((f64::from(width_px) / width) as f32, (f64::from(height_px) / height) as f32);
    resvg::render(&tree, scale, &mut canvas.as_mut());
    let data = canvas.take_demultiplied();
    Ok(Pixels { width: width_px, height: height_px, channels: 4, data, profile: None })
}

impl Pixels {
    pub fn has_transparency(&self) -> bool {
        self.channels == 4 && self.data.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255)
    }

    pub fn resized(self, width: u32, height: u32) -> Result<Self> {
        use fast_image_resize::{PixelType, ResizeOptions, Resizer, images::Image};
        check_size(width, height)?;
        let pixels = match self.channels {
            1 => PixelType::U8,
            3 => PixelType::U8x3,
            _ => PixelType::U8x4,
        };
        let source = Image::from_vec_u8(self.width, self.height, self.data, pixels).map_err(broken)?;
        let mut target = Image::new(width, height, pixels);
        // It mixes the colours by how visible they are, which avoids dark edges.
        Resizer::new().resize(&source, &mut target, &ResizeOptions::new().use_alpha(self.channels == 4)).map_err(broken)?;
        Ok(Self { width, height, channels: self.channels, data: target.into_vec(), profile: self.profile })
    }

    /// Without the fourth byte, over white where it is transparent.
    fn opaque(&self) -> Option<Vec<u8>> {
        (self.channels == 4).then(|| {
            let mut out = Vec::with_capacity(self.data.len() / 4 * 3);
            for pixel in self.data.as_chunks::<4>().0 {
                let alpha = u32::from(pixel[3]);
                out.extend(pixel[..3].iter().map(|&value| ((u32::from(value) * alpha + 255 * (255 - alpha) + 127) / 255) as u8));
            }
            out
        })
    }

    pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
        let mut out = Vec::new();
        let mut encoder = Encoder::new(&mut out, quality);
        encoder.set_progressive(true);
        encoder.set_optimized_huffman_tables(true);
        // The best ones keep the edges of the colours.
        encoder.set_sampling_factor(if quality >= 90 { SamplingFactor::F_1_1 } else { SamplingFactor::F_2_2 });
        if let Some(profile) = &self.profile {
            encoder.add_icc_profile(profile).map_err(broken)?;
        }
        let opaque = self.opaque();
        let (Ok(width), Ok(height)) = (self.width.try_into(), self.height.try_into()) else { return Err(broken("too big")) };
        encoder.encode(opaque.as_ref().unwrap_or(&self.data), width, height, if self.channels == 1 { ColorType::Luma } else { ColorType::Rgb }).map_err(broken)?;
        Ok(out)
    }

    pub fn to_png(&self) -> Result<Vec<u8>> {
        // With many pixels, trying more ways takes long for a small gain.
        self.to_png_with(if self.data.len() > 12_000_000 { 0 } else { 2 })
    }

    /// For an image that is only going to be shown: some ten times faster, and bigger. Only for RGB.
    pub fn to_quick_png(&self) -> Result<Vec<u8>> {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use image::{ExtendedColorType, ImageEncoder};
        let mut out = Vec::new();
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Up).write_image(&self.data, self.width, self.height, ExtendedColorType::Rgb8).map_err(broken)?;
        Ok(out)
    }

    /// `level` goes from 0, the fastest, to 6.
    pub fn to_png_with(&self, level: u8) -> Result<Vec<u8>> {
        use oxipng::{BitDepth, ColorType, Options, RawImage};
        let color = match self.channels {
            1 => ColorType::Grayscale { transparent_shade: None },
            3 => ColorType::RGB { transparent_color: None },
            _ => ColorType::RGBA,
        };
        let mut image = RawImage::new(self.width, self.height, color, BitDepth::Eight, self.data.clone()).map_err(broken)?;
        if let Some(profile) = &self.profile {
            image.add_icc_profile(profile);
        }
        image.create_optimized_png(&Options { optimize_alpha: true, ..Options::from_preset(level) }).map_err(broken)
    }

    /// Pixels as a PDF stores them: compressed, with the filters of PNG.
    pub fn to_png_data(data: &[u8], channels: u8, width: u32, height: u32) -> Result<Vec<u8>> {
        use oxipng::{BitDepth, ColorType, Options, RawImage};
        let color = if channels == 1 { ColorType::Grayscale { transparent_shade: None } } else { ColorType::RGB { transparent_color: None } };
        let image = RawImage::new(width, height, color, BitDepth::Eight, data.to_vec()).map_err(broken)?;
        // The PDF tells how the colours are, so they cannot change.
        let options = Options { bit_depth_reduction: false, color_type_reduction: false, palette_reduction: false, grayscale_reduction: false, ..Options::from_preset(1) };
        let png = image.create_optimized_png(&options).map_err(broken)?;
        let (mut at, mut out) = (8, Vec::with_capacity(png.len()));
        while let Some(head) = png.get(at..at + 8) {
            let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            if &head[4..] == b"IDAT" {
                out.extend(&png[at + 8..at + 8 + length]);
            }
            at += length + 12;
        }
        Ok(out)
    }

    pub fn to_webp(&self, quality: u8, lossless: bool) -> Result<Vec<u8>> {
        use libwebp_sys::*;
        const MAX: u32 = 16_383;
        if self.width > MAX || self.height > MAX {
            return Err(Error::new(format!("WebP no admite más de {MAX} px de lado")));
        }
        let gray = (self.channels == 1).then(|| self.data.iter().flat_map(|&value| [value; 3]).collect::<Vec<u8>>());
        let is_opaque = !self.has_transparency();
        let opaque = if is_opaque { self.opaque() } else { None };
        let data = gray.as_ref().or(opaque.as_ref()).unwrap_or(&self.data);
        let channels = if is_opaque { 3 } else { 4 };
        let (width, height, stride) = (self.width as i32, self.height as i32, self.width as i32 * channels);
        assert_eq!(data.len(), stride as usize * self.height as usize);
        let mut out = std::ptr::null_mut();
        // SAFETY: the data has the size that the numbers tell, as checked above. The result belongs to the library.
        let bytes = unsafe {
            let quality = f32::from(quality);
            let length = match (lossless, is_opaque) {
                (true, true) => WebPEncodeLosslessRGB(data.as_ptr(), width, height, stride, &mut out),
                (true, false) => WebPEncodeLosslessRGBA(data.as_ptr(), width, height, stride, &mut out),
                (false, true) => WebPEncodeRGB(data.as_ptr(), width, height, stride, quality, &mut out),
                (false, false) => WebPEncodeRGBA(data.as_ptr(), width, height, stride, quality, &mut out),
            };
            if out.is_null() || length == 0 {
                return Err(broken("webp"));
            }
            let bytes = std::slice::from_raw_parts(out, length).to_vec();
            WebPFree(out.cast());
            bytes
        };
        match &self.profile {
            Some(profile) => container::add_webp_profile(&bytes, profile, (self.width, self.height), !is_opaque),
            None => Ok(bytes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample;
    use super::*;

    #[test]
    fn keeps_the_colour_profile_in_every_format() {
        let mut profile = vec![7; 3000];
        profile[16..20].copy_from_slice(b"RGB ");
        for alpha in [false, true] {
            let image = Pixels { profile: Some(profile.clone()), ..sample(40, 30, alpha) };
            for (bytes, kind) in [(image.to_jpeg(80).unwrap(), Kind::Jpeg), (image.to_png().unwrap(), Kind::Png), (image.to_webp(80, false).unwrap(), Kind::Webp), (image.to_webp(80, true).unwrap(), Kind::Webp)] {
                let back = read(&bytes, kind).unwrap();
                assert!(back.profile.as_ref() == Some(&profile), "{kind:?} {alpha}");
                assert_eq!(back.channels == 4, alpha && kind != Kind::Jpeg, "{kind:?}");
            }
        }
        // The one of a printer does not go with these colours.
        profile[16..20].copy_from_slice(b"CMYK");
        let image = Pixels { profile: Some(profile), ..sample(40, 30, false) };
        assert!(read(&image.to_jpeg(80).unwrap(), Kind::Jpeg).unwrap().profile.is_none());
    }

    #[test]
    fn writes_gray_images() {
        let image = Pixels { width: 16, height: 16, channels: 1, data: (0..=255).collect(), profile: None };
        assert_eq!(read(&image.to_png().unwrap(), Kind::Png).unwrap().data.len() % 256, 0);
        assert_eq!(read(&image.to_jpeg(90).unwrap(), Kind::Jpeg).unwrap().channels, 1);
        assert_eq!(read(&image.to_webp(90, true).unwrap(), Kind::Webp).unwrap().data[30], 10);
        assert_eq!(image.resized(8, 8).unwrap().data.len(), 64);
    }
}
