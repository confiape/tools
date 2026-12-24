//! Part of a video as an animated GIF. Each picture only has what changed since
//! the one before, with its own colors.

use std::io::{BufWriter, Write};

use gif::{DisposalMethod, Encoder, Frame, Repeat};
use serde::{Deserialize, Serialize};

use super::decode::{self, Picture, Pictures};
use super::{Range, matrix, show_time};
use crate::error::{Error, Result};
use crate::files::{Input, Job, Made, names, unwritable};

pub const MAX_WIDTH: u32 = 1280;
pub const MAX_FRAMES: u32 = 900;
const MAX_BYTES: u64 = 100_000_000;
/// The last color means that the point stays as it was.
const COLORS: usize = 255;
/// Changes smaller than this, added over the three colors, are noise of the video.
const NOISE: i32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Options {
    pub range: Range,
    /// The height follows. Never bigger than the video.
    pub width: u32,
    /// Pictures in each second.
    pub rate: u32,
}

/// How big the GIF can be, in bytes: with little that moves, and with a lot.
/// Measured with real videos of several sites.
pub fn estimate(width: u32, height: u32, frames: u32) -> (u64, u64) {
    let points = f64::from(width) * f64::from(height);
    let rest = f64::from(frames.saturating_sub(1));
    ((points * (0.5 + 0.06 * rest)) as u64, (points * (0.9 + 0.5 * rest)) as u64)
}

pub fn frames(length: f64, rate: u32) -> u32 {
    (length * f64::from(rate) - 0.001).ceil().clamp(1.0, 1e9) as u32
}

struct Writer {
    encoder: Encoder<Box<dyn Write>>,
    size: (usize, usize),
    /// What is on the screen.
    shown: Vec<u8>,
    /// The picture that is not written yet, because it is not known until when it lasts,
    /// and since when it is shown, in hundredths of a second.
    waiting: Option<(Frame<'static>, u32)>,
}

pub fn make(options: &Options, input: &Input, job: &Job) -> Result<Made> {
    let Range { start, end } = options.range;
    let rate = options.rate.clamp(1, 50);
    let before = input.open()?.metadata().map_or(0, |info| info.len());
    let quarters = matrix::read(&mut input.open()?).map_or(0, |matrix| matrix.quarters());
    let mut pictures = Pictures::open(input, start, job)?;
    let end = end.or(pictures.duration()).ok_or_else(|| Error::new("Escribe el final: este archivo no dice cuánto dura"))?;
    if end <= start {
        return Err(Error::new(if options.range.end.is_some() { "El final tiene que estar después del inicio" } else { "El inicio está después del final del video" }));
    }
    let count = frames(end - start, rate);
    if count > MAX_FRAMES {
        return Err(Error::new(format!("Son {count} imágenes y el máximo es {MAX_FRAMES}. Acorta la parte o baja las imágenes por segundo.")));
    }
    let when = |at: u32| start + f64::from(at) / f64::from(rate);
    // The time of each picture in the GIF, which has no more precision than this.
    let hundredths = |at: u32| at * 100 / rate;

    let (file, path) = job.create(&names::derived(&input.name, "", "gif"))?;
    let mut out: Option<Writer> = None;
    let mut file = Some(file);
    let mut last: Option<Picture> = None;
    let mut done = 0;
    let mut finish = |picture: &Picture, at: u32| -> Result<()> {
        let writer = match &mut out {
            Some(writer) => writer,
            None => {
                let shown = if quarters % 2 == 1 { (picture.height, picture.width) } else { (picture.width, picture.height) };
                let width = (options.width.clamp(16, MAX_WIDTH) as usize).min(shown.0);
                let height = (width * shown.1).div_ceil(shown.0).clamp(1, 4096);
                let file = file.take().ok_or_else(|| Error::new("El GIF ya estaba empezado"))?;
                out.insert(Writer::new(Box::new(BufWriter::new(file)), (width, height))?)
            }
        };
        let (width, height) = writer.size;
        let drawn = if quarters % 2 == 1 { (height, width) } else { (width, height) };
        let (pixels, _) = decode::turn(picture.draw(drawn.0, drawn.1), drawn, quarters);
        writer.add(&pixels, hundredths(at))
    };
    while done < count {
        let next = pictures.next(job)?;
        let limit = next.as_ref().map_or(f64::MAX, |picture| picture.time);
        if let Some(picture) = &last {
            // This one is on the screen until the next one.
            while done < count && when(done) < limit - 0.0005 {
                finish(picture, done)?;
                done += 1;
            }
        } else if next.is_none() {
            return Err(Error::new(format!("«{}» no tiene imágenes desde {}", input.name, show_time(start))));
        }
        job.progress(done.into(), count.into(), if done == 0 { "Buscando el inicio" } else { "" })?;
        // A video that ends before does not hold its last picture.
        if next.is_none() || (done == 0 && last.is_none() && limit > end) {
            break;
        }
        last = next;
        if std::fs::metadata(&path).is_ok_and(|info| info.len() > MAX_BYTES) {
            return Err(Error::new("El GIF pasa de 100 MB. Baja el ancho, las imágenes por segundo o la duración."));
        }
    }
    let Some(writer) = out else {
        return Err(Error::new(format!("«{}» no tiene imágenes en esa parte", input.name)));
    };
    let (width, height) = writer.size;
    writer.finish(hundredths(done))?;
    let after = std::fs::metadata(&path).map_or(0, |info| info.len());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let notes = vec![format!("{width} × {height}, {} a {rate} imágenes por segundo", show_time(f64::from(done) / f64::from(rate)))];
    Ok(Made { name, count: 1, before, after, notes })
}

fn failed(error: gif::EncodingError) -> Error {
    match error {
        gif::EncodingError::Io(error) => unwritable(&error),
        error => Error::new(format!("No se pudo hacer el GIF: {error}")),
    }
}

impl Writer {
    fn new(out: Box<dyn Write>, size: (usize, usize)) -> Result<Self> {
        let mut encoder = Encoder::new(out, size.0 as u16, size.1 as u16, &[]).map_err(failed)?;
        encoder.set_repeat(Repeat::Infinite).map_err(failed)?;
        Ok(Self { encoder, size, shown: Vec::new(), waiting: None })
    }

    /// Shows this image from a time.
    fn add(&mut self, pixels: &[u8], time: u32) -> Result<()> {
        let (width, height) = self.size;
        let is_first = self.shown.is_empty();
        let has_changed = |at: usize| is_first || {
            let (new, old) = (&pixels[at * 3..][..3], &self.shown[at * 3..][..3]);
            new.iter().zip(old).map(|(new, old)| (i32::from(*new) - i32::from(*old)).abs()).sum::<i32>() > NOISE
        };
        // The part in which there is something new.
        let (mut left, mut right, mut top, mut bottom) = (width, 0, height, 0);
        let changed: Vec<bool> = (0..width * height).map(has_changed).collect();
        for (at, _) in changed.iter().enumerate().filter(|(_, changed)| **changed) {
            let (x, y) = (at % width, at / width);
            (left, right, top, bottom) = (left.min(x), right.max(x + 1), top.min(y), y + 1);
        }
        if right == 0 {
            return Ok(());
        }
        let mut colors = Vec::with_capacity((right - left) * (bottom - top) * 4);
        let inside = || (top..bottom).flat_map(|y| (left..right).map(move |x| y * width + x));
        for at in inside().filter(|&at| changed[at]) {
            colors.extend([pixels[at * 3], pixels[at * 3 + 1], pixels[at * 3 + 2], 255]);
        }
        let palette = Palette::new(&colors);
        let mut new = colors.as_chunks::<4>().0.iter();
        let buffer: Vec<u8> = inside().map(|at| if changed[at] { palette.find(new.next().expect("one for each change")) } else { COLORS as u8 }).collect();
        if is_first {
            self.shown = pixels.to_vec();
        } else {
            for at in inside().filter(|&at| changed[at]) {
                self.shown[at * 3..][..3].copy_from_slice(&pixels[at * 3..][..3]);
            }
        }
        let mut table = palette.table;
        table.resize((COLORS + 1) * 3, 0);
        let frame = Frame {
            left: left as u16,
            top: top as u16,
            width: (right - left) as u16,
            height: (bottom - top) as u16,
            transparent: (!is_first).then_some(COLORS as u8),
            palette: Some(table),
            buffer: buffer.into(),
            dispose: DisposalMethod::Keep,
            ..Frame::default()
        };
        self.write_waiting(time)?;
        self.waiting = Some((frame, time));
        Ok(())
    }

    fn write_waiting(&mut self, until: u32) -> Result<()> {
        if let Some((mut frame, since)) = self.waiting.take() {
            frame.delay = (until - since).min(u16::MAX.into()) as u16;
            self.encoder.write_frame(&frame).map_err(failed)?;
        }
        Ok(())
    }

    fn finish(mut self, time: u32) -> Result<()> {
        self.write_waiting(time)?;
        let mut out = self.encoder.into_inner().map_err(failed)?;
        out.flush().map_err(|error| unwritable(&error))
    }
}

struct Palette {
    table: Vec<u8>,
    exact: Vec<[u8; 4]>,
    near: Option<color_quant::NeuQuant>,
}

impl Palette {
    fn new(colors: &[u8]) -> Self {
        // From 1 to 30. A higher one looks at fewer points.
        let speed = (colors.len() / 4 / 20_000).clamp(1, 10) as i32;
        let mut exact: Vec<[u8; 4]> = Vec::new();
        for color in colors.as_chunks::<4>().0 {
            if let Err(at) = exact.binary_search(color) {
                if exact.len() == COLORS {
                    let near = color_quant::NeuQuant::new(speed, COLORS, colors);
                    return Self { table: near.color_map_rgb(), exact: Vec::new(), near: Some(near) };
                }
                exact.insert(at, *color);
            }
        }
        Self { table: exact.iter().flat_map(|color| [color[0], color[1], color[2]]).collect(), exact, near: None }
    }

    fn find(&self, color: &[u8; 4]) -> u8 {
        match &self.near {
            Some(near) => near.index_of(color) as u8,
            None => self.exact.binary_search(color).unwrap_or(0) as u8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_images() {
        assert_eq!((frames(2.0, 10), frames(0.05, 10), frames(1.01, 10), frames(60.0, 15)), (20, 1, 11, 900));
        let (least, most) = estimate(480, 270, 50);
        assert!(least < most && most < 10_000_000);
    }

    #[test]
    fn writes_only_what_changes() {
        let folder = crate::files::disk::tests::Scratch::new();
        let path = folder.0.join("a.gif");
        let mut writer = Writer::new(Box::new(std::fs::File::create(&path).unwrap()), (40, 30)).unwrap();
        // More colors than a GIF has.
        let mut image: Vec<u8> = (0..40 * 30).flat_map(|at| [(at % 251) as u8, (at / 5) as u8, 40]).collect();
        writer.add(&image, 0).unwrap();
        writer.add(&image, 10).unwrap();
        for (x, y) in [(5, 6), (9, 8)] {
            image[(y * 40 + x) * 3..][..3].copy_from_slice(&[255, 0, 255]);
        }
        writer.add(&image, 20).unwrap();
        writer.finish(33).unwrap();

        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options.read_info(std::fs::File::open(&path).unwrap()).unwrap();
        let first = decoder.read_next_frame().unwrap().unwrap().clone();
        assert_eq!((first.width, first.height, first.delay), (40, 30, 20));
        assert!(first.buffer.chunks(4).zip(image.chunks(3)).take(200).all(|(new, old)| new[0].abs_diff(old[0]) < 24 && new[3] == 255));
        let second = decoder.read_next_frame().unwrap().unwrap().clone();
        assert_eq!((second.left, second.top, second.width, second.height, second.delay), (5, 6, 5, 3, 13));
        assert_eq!(second.buffer.chunks(4).filter(|point| point[3] == 255).count(), 2);
        assert_eq!(&second.buffer[..4], [255, 0, 255, 255]);
        assert!(decoder.read_next_frame().unwrap().is_none());
    }
}
