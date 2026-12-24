//! Draws pages as images.

use std::io::Write;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use hayro_syntax::Pdf;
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
/// The fonts of the last pages stay in memory.
const PAGES_WITH_CACHE: usize = 20;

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
            let (width, height) = page.render_dimensions();
            if !(width >= 0.1 && height >= 0.1) {
                return Err(Error::new(format!("La página {} no tiene un tamaño válido", number + 1)));
            }
            let wanted = options.density as f32 / 72.0;
            let scale = wanted.min(MAX_SIDE / width.max(height)).min((MAX_PIXELS / (width * height)).sqrt());
            reduced += usize::from(scale < wanted);
            // Whole pixels: the size of the page rarely is.
            let side = |length: f32| ((length * scale).round().max(1.0) + 0.01) / length;
            let drawn = hayro::render(page, &cache, &settings, &RenderSettings::default(), &PixmapSettings { x_scale: side(width), y_scale: side(height), bg_color: WHITE });
            let (width, height) = (u32::from(drawn.width()), u32::from(drawn.height()));
            let mut data = Vec::with_capacity(width as usize * height as usize * 3);
            // The background is opaque, so the fourth byte says nothing.
            data.extend(drawn.data_as_u8_slice().as_chunks::<4>().0.iter().flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]));
            drop(drawn);
            let image = Pixels { width, height, channels: 3, data, profile: None };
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
