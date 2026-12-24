//! Two small neural networks of PaddleOCR (PP-OCRv6 tiny): one finds the lines
//! of an image and the other one reads each of them. `scripts/ocr-models.py`
//! makes the files in `data/ocr` from the official ones.

use std::f32::consts::{FRAC_PI_2, PI};

use rten::{Model, ModelOptions, ValueOrView, op_registry};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};

use crate::error::Result;
use crate::files::Job;
use image::imageops::{FilterType, resize};
use image::{Rgb, RgbImage};

type Failure = Box<dyn std::error::Error>;
type Point = (f32, f32);

/// Height of a line for the reader.
const HEIGHT: usize = 48;
const MAX_LINES: usize = 3000;

pub struct Engine {
    finder: Model,
    reader: Model,
    /// The first class means that there is nothing, and these are the next ones.
    letters: Vec<char>,
}

/// Line of text, and the space that it takes.
#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Corners from the start of the text, clockwise.
type Region = [Point; 4];

impl Engine {
    pub fn new() -> std::result::Result<Self, Failure> {
        // Only what these networks use, so the rest does not go in the program.
        let options = || {
            ModelOptions::with_ops(op_registry!(
                Add,
                AveragePool,
                BatchNormalization,
                Cast,
                Concat,
                Conv,
                ConvTranspose,
                Div,
                Erf,
                GlobalAveragePool,
                HardSigmoid,
                Identity,
                MatMul,
                MaxPool,
                Mul,
                ReduceMean,
                Relu,
                Resize,
                Sigmoid,
                Softmax,
                Squeeze,
                Transpose,
                Unsqueeze
            ))
        };
        Ok(Self {
            finder: options().load_static_slice(include_bytes!("../../../data/ocr/finder.onnx"))?,
            reader: options().load_static_slice(include_bytes!("../../../data/ocr/reader.onnx"))?,
            letters: include_str!("../../../data/ocr/letters.txt").chars().collect(),
        })
    }

    pub fn read(&self, image: &RgbImage, job: &Job) -> Result<Vec<Line>> {
        let broken = |error: Failure| {
            eprintln!("ocr: {error}");
            crate::error::Error::new("No se pudo leer el texto de la imagen")
        };
        job.progress(0, 0, "Buscando el texto")?;
        let regions = self.find(image).map_err(broken)?;
        let mut lines = Vec::new();
        for (at, corners) in regions.iter().enumerate() {
            job.progress(at as u64, regions.len() as u64, "Leyendo")?;
            let (text, confidence) = self.read_line(&straighten(image, corners)).map_err(broken)?;
            if confidence < 0.5 || text.trim().is_empty() {
                continue;
            }
            let least = |axis: fn(&Point) -> f32| corners.iter().map(axis).fold(f32::MAX, f32::min);
            let most = |axis: fn(&Point) -> f32| corners.iter().map(axis).fold(f32::MIN, f32::max);
            lines.push(Line { text, left: least(|point| point.0), right: most(|point| point.0), top: least(|point| point.1), bottom: most(|point| point.1) });
        }
        Ok(lines)
    }

    fn find(&self, image: &RgbImage) -> std::result::Result<Vec<Region>, Failure> {
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const DEVIATION: [f32; 3] = [0.229, 0.224, 0.225];
        /// From this probability, a point is of a text. A whole one needs more.
        const POINT: f32 = 0.3;
        const TEXT: f32 = 0.5;
        let (width, height) = image.dimensions();
        let scale = scale(width, height);
        let round = |size: u32| ((size as f32 * scale / 32.0).round().max(1.0) as u32) * 32;
        let (small_width, small_height) = (round(width), round(height));
        let small = resize(image, small_width, small_height, FilterType::Triangle);
        // Blue goes first.
        let input = NdTensor::from_fn([1, 3, small_height as usize, small_width as usize], |[_, channel, y, x]| (f32::from(small.get_pixel(x as u32, y as u32).0[2 - channel]) / 255.0 - MEAN[channel]) / DEVIATION[channel]);
        drop(small);
        let map: NdTensor<f32, 4> = self.finder.run_one(ValueOrView::from(input.view()), None)?.try_into()?;
        let (rows, columns) = (map.size(2), map.size(3));
        let map = map.view();
        let chance = |at: usize| map[[0, 0, at / columns, at % columns]];
        let (x_scale, y_scale) = (width as f32 / columns as f32, height as f32 / rows as f32);
        let mut regions = Vec::new();
        let mut seen = vec![false; rows * columns];
        for start in 0..rows * columns {
            if seen[start] || chance(start) <= POINT {
                continue;
            }
            // All the points that touch this one.
            seen[start] = true;
            let (mut pending, mut edge) = (vec![start], Vec::new());
            let (mut sum, mut count) = (0.0, 0);
            while let Some(at) = pending.pop() {
                let (y, x) = (at / columns, at % columns);
                sum += chance(at);
                count += 1;
                let mut is_edge = false;
                for (dy, dx) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (-1, 1), (1, -1), (1, 1)] {
                    let near = y.checked_add_signed(dy).filter(|y| *y < rows).zip(x.checked_add_signed(dx).filter(|x| *x < columns)).map(|(y, x)| y * columns + x);
                    let Some(near) = near.filter(|&near| chance(near) > POINT) else {
                        is_edge = true;
                        continue;
                    };
                    if !seen[near] {
                        seen[near] = true;
                        pending.push(near);
                    }
                }
                if is_edge {
                    edge.push((x as f32, y as f32));
                }
            }
            if count < 8 || sum / (count as f32) < TEXT {
                continue;
            }
            let Some((center, size, angle)) = smallest_box(&mut edge) else { continue };
            let (wide, high) = (size.0 + 1.0, size.1 + 1.0);
            if wide.min(high) < 3.0 {
                continue;
            }
            // The network marks the middle of the letters. This is how much they stick out.
            let grow = wide * high * 1.5 / (2.0 * (wide + high));
            let (wide, high) = (wide / 2.0 + grow, high / 2.0 + grow);
            let (sin, cos) = angle.sin_cos();
            let corner = |x: f32, y: f32| ((center.0 + 0.5 + x * cos - y * sin) * x_scale, (center.1 + 0.5 + x * sin + y * cos) * y_scale);
            regions.push([corner(-wide, -high), corner(wide, -high), corner(wide, high), corner(-wide, high)]);
            if regions.len() == MAX_LINES {
                break;
            }
        }
        Ok(regions)
    }

    fn read_line(&self, strip: &RgbImage) -> std::result::Result<(String, f32), Failure> {
        const LEAST: usize = 160;
        const MOST: usize = 3200;
        let width = ((strip.width() as f32 * HEIGHT as f32 / strip.height() as f32).ceil() as usize).clamp(HEIGHT, MOST);
        let strip = resize(strip, width as u32, HEIGHT as u32, FilterType::Triangle);
        let input = NdTensor::from_fn([1, 3, HEIGHT, width.max(LEAST)], |[_, channel, y, x]| if x < width { f32::from(strip.get_pixel(x as u32, y as u32).0[2 - channel]) / 127.5 - 1.0 } else { 0.0 });
        let output: NdTensor<f32, 3> = self.reader.run_one(ValueOrView::from(input.view()), None)?.try_into()?;
        let steps: NdTensorView<f32, 3> = output.view();
        let (mut text, mut last, mut sum, mut count) = (String::new(), 0, 0.0, 0);
        for step in 0..steps.size(1) {
            let (mut best, mut chance) = (0, f32::MIN);
            for letter in 0..steps.size(2) {
                let value = steps[[0, step, letter]];
                if value > chance {
                    (best, chance) = (letter, value);
                }
            }
            // The same one in several steps is one letter.
            if best != last && best != 0 {
                text.extend(self.letters.get(best - 1));
                sum += chance;
                count += 1;
            }
            last = best;
        }
        Ok((text, if count == 0 { 0.0 } else { sum / count as f32 }))
    }
}

/// How much smaller, or bigger, the image is made to find the lines.
fn scale(width: u32, height: u32) -> f32 {
    const MOST_POINTS: f32 = 4_000_000.0;
    let (width, height) = (width as f32, height as f32);
    let (short, long) = (width.min(height), width.max(height));
    // A long one, such as a whole conversation, is not made so small.
    let long = long.min(short * 2.0);
    let side = (long / 2.0).clamp(1280.0, 2048.0);
    (side / long).min(2.0).min((MOST_POINTS / (width * height)).sqrt())
}

/// The smallest rectangle around some points: its center, its size with the longest side first, and its angle.
fn smallest_box(points: &mut Vec<Point>) -> Option<(Point, Point, f32)> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    let cross = |o: Point, a: Point, b: Point| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let half = |points: &mut dyn Iterator<Item = Point>| {
        let mut hull: Vec<Point> = Vec::new();
        for point in points {
            while hull.len() > 1 && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0 {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
        hull
    };
    let mut hull = half(&mut points.iter().copied());
    hull.extend(half(&mut points.iter().rev().copied()));
    if hull.len() < 3 {
        return None;
    }
    let mut best = None;
    let mut least = f32::MAX;
    for (at, a) in hull.iter().enumerate() {
        let b = hull[(at + 1) % hull.len()];
        let angle = (b.1 - a.1).atan2(b.0 - a.0);
        let (sin, cos) = angle.sin_cos();
        let (mut low, mut high) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for point in &hull {
            let (x, y) = (point.0 * cos + point.1 * sin, point.1 * cos - point.0 * sin);
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let size = (high.0 - low.0, high.1 - low.1);
        if size.0 * size.1 < least {
            least = size.0 * size.1;
            let middle = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
            best = Some(((middle.0 * cos - middle.1 * sin, middle.0 * sin + middle.1 * cos), size, angle));
        }
    }
    let (center, mut size, mut angle) = best?;
    // The text goes to the right, or down when the box is much taller than wide.
    while angle > PI / 4.0 {
        angle -= FRAC_PI_2;
        size = (size.1, size.0);
    }
    while angle <= -PI / 4.0 {
        angle += FRAC_PI_2;
        size = (size.1, size.0);
    }
    if size.1 > size.0 * 1.5 {
        angle += FRAC_PI_2;
        size = (size.1, size.0);
    }
    Some((center, size, angle))
}

/// The content of a region as a horizontal strip.
fn straighten(image: &RgbImage, corners: &Region) -> RgbImage {
    let distance = |a: Point, b: Point| (a.0 - b.0).hypot(a.1 - b.1).round().max(1.0);
    let (width, height) = (distance(corners[0], corners[1]), distance(corners[0], corners[3]));
    let at = |x: i64, y: i64| image.get_pixel(x.clamp(0, i64::from(image.width()) - 1) as u32, y.clamp(0, i64::from(image.height()) - 1) as u32).0;
    RgbImage::from_fn(width as u32, height as u32, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / width, (y as f32 + 0.5) / height);
        let place = |axis: fn(Point) -> f32| axis(corners[0]) + (axis(corners[1]) - axis(corners[0])) * u + (axis(corners[3]) - axis(corners[0])) * v - 0.5;
        let (x, y) = (place(|corner| corner.0), place(|corner| corner.1));
        let (left, top) = (x.floor(), y.floor());
        let (dx, dy) = (x - left, y - top);
        let (left, top) = (left as i64, top as i64);
        let near = [at(left, top), at(left + 1, top), at(left, top + 1), at(left + 1, top + 1)];
        Rgb(std::array::from_fn(|channel| {
            let value = |index: usize| f32::from(near[index][channel]);
            ((value(0) * (1.0 - dx) + value(1) * dx) * (1.0 - dy) + (value(2) * (1.0 - dx) + value(3) * dx) * dy).round() as u8
        }))
    })
}
