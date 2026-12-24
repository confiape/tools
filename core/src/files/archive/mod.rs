//! Files that contain other files: ZIP, TAR and 7z.

mod create;
mod extract;
mod read;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{Found, Job};
use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    /// Tells what the only file has inside.
    List,
    /// Takes out everything, or the entries with these paths.
    Extract(Option<HashSet<String>>),
    /// One archive with all the files, and what the folders have.
    Create { format: Format, name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Zip,
    TarGz,
    SevenZ,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
            Self::SevenZ => "7z",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Listing {
    /// Name of the format, for the user.
    pub format: String,
    pub entries: Vec<Entry>,
    /// Size of the archive.
    pub packed: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Entry {
    /// As the archive has it.
    pub path: String,
    pub size: u64,
    pub is_folder: bool,
    /// Why it will not be extracted.
    pub problem: Option<String>,
}

/// More entries than any normal archive, and still a list that fits in memory.
const MAX_ENTRIES: usize = 100_000;

pub fn run(task: &Task, job: &Job) -> Result<Found> {
    if let Task::Create { format, name } = task {
        return create::run(*format, name, job).map(Found::Made);
    }
    let [input] = job.inputs else { return Err(Error::new("Elige un solo archivo")) };
    match task {
        Task::Extract(only) => extract::run(input, only.as_ref(), job).map(Found::Made),
        _ => {
            let mut listing = Listing { packed: input.open()?.metadata().map_or(0, |info| info.len()), ..Listing::default() };
            listing.format = read::read(input, job, &mut |item, _| {
                if listing.entries.len() == MAX_ENTRIES {
                    return Err(too_many());
                }
                listing.entries.push(Entry { path: item.path.to_owned(), size: item.size, is_folder: item.kind == read::Kind::Folder, problem: extract::problem(item).map(str::to_owned) });
                Ok(())
            })?;
            Ok(Found::Archive(listing))
        }
    }
}

fn too_many() -> Error {
    Error::new(format!("Tiene más de {MAX_ENTRIES} elementos. Por seguridad no se abre."))
}

#[cfg(test)]
mod tests;
