//! Workbooks of Excel (.xlsx and .xlsm), only to read them.
//!
//! A sheet can have millions of cells, so nothing here keeps all of them: each
//! task goes over the file and keeps only what it needs.

mod book;
mod format;

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::ops::ControlFlow;

use serde::{Deserialize, Serialize};

use super::{Found, Input, Job, Made, names, unwritable};
use crate::error::{Error, Result};
use crate::fuzzy::normalize;
use book::{Book, Kind};

/// Cells that are read at once.
pub const ROWS: u32 = 50;
pub const COLUMNS: u32 = 20;
/// Limits of Excel.
pub const MAX_ROWS: u32 = 1_048_576;
pub const MAX_COLUMNS: u32 = 16_384;
const MAX_TEXT: usize = 32_767;
pub const MAX_MATCHES: usize = 200;
/// Beyond it, the lines of a CSV do not get empty cells at their end.
const MAX_FILLED: u64 = 50_000_000;

/// Row and column, from 0.
pub type Place = (u32, u32);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    /// The cells from a place. Without a sheet, the first one that is not hidden.
    /// Knowing the size, it does not read the rest.
    Show { sheet: Option<usize>, from: Place, size: Option<Place> },
    Find { sheet: usize, text: String },
    /// The whole sheet, which has these rows and columns.
    Csv { sheet: usize, size: Place },
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Shown {
    pub sheets: Vec<Sheet>,
    pub sheet: usize,
    /// Rows and columns up to the last cell with something.
    pub size: Place,
    pub from: Place,
    /// Only those with something.
    pub cells: Vec<Cell>,
    /// In characters, of the columns that are shown.
    pub widths: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Sheet {
    pub name: String,
    pub is_hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub place: Place,
    pub text: String,
    /// Numbers go to the right.
    pub is_number: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Matches {
    /// Up to [`MAX_MATCHES`].
    pub cells: Vec<Cell>,
    pub total: usize,
}

/// Letters of a column.
pub fn letters(mut column: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (column % 26) as u8);
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    out.iter().rev().map(|&letter| char::from(letter)).collect()
}

/// Name of a cell, such as "B7".
pub fn name(place: Place) -> String {
    format!("{}{}", letters(place.1), place.0 + 1)
}

/// The cell with a name. A number alone is a row, and letters alone, a column.
pub fn place(name: &str) -> Option<Place> {
    let name = name.trim();
    let digits = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    let (letters, digits) = name.split_at(digits);
    if name.is_empty() || letters.len() > 3 || digits.len() > 7 || !letters.bytes().all(|c| c.is_ascii_alphabetic()) || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let column = letters.bytes().fold(0, |sum, letter| sum * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1);
    let row = if digits.is_empty() { 1 } else { digits.parse().ok()? };
    let place = (u32::checked_sub(row, 1)?, column.saturating_sub(1));
    (place.0 < MAX_ROWS && place.1 < MAX_COLUMNS).then_some(place)
}

pub fn run(task: &Task, input: &Input, job: &Job) -> Result<Found> {
    let mut book = Book::open(input)?;
    match task {
        Task::Show { sheet, from, size } => show(&mut book, *sheet, *from, *size, job).map(Found::Sheet),
        Task::Find { sheet, text } => find(&mut book, *sheet, text, job).map(Found::Matches),
        Task::Csv { sheet, size } => csv(&mut book, *sheet, *size, input, job).map(Found::Made),
    }
}

fn show(book: &mut Book, sheet: Option<usize>, from: Place, known: Option<Place>, job: &Job) -> Result<Shown> {
    let sheet = sheet.unwrap_or_else(|| book.sheets.iter().position(|sheet| !sheet.is_hidden).unwrap_or(0));
    let mut size = (0, 0);
    let mut cells = Vec::new();
    // The shared texts that they need, and where.
    let mut pending: HashMap<usize, Vec<usize>> = HashMap::new();
    let (rows, columns) = (from.0..from.0.saturating_add(ROWS), from.1..from.1.saturating_add(COLUMNS));
    let widths = book.read(sheet, job, |styles, cell| {
        if known.is_some() && cell.place.0 >= rows.end {
            return Ok(ControlFlow::Break(()));
        }
        size = (size.0.max(cell.place.0 + 1), size.1.max(cell.place.1 + 1));
        if rows.contains(&cell.place.0) && columns.contains(&cell.place.1) {
            let text = match cell.kind {
                Kind::Shared(at) => {
                    pending.entry(at).or_default().push(cells.len());
                    String::new()
                }
                _ => cut(styles.shown(cell)),
            };
            cells.push(Cell { place: cell.place, text, is_number: matches!(cell.kind, Kind::Number(_)) });
        }
        Ok(ControlFlow::Continue(()))
    })?;
    if !pending.is_empty() {
        let mut left = pending.len();
        book.read_shared(job, |at, text| {
            if let Some(users) = pending.get(&at) {
                left -= 1;
                for &user in users {
                    cells[user].text = cut(text.to_owned());
                }
            }
            Ok(if left == 0 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) })
        })?;
    }
    cells.retain(|cell| !cell.text.is_empty());
    let widths = columns.map(|column| widths.get(column)).collect();
    Ok(Shown { sheets: std::mem::take(&mut book.sheets), sheet, size: known.unwrap_or(size), from, cells, widths })
}

fn cut(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(MAX_TEXT));
    text
}

fn find(book: &mut Book, sheet: usize, wanted: &str, job: &Job) -> Result<Matches> {
    let wanted = normalize(wanted.trim());
    let mut found = Matches::default();
    if wanted.is_empty() {
        return Ok(found);
    }
    // Only the texts that match stay in memory.
    let mut shared: HashMap<usize, String> = HashMap::new();
    book.read_shared(job, |at, text| {
        if normalize(text).contains(&wanted) {
            shared.insert(at, cut(text.to_owned()));
        }
        Ok(ControlFlow::Continue(()))
    })?;
    book.read(sheet, job, |styles, cell| {
        let text = match cell.kind {
            Kind::Shared(at) => shared.get(&at).cloned(),
            _ => Some(styles.shown(cell)).filter(|text| normalize(text).contains(&wanted)),
        };
        if let Some(text) = text {
            found.total += 1;
            if found.cells.len() < MAX_MATCHES {
                found.cells.push(Cell { place: cell.place, text: cut(text), is_number: matches!(cell.kind, Kind::Number(_)) });
            }
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(found)
}

/// All the shared texts, one after another.
#[derive(Default)]
struct Texts {
    text: String,
    ends: Vec<usize>,
}

impl Texts {
    fn get(&self, at: usize) -> &str {
        let start = if at == 0 { 0 } else { self.ends.get(at - 1).copied().unwrap_or(0) };
        self.ends.get(at).map_or("", |&end| &self.text[start..end])
    }
}

fn csv(book: &mut Book, sheet: usize, size: Place, input: &Input, job: &Job) -> Result<Made> {
    let mut texts = Texts::default();
    book.read_shared(job, |_, text| {
        texts.text.push_str(text);
        texts.ends.push(texts.text.len());
        Ok(ControlFlow::Continue(()))
    })?;
    let title = book.sheets.get(sheet).map(|sheet| sheet.name.clone()).unwrap_or_default();
    let (file, path) = job.create(&format!("{} - {title}.csv", names::stem(&input.name)))?;
    let mut file = BufWriter::new(file);
    let width = if u64::from(size.0) * u64::from(size.1) <= MAX_FILLED { size.1 } else { 0 };
    // Where the next cell would go.
    let mut at = (0, 0);
    let advance = |file: &mut BufWriter<std::fs::File>, at: &mut Place, to: Place| -> std::io::Result<()> {
        while at.0 < to.0 {
            // Between its cells there is one comma less than cells.
            for _ in at.1.max(1)..width {
                file.write_all(b",")?;
            }
            file.write_all(b"\n")?;
            *at = (at.0 + 1, 0);
        }
        for _ in at.1.max(1)..=to.1 {
            file.write_all(b",")?;
        }
        Ok(())
    };
    book.read(sheet, job, |styles, cell| {
        // The cells go in order. One that does not is of a broken file.
        if cell.place < at {
            return Err(Error::new("La hoja está dañada: sus celdas no están en orden"));
        }
        let text = match cell.kind {
            Kind::Shared(at) => texts.get(at).to_owned(),
            _ => styles.plain(cell),
        };
        let mut write = || {
            advance(&mut file, &mut at, cell.place)?;
            if text.contains([',', '"', '\n', '\r']) { write!(file, "\"{}\"", text.replace('"', "\"\"")) } else { file.write_all(text.as_bytes()) }
        };
        write().map_err(|error| unwritable(&error))?;
        at = (cell.place.0, cell.place.1 + 1);
        Ok(ControlFlow::Continue(()))
    })?;
    if at != (0, 0) {
        let end = (at.0 + 1, 0);
        advance(&mut file, &mut at, end).map_err(|error| unwritable(&error))?;
    }
    file.flush().map_err(|error| unwritable(&error))?;
    let after = file.get_ref().metadata().map_or(0, |info| info.len());
    let before = input.open()?.metadata().map_or(0, |info| info.len());
    Ok(Made { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), count: 1, before, after, notes: Vec::new() })
}

#[cfg(test)]
pub mod tests;
