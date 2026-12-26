//! Draws pages as images, for files or for the screen.

use std::io::Write;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use hayro_syntax::Pdf;
use hayro_syntax::page::Page;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::files::picture::pixels::Pixels;
use crate::files::{Input, Job, Made, names, unwritable};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Jpeg,
    Png,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Options {
    pub pages: Vec<usize>,
    /// Pixels for each inch of the page.
    pub density: u32,
    pub format: Format,
}

/// Some documents have pages of several metres.
const MAX_SIDE: f32 = 16_000.0;
const MAX_PIXELS: f32 = if cfg!(target_os = "android") { 40e6 } else { 100e6 };
/// For the screen, where the window has all the pixels in memory: 36 MB at most.
const MAX_SHOWN_PIXELS: f32 = 12e6;
/// The fonts of the last pages stay in memory.
const PAGES_WITH_CACHE: usize = 20;

/// A page to look at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// How many the document has.
    pub pages: usize,
    #[serde(with = "as_text")]
    pub png: Arc<[u8]>,
}

/// The messages of the worker are text, where a list of numbers would take three times more.
mod as_text {
    use std::sync::Arc;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &Arc<[u8]>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<[u8]>, D::Error> {
        STANDARD.decode(String::deserialize(deserializer)?).map(Into::into).map_err(D::Error::custom)
    }
}

/// The page with this number, from 0, and this width in pixels, or less if it would be too big.
pub fn show(pdf: &Pdf, number: usize, width: u32) -> Result<Shown> {
    let page = pdf.pages().get(number).ok_or_else(|| Error::new("El PDF cambió: vuelve a elegirlo"))?;
    let size = size_of(page, number)?;
    let scale = (width.max(1) as f32 / size.0).min(largest(size, MAX_SHOWN_PIXELS));
    let image = draw(page, size, scale, &RenderCache::new(), &InterpreterSettings::default());
    Ok(Shown { pages: pdf.pages().len(), png: image.to_quick_png()?.into() })
}

fn size_of(page: &Page, number: usize) -> Result<(f32, f32)> {
    let (width, height) = page.render_dimensions();
    if width >= 0.1 && height >= 0.1 { Ok((width, height)) } else { Err(Error::new(format!("La página {} no tiene un tamaño válido", number + 1))) }
}

/// Scale that gives the biggest image allowed.
fn largest((width, height): (f32, f32), pixels: f32) -> f32 {
    (MAX_SIDE / width.max(height)).min((pixels / (width * height)).sqrt())
}

fn draw<'a>(page: &'a Page<'a>, (width, height): (f32, f32), scale: f32, cache: &RenderCache<'a>, settings: &InterpreterSettings) -> Pixels {
    // Whole pixels: the size of the page rarely is.
    let side = |length: f32| ((length * scale).round().max(1.0) + 0.01) / length;
    let drawn = hayro::render(page, cache, settings, &RenderSettings::default(), &PixmapSettings { x_scale: side(width), y_scale: side(height), bg_color: WHITE });
    let (width, height) = (u32::from(drawn.width()), u32::from(drawn.height()));
    let mut data = Vec::with_capacity(width as usize * height as usize * 3);
    // The background is opaque, so the fourth byte says nothing.
    data.extend(drawn.data_as_u8_slice().as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]));
    Pixels { width, height, channels: 3, data, profile: None }
}

pub fn run(options: &Options, pdf: &Pdf, input: &Input, job: &Job) -> Result<Made> {
    let digits = pdf.pages().len().to_string().len();
    let mut made = Made { before: super::size(pdf), ..Made::default() };
    let settings = InterpreterSettings::default();
    let mut reduced = 0;
    for chunk in options.pages.chunks(PAGES_WITH_CACHE) {
        let cache = RenderCache::new();
        for &number in chunk {
            job.progress(made.count as u64, options.pages.len() as u64, &format!("Página {} ({} de {})", number + 1, made.count + 1, options.pages.len()))?;
            let page = &pdf.pages()[number];
            let size = size_of(page, number)?;
            let wanted = options.density as f32 / 72.0;
            let scale = wanted.min(largest(size, MAX_PIXELS));
            reduced += usize::from(scale < wanted);
            let image = draw(page, size, scale, &cache, &settings);
            let (bytes, extension) = match options.format {
                Format::Jpeg => (image.to_jpeg(90)?, "jpg"),
                Format::Png => (image.to_png_with(0)?, "png"),
            };
            let (mut file, path) = job.create(&names::derived(&input.name, &format!(" - página {:0digits$}", number + 1), extension))?;
            file.write_all(&bytes).map_err(|error| unwritable(&error))?;
            if made.count == 0 {
                made.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            }
            made.count += 1;
            made.after += bytes.len() as u64;
        }
    }
    if reduced > 0 {
        made.notes.push(format!("Páginas muy grandes, que salieron con menos resolución que la pedida: {reduced}"));
    }
    Ok(made)
}
