//! The text of an image. Everything happens on the device.

mod engine;

use image::RgbImage;
use serde::{Deserialize, Serialize};

use super::picture::{Kind, pixels, unknown};
use super::{Input, Job};
use crate::error::Result;
use engine::{Engine, Line};

/// Line of the text, with where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// Its parts, the ones that are far from each other apart.
    pub parts: Vec<String>,
    /// Letters of space before each part, or since the start of the first one.
    pub spaces: Vec<u16>,
    /// There is more space than usual before it.
    pub is_apart: bool,
}

pub fn run(input: &Input, job: &Job) -> Result<Vec<Row>> {
    let data = input.map()?;
    let image = pixels::read(&data, Kind::of(&data).ok_or_else(unknown)?)?;
    drop(data);
    let (width, height) = (image.width, image.height);
    let rgb = match image.channels {
        3 => image.data,
        1 => image.data.iter().flat_map(|&value| [value; 3]).collect(),
        // What shows through is white, as in most programs.
        _ => image.data.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [r, g, b].map(|value| ((u32::from(value) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8)).collect(),
    };
    let image = RgbImage::from_raw(width, height, rgb).ok_or_else(unknown)?;
    let engine = Engine::new().map_err(|error| crate::error::Error::new(error.to_string()))?;
    Ok(arrange(engine.read(&image, job)?))
}

/// The lines in reading order, with those of the same height together.
fn arrange(mut lines: Vec<Line>) -> Vec<Row> {
    lines.sort_by(|a, b| (a.top + a.bottom).total_cmp(&(b.top + b.bottom)));
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for line in lines {
        let middle = (line.top + line.bottom) / 2.0;
        let is_beside = |other: &Line| {
            let margin = (other.bottom - other.top) * 0.25;
            middle > other.top + margin && middle < other.bottom - margin
        };
        match rows.last_mut() {
            Some(row) if row.iter().all(is_beside) => row.push(line),
            _ => rows.push(vec![line]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
    }
    let start = rows.iter().flatten().map(|line| line.left).fold(f32::MAX, f32::min);
    // The usual width of a letter and distance between lines.
    let letter = middle_of(rows.iter().flatten().map(|line| (line.right - line.left) / line.text.chars().count().max(1) as f32).collect()).unwrap_or(1.0).max(1.0);
    let place = |row: &[Line]| row.iter().map(|line| line.top + line.bottom).sum::<f32>() / 2.0 / row.len() as f32;
    let gaps: Vec<f32> = rows.windows(2).map(|pair| place(&pair[1]) - place(&pair[0])).collect();
    let height = |row: &[Line]| row.iter().map(|line| line.bottom - line.top).fold(0.0, f32::max);
    let mut out = Vec::with_capacity(rows.len());
    for (at, row) in rows.iter().enumerate() {
        let mut parts = Vec::new();
        let mut spaces = Vec::new();
        let mut end = start;
        for line in row {
            parts.push(fix_marks(line.text.trim()));
            spaces.push(((line.left - end) / letter).round().clamp(0.0, 200.0) as u16);
            end = line.right;
        }
        let usual = middle_of(gaps[at.saturating_sub(4)..gaps.len().min(at + 4)].to_vec());
        let is_apart = at > 0 && usual.is_some_and(|usual| gaps[at - 1] > usual * 1.35 && gaps[at - 1] > height(row) * 1.2);
        out.push(Row { parts, spaces, is_apart });
    }
    out
}

fn middle_of(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len().checked_sub(1)? / 2).copied()
}

/// The network was not taught "¡", and reads it as "i" or "j".
fn fix_marks(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let letters: Vec<char> = text.chars().collect();
    for (at, &letter) in letters.iter().enumerate() {
        let starts = at == 0 || matches!(letters[at - 1], ' ' | '"' | '«' | '(' | '\'' | '>' | '¿' | '“');
        let before_word = letters.get(at + 1).is_some_and(|next| next.is_uppercase());
        // Some brands start with a small i and a capital, but not before an exclamation mark.
        let is_mark = starts && before_word && matches!(letter, 'i' | 'j' | 'l') && letters[at..].contains(&'!');
        out.push(if is_mark { '¡' } else { letter });
    }
    out.into_iter().collect()
}

/// The whole text. With `keeps_place`, spaces put each part where it was, as code needs.
pub fn join(rows: &[Row], keeps_place: bool) -> String {
    let mut out = String::new();
    for (at, row) in rows.iter().enumerate() {
        if at > 0 {
            out.push_str(if row.is_apart { "\n\n" } else { "\n" });
        }
        for (at, (part, &spaces)) in row.parts.iter().zip(&row.spaces).enumerate() {
            match (at, keeps_place) {
                (0, false) => {}
                (0, true) => out.extend(std::iter::repeat_n(' ', spaces.into())),
                (_, true) => out.extend(std::iter::repeat_n(' ', usize::from(spaces).max(1))),
                // Far away it is another column.
                (_, false) => out.push(if spaces > 6 { '\t' } else { ' ' }),
            }
            out.push_str(part);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, left: f32, top: f32) -> Line {
        Line { text: text.into(), left, right: left + 10.0 * text.chars().count() as f32, top, bottom: top + 20.0 }
    }

    #[test]
    fn puts_the_lines_in_order() {
        let rows = arrange(vec![line("}", 0.0, 60.0), line("fin", 0.0, 140.0), line("total();", 40.0, 31.0), line("// nota", 220.0, 29.0), line("fn a() {", 0.0, 0.0)]);
        assert_eq!(join(&rows, true), "fn a() {\n    total();          // nota\n}\n\nfin");
        assert_eq!(join(&rows, false), "fn a() {\ntotal();\t// nota\n}\n\nfin");
        assert_eq!(join(&arrange(Vec::new()), false), "");
    }

    #[test]
    fn puts_the_opening_mark_back() {
        assert_eq!(fix_marks("iHola! jQué bien! Usa iOS"), "¡Hola! ¡Qué bien! Usa iOS");
        assert_eq!(fix_marks("iPhone nuevo"), "iPhone nuevo");
    }

    #[test]
    fn reads_an_image() {
        let folder = crate::files::disk::tests::Scratch::new();
        // Drawn by hand, so the test does not depend on the fonts of the system.
        let path = folder.file("a.png", include_bytes!("../../../data/ocr/sample.png"));
        let found = crate::files::perform(crate::files::Task::Text, &[Input::from_path(&path)], &folder.0).remove(0).unwrap();
        let crate::files::Found::Text(rows) = found else { panic!() };
        assert_eq!(join(&rows, false), "El niño comió piña en Málaga.\nlet total = 42;");
        let blank = super::super::picture::pixels::Pixels { width: 64, height: 64, channels: 1, data: vec![255; 64 * 64], profile: None };
        let path = folder.file("b.png", blank.to_png().unwrap());
        assert_eq!(crate::files::perform(crate::files::Task::Text, &[Input::from_path(&path)], &folder.0).remove(0), Ok(crate::files::Found::Text(Vec::new())));
    }
}
