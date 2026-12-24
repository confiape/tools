//! Pictures and sound of a video or audio file, one after another, with the
//! decoders that the system already has: GStreamer on Linux, Media Foundation
//! on Windows and MediaCodec on Android. Nothing here is a decoder.

#[cfg(target_os = "android")]
#[path = "android.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

use crate::error::{Error, Result};
use crate::files::Input;
#[cfg(not(windows))]
use crate::files::Job;

pub use system::{Pictures, Sounds};

/// Without anything new for this long, the system is not going to answer.
#[cfg(not(windows))]
const STALL: std::time::Duration = std::time::Duration::from_secs(30);
/// Longest side of a picture that is read.
const MAX_SIDE: usize = 8192;

/// Values of one component of a picture: where they start, how far apart are
/// two rows, and two values of a row. All in bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub start: usize,
    pub stride: usize,
    pub step: usize,
}

/// How the brightness and the two colours become red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    /// Parts of red and blue in the brightness.
    pub red: f32,
    pub blue: f32,
    /// Uses the 256 values, and not only from 16 to 235.
    pub full: bool,
}

pub const BT601: Color = Color { red: 0.299, blue: 0.114, full: false };
pub const BT709: Color = Color { red: 0.2126, blue: 0.0722, full: false };
pub const BT2020: Color = Color { red: 0.2627, blue: 0.0593, full: false };

impl Color {
    /// For the videos that do not say it.
    pub fn usual(height: usize) -> Self {
        if height >= 720 { BT709 } else { BT601 }
    }
}

/// Picture as the decoders give it: one value of brightness for each point,
/// and two of colour for every four points.
#[derive(Debug, Clone)]
pub struct Picture {
    /// In seconds.
    pub time: f64,
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
    pub planes: [Plane; 3],
    pub color: Color,
}

impl Picture {
    /// Fails when the planes do not fit in the data, so nothing later reads out of it.
    pub fn new(time: f64, (width, height): (usize, usize), data: Vec<u8>, planes: [Plane; 3], color: Color) -> Result<Self> {
        let fits = |plane: &Plane, width: usize, height: usize| {
            let last = (height - 1).checked_mul(plane.stride)?.checked_add((width - 1).checked_mul(plane.step)?)?.checked_add(plane.start)?;
            (last < data.len()).then_some(())
        };
        let is_sane = (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height);
        let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
        if !is_sane || fits(&planes[0], width, height).is_none() || planes[1..].iter().any(|plane| fits(plane, half_width, half_height).is_none()) {
            return Err(Error::new("El sistema dio una imagen con un tamaño que no se admite"));
        }
        Ok(Self { time, width, height, data, planes, color })
    }

    /// The planes of the usual orders, with rows of `stride` bytes and `rows` rows of brightness.
    /// With `wide`, each value takes two bytes and the second one is the important one.
    pub fn half_joined(stride: usize, rows: usize, wide: bool) -> [Plane; 3] {
        let (low, size) = if wide { (1, 2) } else { (0, 1) };
        let colors = stride * rows;
        [Plane { start: low, stride, step: size }, Plane { start: colors + low, stride, step: size * 2 }, Plane { start: colors + size + low, stride, step: size * 2 }]
    }

    #[cfg_attr(windows, allow(dead_code))]
    pub fn apart(stride: usize, rows: usize, color_stride: usize) -> [Plane; 3] {
        let first = stride * rows;
        [Plane { start: 0, stride, step: 1 }, Plane { start: first, stride: color_stride, step: 1 }, Plane { start: first + color_stride * rows.div_ceil(2), stride: color_stride, step: 1 }]
    }

    /// Red, green and blue of each point, in another size. Each point is the
    /// average of the ones that it covers, so it is for making it smaller.
    pub fn draw(&self, width: usize, height: usize) -> Vec<u8> {
        let shrink = |plane: &Plane, from_width: usize, from_height: usize| -> Vec<f32> {
            let bounds = |at: usize, to: usize, from: usize| {
                let first = at * from / to;
                (first, ((at + 1) * from / to).max(first + 1))
            };
            let columns: Vec<_> = (0..width).map(|x| bounds(x, width, from_width)).collect();
            let mut out = Vec::with_capacity(width * height);
            let mut sums = vec![0_u32; width];
            for y in 0..height {
                sums.fill(0);
                let (top, bottom) = bounds(y, height, from_height);
                for row in top..bottom {
                    let row = &self.data[plane.start + row * plane.stride..];
                    for (sum, &(left, right)) in sums.iter_mut().zip(&columns) {
                        for x in left..right {
                            *sum += u32::from(row[x * plane.step]);
                        }
                    }
                }
                out.extend(sums.iter().zip(&columns).map(|(&sum, (left, right))| sum as f32 / ((right - left) * (bottom - top)) as f32));
            }
            out
        };
        let light = shrink(&self.planes[0], self.width, self.height);
        let [u, v] = [1, 2].map(|at| shrink(&self.planes[at], self.width.div_ceil(2), self.height.div_ceil(2)));
        let Color { red, blue, full } = self.color;
        let green = 1.0 - red - blue;
        let (base, light_scale, color_scale) = if full { (0.0, 1.0, 1.0) } else { (16.0, 255.0 / 219.0, 255.0 / 224.0) };
        let mut out = Vec::with_capacity(width * height * 3);
        for ((light, u), v) in light.iter().zip(&u).zip(&v) {
            let light = (light - base) * light_scale;
            let (u, v) = ((u - 128.0) * color_scale, (v - 128.0) * color_scale);
            let r = light + 2.0 * (1.0 - red) * v;
            let b = light + 2.0 * (1.0 - blue) * u;
            let g = (light - red * r - blue * b) / green;
            // The conversion keeps the values between 0 and 255.
            out.extend([r, g, b].map(|value| value.round() as u8));
        }
        out
    }
}

/// Turns an image a number of quarters to the right.
pub fn turn(pixels: Vec<u8>, (width, height): (usize, usize), quarters: u8) -> (Vec<u8>, (usize, usize)) {
    let place: Box<dyn Fn(usize, usize) -> (usize, usize)> = match quarters % 4 {
        0 => return (pixels, (width, height)),
        1 => Box::new(|x, y| (y, height - 1 - x)),
        2 => Box::new(|x, y| (width - 1 - x, height - 1 - y)),
        _ => Box::new(|x, y| (width - 1 - y, x)),
    };
    let size = if quarters % 2 == 1 { (height, width) } else { (width, height) };
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..size.1 {
        for x in 0..size.0 {
            let (x, y) = place(x, y);
            out.extend_from_slice(&pixels[(y * width + x) * 3..][..3]);
        }
    }
    (out, size)
}

/// Piece of sound: values from -1 to 1, one of each channel in turn.
#[derive(Debug, Clone, Default)]
pub struct Sound {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl Sound {
    /// The same with two channels at most. The order of the channels is the usual one:
    /// front ones, center, bass and the ones behind.
    pub fn stereo(self) -> Self {
        let channels = usize::from(self.channels);
        if channels <= 2 {
            return self;
        }
        const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let weights: Vec<(f32, f32)> = (0..channels)
            .map(|at| match at {
                0 => (1.0, 0.0),
                1 => (0.0, 1.0),
                2 if channels != 4 => (SIDE, SIDE),
                3 if channels > 5 => (0.0, 0.0),
                at if (at % 2 == 0) == (channels % 2 == 0) => (SIDE, 0.0),
                _ => (0.0, SIDE),
            })
            .collect();
        let most = weights.iter().map(|weight| weight.0).sum::<f32>().max(weights.iter().map(|weight| weight.1).sum());
        let mix = |values: &[f32], side: fn(&(f32, f32)) -> f32| values.iter().zip(&weights).map(|(value, weight)| value * side(weight)).sum::<f32>() / most;
        let samples = self.samples.chunks_exact(channels).flat_map(|values| [mix(values, |weight| weight.0), mix(values, |weight| weight.1)]).collect();
        Self { channels: 2, samples, ..self }
    }
}

/// Waits for something from the system. Media Foundation waits on its own. `step` waits a little, and gives None while there is nothing.
#[cfg(not(windows))]
fn wait<T>(job: &Job, mut step: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let start = std::time::Instant::now();
    loop {
        if let Some(value) = step()? {
            return Ok(value);
        }
        job.check()?;
        if start.elapsed() > STALL {
            return Err(Error::new("El sistema dejó de responder al leer el archivo. Puede estar dañado."));
        }
    }
}

/// When the system has the decoder but the content is not right.
fn damaged(input: &Input) -> Error {
    Error::new(format!("«{}» está dañado, o su formato no se admite", input.name))
}

fn without(what: &str, input: &Input) -> Error {
    Error::new(format!("«{}» no tiene {what}", input.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_colors_of_every_order() {
        // Red in BT.601: 81, 90, 240.
        let apart = [vec![81; 16], vec![90; 4], vec![240; 4]].concat();
        let joined = [vec![81; 16], [90, 240].repeat(4)].concat();
        let wide: Vec<u8> = joined.iter().flat_map(|&value| [0, value]).collect();
        for (data, planes) in [(apart, Picture::apart(4, 4, 2)), (joined, Picture::half_joined(4, 4, false)), (wide, Picture::half_joined(8, 4, true))] {
            let picture = Picture::new(0.0, (4, 4), data, planes, BT601).unwrap();
            let drawn = picture.draw(3, 2);
            assert_eq!(drawn.len(), 18);
            assert!(drawn.chunks(3).all(|point| point[0] >= 253 && point[1] <= 2 && point[2] <= 2), "{drawn:?}");
        }
    }

    #[test]
    fn a_picture_that_does_not_fit_is_an_error() {
        assert!(Picture::new(0.0, (4, 4), vec![0; 23], Picture::apart(4, 4, 2), BT601).is_err());
        assert!(Picture::new(0.0, (0, 4), vec![0; 24], Picture::apart(4, 4, 2), BT601).is_err());
        assert!(Picture::new(0.0, (5, 5), vec![0; 25 + 18], Picture::apart(5, 5, 3), BT601).is_ok());
    }

    #[test]
    fn turns_to_the_right() {
        let points = |values: &[u8]| values.iter().flat_map(|&value| [value; 3]).collect::<Vec<_>>();
        let image = points(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(turn(image.clone(), (3, 2), 1), (points(&[4, 1, 5, 2, 6, 3]), (2, 3)));
        assert_eq!(turn(image.clone(), (3, 2), 2), (points(&[6, 5, 4, 3, 2, 1]), (3, 2)));
        assert_eq!(turn(image, (3, 2), 3), (points(&[3, 6, 2, 5, 1, 4]), (2, 3)));
    }

    #[test]
    fn mixes_the_channels() {
        let sound = |channels: u16, samples: Vec<f32>| Sound { rate: 48_000, channels, samples }.stereo().samples;
        assert_eq!(sound(2, vec![0.1, 0.2]), [0.1, 0.2]);
        // The bass is left out, the center goes to both sides and the ones behind to their own.
        let left = sound(6, vec![1.0, 0.0, 0.0, 1.0, 1.0, 0.0]);
        assert!(left[0] > 0.6 && left[1] == 0.0, "{left:?}");
        let center = sound(6, vec![0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        assert_eq!(center[0], center[1]);
        assert!(sound(6, vec![1.0; 6]).iter().all(|value| *value <= 1.0));
        let behind = sound(4, vec![0.0, 0.0, 0.0, 1.0]);
        assert!(behind[0] == 0.0 && behind[1] > 0.3, "{behind:?}");
    }
}
