//! What an image tells about how, when and where it was made.

use exif::{Exif, Field, In, Rational, Tag, Value};
use serde::{Deserialize, Serialize};

use super::{Kind, container};
use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Metadata {
    pub format: String,
    pub size: Option<(u32, u32)>,
    /// What most people look for, with its name in Spanish.
    pub main: Vec<(String, String)>,
    /// Every other field, with the name of the standard.
    pub rest: Vec<(String, String)>,
    /// Latitude and longitude, in degrees.
    pub place: Option<(f64, f64)>,
    /// Kinds of data that removing the metadata deletes.
    pub extras: Vec<String>,
    pub has_profile: bool,
    pub can_remove: bool,
}

/// Longest value to show. Some programs save whole documents in one.
const MAX_VALUE: usize = 300;

const LABELS: &[(Tag, &str)] = &[
    (Tag::DateTimeOriginal, "Fecha de la foto"),
    (Tag::DateTime, "Última modificación"),
    (Tag::OffsetTimeOriginal, "Zona horaria"),
    (Tag::Make, "Marca de la cámara"),
    (Tag::Model, "Modelo de la cámara"),
    (Tag::LensModel, "Lente"),
    (Tag::ExposureTime, "Tiempo de exposición"),
    (Tag::FNumber, "Apertura"),
    (Tag::PhotographicSensitivity, "Sensibilidad ISO"),
    (Tag::FocalLength, "Distancia focal"),
    (Tag::FocalLengthIn35mmFilm, "Distancia focal en 35 mm"),
    (Tag::ExposureBiasValue, "Compensación de exposición"),
    (Tag::ExposureProgram, "Programa de exposición"),
    (Tag::MeteringMode, "Medición de la luz"),
    (Tag::WhiteBalance, "Balance de blancos"),
    (Tag::Flash, "Flash"),
    (Tag::DigitalZoomRatio, "Zoom digital"),
    (Tag::Orientation, "Orientación"),
    (Tag::GPSAltitude, "Altitud"),
    (Tag::GPSDateStamp, "Fecha del GPS (UTC)"),
    (Tag::GPSTimeStamp, "Hora del GPS (UTC)"),
    (Tag::GPSImgDirection, "Dirección de la cámara"),
    (Tag::Software, "Programa"),
    (Tag::Artist, "Autor"),
    (Tag::Copyright, "Derechos de autor"),
    (Tag::ImageDescription, "Descripción"),
    (Tag::UserComment, "Comentario"),
    (Tag::BodySerialNumber, "Número de serie de la cámara"),
    (Tag::LensSerialNumber, "Número de serie de la lente"),
    (Tag::ImageUniqueID, "Identificador de la foto"),
];

pub fn read(data: &[u8]) -> Result<Metadata> {
    let kind = Kind::of(data).ok_or_else(super::unknown)?;
    let mut out = Metadata { format: kind.name().into(), can_remove: matches!(kind, Kind::Jpeg | Kind::Png | Kind::Webp), ..Default::default() };
    if let Ok(size) = size(data, kind) {
        out.size = Some(size.0);
        out.has_profile = size.1;
    }
    out.extras = container::extras(data, kind).iter().map(|extra| extra.name().to_owned()).collect();
    let read = exif::Reader::new().continue_on_error(true).read_from_container(&mut std::io::Cursor::new(data));
    // A broken field does not hide the others.
    if let Ok(exif) = read.or_else(|error| error.distill_partial_result(|_| {})) {
        fill(&mut out, &exif);
    }
    Ok(out)
}

fn size(data: &[u8], kind: Kind) -> image::ImageResult<((u32, u32), bool)> {
    use image::ImageDecoder;
    let format = match kind {
        Kind::Jpeg => image::ImageFormat::Jpeg,
        Kind::Png => image::ImageFormat::Png,
        Kind::Webp => image::ImageFormat::WebP,
        Kind::Gif => image::ImageFormat::Gif,
        Kind::Bmp => image::ImageFormat::Bmp,
        Kind::Tiff => image::ImageFormat::Tiff,
        _ => image::ImageFormat::Ico,
    };
    let mut decoder = image::ImageReader::with_format(std::io::Cursor::new(data), format).into_decoder()?;
    Ok((decoder.dimensions(), decoder.icc_profile().is_ok_and(|profile| profile.is_some())))
}

fn fill(out: &mut Metadata, exif: &Exif) {
    let degrees = |value: Tag, side: Tag| -> Option<f64> {
        let Value::Rational(parts) = &exif.get_field(value, In::PRIMARY)?.value else { return None };
        let part = |at: usize| parts.get(at).map_or(0.0, Rational::to_f64);
        let total = part(0) + part(1) / 60.0 + part(2) / 3600.0;
        let is_negative = exif.get_field(side, In::PRIMARY).is_some_and(|side| matches!(text(side).as_str(), "S" | "W"));
        total.is_finite().then_some(if is_negative { -total } else { total })
    };
    out.place = degrees(Tag::GPSLatitude, Tag::GPSLatitudeRef).zip(degrees(Tag::GPSLongitude, Tag::GPSLongitudeRef)).filter(|(latitude, longitude)| latitude.abs() <= 90.0 && longitude.abs() <= 180.0 && (*latitude, *longitude) != (0.0, 0.0));
    if let Some((latitude, longitude)) = out.place {
        out.main.push(("Ubicación GPS".into(), format!("{latitude:.6}, {longitude:.6}")));
    }
    for &(tag, label) in LABELS {
        if let Some(field) = exif.get_field(tag, In::PRIMARY) {
            let value = describe(field, exif);
            if !value.is_empty() {
                out.main.push((label.into(), value));
            }
        }
    }
    let known = |field: &&Field| field.ifd_num != In::PRIMARY || !LABELS.iter().any(|(tag, _)| *tag == field.tag);
    for field in exif.fields().filter(known) {
        let name = field.tag.to_string();
        let name = if field.ifd_num == In::PRIMARY { name } else { format!("{name} (miniatura)") };
        out.rest.push((name, describe(field, exif)));
    }
}

/// Text of a field, which should be ASCII but often is not.
fn text(field: &Field) -> String {
    match &field.value {
        Value::Ascii(parts) => parts.iter().map(|part| String::from_utf8_lossy(part)).collect::<Vec<_>>().join(", ").trim_matches(['\0', ' ']).to_owned(),
        _ => String::new(),
    }
}

fn describe(field: &Field, exif: &Exif) -> String {
    let number = field.value.get_uint(0);
    let choice = |options: &[(u32, &str)]| number.map(|number| options.iter().find(|(value, _)| *value == number).map_or_else(|| number.to_string(), |(_, text)| (*text).to_owned()));
    let known = match field.tag {
        Tag::Orientation => choice(&[
            (1, "Normal"),
            (2, "Reflejada"),
            (3, "Girada 180°"),
            (4, "Reflejada y girada 180°"),
            (5, "Reflejada y girada 90° a la izquierda"),
            (6, "Girada 90° a la derecha"),
            (7, "Reflejada y girada 90° a la derecha"),
            (8, "Girada 90° a la izquierda"),
        ]),
        // As cameras show it.
        Tag::ExposureTime => match &field.value {
            Value::Rational(value) => value.first().map(|value| value.to_f64()).filter(|time| (0.000_01..0.4).contains(time)).map(|time| format!("1/{:.0} s", 1.0 / time)),
            _ => None,
        },
        Tag::Flash => number.map(|number| if number & 1 == 1 { "Sí" } else { "No" }.to_owned()),
        Tag::WhiteBalance => choice(&[(0, "Automático"), (1, "Manual")]),
        Tag::ExposureProgram => choice(&[(1, "Manual"), (2, "Automático"), (3, "Prioridad de apertura"), (4, "Prioridad de velocidad"), (5, "Creativo"), (6, "Acción"), (7, "Retrato"), (8, "Paisaje")]),
        Tag::MeteringMode => choice(&[(1, "Promedio"), (2, "Ponderada al centro"), (3, "Puntual"), (4, "Varios puntos"), (5, "Matricial"), (6, "Parcial")]),
        Tag::UserComment => match &field.value {
            // It starts with the name of its encoding.
            Value::Undefined(bytes, _) => Some(String::from_utf8_lossy(bytes.get(8..).unwrap_or_default()).trim_matches(['\0', ' ']).to_owned()),
            _ => None,
        },
        _ => None,
    };
    let value = known.unwrap_or_else(|| match &field.value {
        Value::Ascii(_) if matches!(field.tag, Tag::DateTime | Tag::DateTimeOriginal | Tag::DateTimeDigitized | Tag::GPSDateStamp) => text(field).replacen(':', "-", 2),
        Value::Ascii(_) => text(field),
        Value::Undefined(bytes, _) if bytes.len() > 32 => format!("{} bytes", bytes.len()),
        _ => field.display_value().with_unit(exif).to_string(),
    });
    let value: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    match value.char_indices().nth(MAX_VALUE) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value,
    }
}

#[cfg(test)]
mod tests {
    use super::super::container::tests::{camera_jpeg, camera_png, camera_webp};
    use super::*;

    #[test]
    fn reads_the_camera_the_date_and_the_place() {
        for (data, format, extras) in [(camera_jpeg(6), "JPEG", 6), (camera_png(), "PNG", 4), (camera_webp(), "WebP", 2)] {
            let found = read(&data).unwrap();
            assert_eq!((found.format.as_str(), found.size, found.extras.len()), (format, Some((40, 24)), extras), "{:?}", found.extras);
            let value = |label: &str| found.main.iter().find(|(name, _)| name == label).map(|(_, value)| value.as_str());
            assert_eq!(value("Ubicación GPS"), Some("-12.050000, -77.030000"), "{format}");
            assert_eq!(value("Marca de la cámara"), Some("Cámara Ñandú"));
            assert_eq!(value("Fecha de la foto"), Some("2026-05-01 10:20:30"));
            assert_eq!((value("Tiempo de exposición"), value("Apertura"), value("Flash")), (Some("1/125 s"), Some("f/2.8"), Some("Sí")));
            assert!(found.rest.iter().any(|(name, _)| name == "GPSLatitudeRef"));
            assert!(found.can_remove);
        }
        assert_eq!(read(&camera_png()).unwrap().main.iter().find(|(name, _)| name == "Orientación").unwrap().1, "Girada 90° a la derecha");
    }

    #[test]
    fn an_image_without_metadata_has_none() {
        let found = read(&super::super::tests::sample(10, 10, false).to_png().unwrap()).unwrap();
        assert!(found.main.is_empty() && found.rest.is_empty() && found.extras.is_empty() && !found.has_profile);
        assert!(read(b"hola").is_err());
    }
}
