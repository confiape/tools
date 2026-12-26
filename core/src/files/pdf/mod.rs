//! PDF files: joins them, takes their pages, makes them from images and draws them.

pub mod compress;
mod copy;
pub mod from_images;
pub mod ranges;
mod render;
mod write;

use std::collections::HashSet;
use std::sync::Arc;

use hayro_syntax::{LoadPdfError, Pdf};
use serde::{Deserialize, Serialize};

use super::{Found, Input, Job, Made, names};
use crate::error::{Error, Result};
use copy::Part;
use write::Writer;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    Inspect,
    /// All the files in one. `bookmarks` adds one with the name of each file.
    Merge { name: String, bookmarks: bool },
    /// Pages of the only file, from 0, in the order of the result.
    Extract(Vec<usize>),
    Delete(Vec<usize>),
    /// A file for each group.
    Split(Vec<Vec<usize>>),
    /// Turns pages to the right.
    Rotate { pages: Vec<usize>, degrees: i32 },
    FromImages(from_images::Options),
    Render(render::Options),
    /// Draws a page, from 0, with this width in pixels, without making any file.
    Show { page: usize, width: u32 },
    Compress(compress::Level),
}

pub use render::{Format as ImageFormat, Options as RenderOptions, Shown};

impl Task {
    pub(super) fn is_for_each(&self) -> bool {
        matches!(self, Self::Inspect | Self::Compress(_) | Self::Show { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Info {
    pub pages: usize,
    /// Of the first page, in points: 72 for each inch.
    pub size: (f32, f32),
    pub title: Option<String>,
    pub is_signed: bool,
}

const VERSION: &str = "1.7";

/// To make other files with it.
fn open(input: &Input) -> Result<Pdf> {
    open_for(input, false)
}

/// `only_to_see` accepts the protected ones that open without a password.
fn open_for(input: &Input, only_to_see: bool) -> Result<Pdf> {
    let data = input.map()?;
    let named = |text: &str| Error::new(format!("«{}» {text}", input.name));
    let starts = &data[..data.len().min(1024)];
    if !starts.windows(5).any(|part| part == b"%PDF-") {
        return Err(named("no es un PDF"));
    }
    let locked = || named("está protegido con contraseña. Quita la protección con el programa que la puso y vuelve a intentarlo.");
    // Some open without a password but with limits for the copies, which would be lost.
    if !only_to_see && is_encrypted(&data) {
        return Err(locked());
    }
    let data = Arc::new(data);
    let pdf = Pdf::new(data).map_err(|error| match error {
        LoadPdfError::Decryption(_) => locked(),
        LoadPdfError::Invalid => named("está dañado: no se puede leer"),
    })?;
    if pdf.pages().is_empty() { Err(named("no tiene páginas o está dañado")) } else { Ok(pdf) }
}

/// Bytes of the file. The length of a `Pdf` is its number of objects.
fn size(pdf: &Pdf) -> u64 {
    pdf.data().as_ref().len() as u64
}

/// The end of the file, or of its compressed table, points to the protection.
fn is_encrypted(mut data: &[u8]) -> bool {
    const KEY: &[u8] = b"/Encrypt";
    while let Some(at) = data.iter().position(|&byte| byte == b'/') {
        data = &data[at..];
        if let Some(rest) = data.strip_prefix(KEY) {
            let value = rest.trim_ascii_start();
            if value.starts_with(b"<<") || value.first().is_some_and(u8::is_ascii_digit) {
                return true;
            }
        }
        data = &data[1..];
    }
    false
}

/// Text of the document data, which has two encodings.
fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect::<Vec<_>>()),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        bytes => bytes.iter().map(|&byte| byte as char).collect(),
    }
}

/// Tasks for each file.
pub fn run_each(task: &Task, input: &Input, job: &Job) -> Result<Found> {
    if let Task::Compress(level) = task {
        return compress::run(*level, input, job).map(Found::Made);
    }
    if let Task::Show { page, width } = task {
        return render::show(&open_for(input, true)?, *page, *width).map(Found::Page);
    }
    let pdf = open(input)?;
    let title = pdf.metadata().title.as_ref().map(|title| decode(title).trim().to_owned()).filter(|title| !title.is_empty());
    Ok(Found::Pdf(Info { pages: pdf.pages().len(), size: pdf.pages()[0].render_dimensions(), title, is_signed: copy::is_signed(&pdf) }))
}

/// Tasks for all the files together.
pub fn run(task: &Task, job: &Job) -> Result<Found> {
    match task {
        Task::FromImages(options) => return from_images::run(options, job).map(Found::Made),
        Task::Merge { name, bookmarks } => return merge(name, *bookmarks, job).map(Found::Made),
        _ => {}
    }
    let [input] = job.inputs else { return Err(Error::new("Elige un solo PDF")) };
    let pdf = open(input)?;
    let count = pdf.pages().len();
    let check = |pages: &[usize]| match pages {
        [] => Err(Error::new("No hay páginas que guardar")),
        pages if pages.iter().any(|&page| page >= count) => Err(Error::new("El PDF cambió: vuelve a elegirlo")),
        _ => Ok(()),
    };
    let one = |pages: Vec<usize>, turned: HashSet<usize>, degrees, suffix: &str| -> Result<Made> {
        check(&pages)?;
        let part = Part { pdf: &pdf, title: String::new(), pages, turned, degrees };
        save(&[part], false, &names::derived(&input.name, suffix, "pdf"), job, None)
    };
    let mut made = match task {
        Task::Render(options) => {
            check(&options.pages)?;
            return render::run(options, &pdf, input, job).map(Found::Made);
        }
        Task::Extract(pages) => one(pages.clone(), HashSet::new(), 0, &format!(" (página{} {})", if pages.len() == 1 { "" } else { "s" }, short(pages)))?,
        Task::Delete(pages) => {
            let kept: Vec<usize> = (0..count).filter(|page| !pages.contains(page)).collect();
            if kept.is_empty() {
                return Err(Error::new("No se pueden eliminar todas las páginas"));
            }
            one(kept, HashSet::new(), 0, " (sin páginas eliminadas)")?
        }
        Task::Rotate { pages, degrees } => one((0..count).collect(), pages.iter().copied().collect(), *degrees, " (girado)")?,
        Task::Split(groups) => {
            let digits = groups.len().to_string().len();
            let mut all = Made::default();
            for (at, group) in groups.iter().enumerate() {
                job.progress(at as u64, groups.len() as u64, &format!("Archivo {} de {}", at + 1, groups.len()))?;
                let name = format!(" - {:0digits$} (página{} {})", at + 1, if group.len() == 1 { "" } else { "s" }, short(group));
                let made = one(group.clone(), HashSet::new(), 0, &name)?;
                if at == 0 {
                    all.name = made.name;
                }
                all.count += 1;
                all.after += made.after;
            }
            all
        }
        _ => unreachable!("handled before"),
    };
    made.before = size(&pdf);
    if copy::is_signed(&pdf) {
        made.notes.push("El original tiene una firma digital, que no vale para el archivo nuevo".into());
    }
    Ok(Found::Made(made))
}

/// Pages for the name of a file, which cannot be long.
fn short(pages: &[usize]) -> String {
    let text = ranges::describe(pages);
    if text.len() <= 40 { text } else { format!("{} y más", ranges::describe(&pages[..1])) }
}

fn merge(name: &str, bookmarks: bool, job: &Job) -> Result<Made> {
    if job.inputs.len() < 2 {
        return Err(Error::new("Elige al menos dos PDF"));
    }
    let pdfs = job.inputs.iter().map(open).collect::<Result<Vec<_>>>()?;
    let parts: Vec<Part> = pdfs
        .iter()
        .zip(job.inputs)
        .map(|(pdf, input)| Part { pdf, title: names::stem(&input.name).to_owned(), pages: (0..pdf.pages().len()).collect(), turned: HashSet::new(), degrees: 0 })
        .collect();
    let mut made = save(&parts, bookmarks, name, job, None)?;
    made.before = pdfs.iter().map(size).sum();
    if pdfs.iter().any(copy::is_signed) {
        made.notes.push("Hay originales con firma digital, que no vale para el archivo nuevo".into());
    }
    Ok(made)
}

fn save(parts: &[Part], bookmarks: bool, name: &str, job: &Job, change: Option<&mut copy::Change<'_>>) -> Result<Made> {
    let (file, path) = job.create(name)?;
    let writer = Writer::new(file, VERSION).map_err(|error| super::unwritable(&error))?;
    copy::assemble(parts, writer, bookmarks, change, job, "")?;
    copy::verify(&path, parts.iter().map(|part| part.pages.len()).sum())?;
    let after = path.metadata().map_or(0, |info| info.len());
    Ok(Made { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), count: 1, before: 0, after, notes: Vec::new() })
}

#[cfg(test)]
pub(crate) mod tests;
