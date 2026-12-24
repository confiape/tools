//! A PDF with an image in each page.

use serde::{Deserialize, Serialize};

use super::write::{self, Writer};
use crate::error::{Error, Result};
use crate::files::picture::{Kind, container, pixels, pixels::Pixels};
use crate::files::{Input, Job, Made, unwritable};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper {
    A4,
    Letter,
    /// The proportion of the image, without borders.
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    /// The one of each image.
    Auto,
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Options {
    pub name: String,
    pub paper: Paper,
    pub orientation: Orientation,
    /// In millimetres.
    pub margin: u32,
}

const A4: (f64, f64) = (595.276, 841.89);
const LETTER: (f64, f64) = (612.0, 792.0);
const MILLIMETRE: f64 = 72.0 / 25.4;

/// Image as the PDF stores it.
struct Stored {
    dict: Vec<u8>,
    data: Vec<u8>,
    size: (u32, u32),
    /// From 1 to 8, as cameras write it.
    turn: u8,
    transparency: Option<Vec<u8>>,
    profile: Option<Vec<u8>>,
    channels: u8,
}

fn store(input: &Input) -> Result<Stored> {
    let data = input.map()?;
    let named = |error: Error| Error::new(format!("«{}»: {}", input.name, error.message));
    let kind = Kind::of(&data).ok_or_else(|| Error::new(format!("«{}» no es una imagen de un formato conocido", input.name)))?;
    if kind == Kind::Jpeg
        && let Some(channels @ (1 | 3)) = container::jpeg_channels(&data)
    {
        let info = crate::files::picture::metadata::read(&data).map_err(named)?;
        let size = info.size.ok_or_else(|| Error::new(format!("«{}» está dañada", input.name)))?;
        pixels::check_size(size.0, size.1).map_err(named)?;
        // It goes as it is, without losing quality.
        return Ok(Stored {
            dict: b"/Filter/DCTDecode".to_vec(),
            size,
            turn: container::orientation(&data),
            transparency: None,
            profile: pixels::jpeg_profile(&data),
            channels,
            data: container::bare_jpeg(&data).map_err(named)?,
        });
    }
    let mut image = pixels::read(&data, kind).map_err(named)?;
    let is_photo = kind == Kind::Webp && !data.windows(4).take(4096).any(|name| name == b"VP8L");
    drop(data);
    let (width, height) = (image.width, image.height);
    let mut transparency = None;
    if image.channels == 4 {
        if image.has_transparency() {
            let alpha: Vec<u8> = image.data.as_chunks::<4>().0.iter().map(|pixel| pixel[3]).collect();
            transparency = Some(Pixels::to_png_data(&alpha, 1, width, height).map_err(named)?);
        }
        let mut at = 0;
        image.data.retain(|_| {
            at += 1;
            at % 4 != 0
        });
        image.channels = 3;
    }
    let profile = image.profile.take();
    let (dict, stored) = if is_photo {
        // It already lost quality. Keeping every pixel would make it many times bigger.
        (b"/Filter/DCTDecode".to_vec(), image.to_jpeg(92).map_err(named)?)
    } else {
        let data = Pixels::to_png_data(&image.data, image.channels, width, height).map_err(named)?;
        (predictor(image.channels, width), data)
    };
    Ok(Stored { dict, data: stored, size: (width, height), turn: 1, transparency, profile, channels: image.channels })
}

fn predictor(channels: u8, width: u32) -> Vec<u8> {
    format!("/Filter/FlateDecode/DecodeParms<</Predictor 15/Colors {channels}/BitsPerComponent 8/Columns {width}>>").into_bytes()
}

/// Page size, and where the image goes in it: x, y, width and height.
fn layout(options: &Options, (width, height): (f64, f64)) -> ((f64, f64), [f64; 4]) {
    let margin = f64::from(options.margin) * MILLIMETRE;
    let page = match options.paper {
        Paper::Image => {
            let scale = A4.1 / width.max(height);
            let (width, height) = (width * scale, height * scale);
            return ((width + margin * 2.0, height + margin * 2.0), [margin, margin, width, height]);
        }
        Paper::A4 => A4,
        Paper::Letter => LETTER,
    };
    let is_wide = match options.orientation {
        Orientation::Auto => width > height,
        Orientation::Portrait => false,
        Orientation::Landscape => true,
    };
    let page = if is_wide { (page.1, page.0) } else { page };
    let margin = margin.min(page.0 * 0.45).min(page.1 * 0.45);
    let scale = ((page.0 - margin * 2.0) / width).min((page.1 - margin * 2.0) / height);
    let (width, height) = (width * scale, height * scale);
    (page, [(page.0 - width) / 2.0, (page.1 - height) / 2.0, width, height])
}

/// Matrix that turns an image and puts it in its place.
fn matrix(turn: u8, [x, y, width, height]: [f64; 4]) -> [f64; 6] {
    // The image is a square of side 1, with the origin at the bottom left.
    let [a, b, c, d, e, f] = match turn {
        2 => [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        3 => [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0],
        4 => [1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
        5 => [0.0, -1.0, -1.0, 0.0, 1.0, 1.0],
        6 => [0.0, -1.0, 1.0, 0.0, 0.0, 1.0],
        7 => [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        8 => [0.0, 1.0, -1.0, 0.0, 1.0, 0.0],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    [a * width, b * height, c * width, d * height, e * width + x, f * height + y]
}

pub fn run(options: &Options, job: &Job) -> Result<Made> {
    if job.inputs.is_empty() {
        return Err(Error::new("Elige al menos una imagen"));
    }
    let failed = |error: std::io::Error| unwritable(&error);
    let (file, path) = job.create(&options.name)?;
    let mut writer = Writer::new(file, super::VERSION).map_err(failed)?;
    let (root, tree) = (writer.reserve(), writer.reserve());
    let mut kids = String::new();
    let mut before = 0;
    for (at, input) in job.inputs.iter().enumerate() {
        job.progress(at as u64, job.inputs.len() as u64, &format!("Imagen {} de {}", at + 1, job.inputs.len()))?;
        let image = store(input)?;
        before += input.open()?.metadata().map_or(0, |info| info.len());
        let device = if image.channels == 1 { "DeviceGray" } else { "DeviceRGB" };
        let mut dict = format!("/Type/XObject/Subtype/Image/Width {}/Height {}/BitsPerComponent 8", image.size.0, image.size.1).into_bytes();
        match &image.profile {
            Some(profile) => {
                let id = writer.reserve();
                writer.compressed(id, format!("/N {}/Alternate/{device}", image.channels).as_bytes(), profile).map_err(failed)?;
                dict.extend(format!("/ColorSpace[/ICCBased {id} 0 R]").as_bytes());
            }
            None => dict.extend(format!("/ColorSpace/{device}").as_bytes()),
        }
        if let Some(mask) = &image.transparency {
            let id = writer.reserve();
            let mut dict_of_mask = format!("/Type/XObject/Subtype/Image/Width {}/Height {}/BitsPerComponent 8/ColorSpace/DeviceGray", image.size.0, image.size.1).into_bytes();
            dict_of_mask.extend(predictor(1, image.size.0));
            writer.stream(id, &dict_of_mask, mask).map_err(failed)?;
            dict.extend(format!("/SMask {id} 0 R").as_bytes());
        }
        dict.extend(&image.dict);
        let picture = writer.reserve();
        writer.stream(picture, &dict, &image.data).map_err(failed)?;

        let (width, height) = (f64::from(image.size.0), f64::from(image.size.1));
        let (page, place) = layout(options, if image.turn >= 5 { (height, width) } else { (width, height) });
        let mut content = b"q".to_vec();
        for value in matrix(image.turn, place) {
            content.push(b' ');
            write::number(&mut content, (value * 1e4).round() / 1e4);
        }
        content.extend(b" cm /I Do Q");
        let (contents, id) = (writer.reserve(), writer.reserve());
        writer.compressed(contents, b"", &content).map_err(failed)?;
        let body = format!("<</Type/Page/Parent {tree} 0 R/MediaBox[0 0 {:.3} {:.3}]/Contents {contents} 0 R/Resources<</XObject<</I {picture} 0 R>>>>>>", page.0, page.1);
        writer.object(id, body.into_bytes()).map_err(failed)?;
        kids.push_str(&format!("{id} 0 R "));
    }
    writer.object(tree, format!("<</Type/Pages/Count {}/Kids[{kids}]>>", job.inputs.len()).into_bytes()).map_err(failed)?;
    writer.object(root, format!("<</Type/Catalog/Pages {tree} 0 R>>").into_bytes()).map_err(failed)?;
    let info = writer.reserve();
    writer.object(info, b"<</Producer(Tools Slint)>>".to_vec()).map_err(failed)?;
    writer.finish(root, Some(info)).map_err(failed)?;
    super::copy::verify(&path, job.inputs.len())?;
    let after = path.metadata().map_or(0, |info| info.len());
    Ok(Made { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), count: 1, before, after, notes: Vec::new() })
}
