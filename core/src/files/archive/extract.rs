//! Takes the entries of an archive out, into a folder that is only for them.
//! Nothing that the archive says can write out of it, and links are never made.

use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

use super::read::{self, Item, Kind};
use crate::error::{Error, Result};
use crate::files::{CopyError, Input, Job, Made, copy, disk, names, unwritable};

/// Files with much repeated text reach a ratio of about 200. Beyond this,
/// and over a size that matters, the archive is made to fill the disk.
const MAX_RATIO: u64 = 250;
const FREE_RATIO_SIZE: u64 = 1 << 30;
/// Space that is always left in the disk.
const SPARE_SPACE: u64 = 300 << 20;
/// How often the free space is checked.
const SPACE_STEP: u64 = 64 << 20;
/// Names that are told to the user.
const MAX_NAMED: usize = 5;

/// Why an entry is not safe to extract, or cannot be.
pub fn problem(item: &Item) -> Option<&'static str> {
    match item.kind {
        Kind::Link => return Some("es un enlace a otro archivo"),
        Kind::Special => return Some("es un archivo especial del sistema"),
        _ => {}
    }
    if parts(item.path).is_none() {
        return Some("su ruta sale de la carpeta");
    }
    item.is_encrypted.then_some("está protegido con contraseña")
}

/// Folders and name of an entry, or none if it tries to go anywhere else.
fn parts(path: &str) -> Option<Vec<String>> {
    if path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':') || path.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            // Also "..." and ".. ", which Windows reads as "..".
            part if part.starts_with("..") && part.trim_end_matches([' ', '.']).is_empty() => return None,
            part => parts.push(names::clean(part)),
        }
    }
    (!parts.is_empty() && parts.len() < 100).then_some(parts)
}

pub fn run(input: &Input, only: Option<&HashSet<String>>, job: &Job) -> Result<Made> {
    let packed = input.open()?.metadata().map_or(0, |info| info.len());
    let mut made = Made { before: packed, ..Made::default() };
    let mut skipped: Vec<String> = Vec::new();
    let mut skipped_count = 0;
    let mut entries = 0;
    let mut until_check = 0_u64;
    let mut visit = |item: &Item, content: &mut dyn Read| -> Result<()> {
        entries += 1;
        if entries > super::MAX_ENTRIES {
            return Err(super::too_many());
        }
        if only.is_some_and(|only| !only.contains(item.path)) {
            return Ok(());
        }
        let mut skip = |reason: &str| {
            skipped_count += 1;
            if skipped.len() < MAX_NAMED {
                skipped.push(format!("{}: {reason}", shorten(item.path)));
            }
            Ok(())
        };
        if let Some(reason) = problem(item) {
            return skip(reason);
        }
        let Some(parts) = parts(item.path) else { return skip("su ruta no es válida") };
        let (name, folders) = parts.split_last().expect("it has a name");
        let mut folder = job.folder.to_owned();
        for part in if item.kind == Kind::Folder { &parts[..] } else { folders } {
            folder.push(part);
            if let Err(error) = make_folder(&folder) {
                return skip(&disk::explain(&error));
            }
        }
        if item.kind == Kind::Folder {
            return Ok(());
        }
        let (mut file, path) = match disk::create(&folder, name) {
            Ok(created) => created,
            Err(error) if error.kind() == ErrorKind::StorageFull => return Err(unwritable(&error)),
            Err(error) => return skip(&disk::explain(&error)),
        };
        let step = |count: u64| {
            made.after += count;
            if made.after > FREE_RATIO_SIZE && made.after / packed.max(1) > MAX_RATIO {
                return Err(Error::new("El contenido es cientos de veces más grande que el archivo. Parece hecho para llenar el disco, así que no se extrajo nada."));
            }
            if until_check < count {
                until_check = SPACE_STEP;
                if disk::free_space(job.folder).is_some_and(|free| free < SPARE_SPACE) {
                    return Err(Error::new("El contenido no entra en el disco: no se extrajo nada"));
                }
            }
            until_check -= count.min(until_check);
            Ok(())
        };
        copy(content, &mut file, step).map_err(|error| match error {
            CopyError::Read(error) if error.to_string() == "stopped" => Error::new("Cancelado"),
            CopyError::Read(error) => read::broken(&format!("{}: {error}", item.path)),
            CopyError::Write(error) => unwritable(&error),
            CopyError::Stopped(error) => error,
        })?;
        file.flush().map_err(|error| unwritable(&error))?;
        finish(&file, item);
        if made.count == 0 {
            made.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        }
        made.count += 1;
        Ok(())
    };
    read::read(input, job, &mut visit)?;
    if skipped_count > 0 {
        made.notes.push(if skipped_count == 1 { "No se extrajo un elemento".into() } else { format!("No se extrajeron {skipped_count} elementos") });
        made.notes.append(&mut skipped);
        if skipped_count > MAX_NAMED {
            made.notes.push("…".into());
        }
    }
    if made.count == 0 && skipped_count > 0 {
        if made.notes.iter().any(|note| note.ends_with("protegido con contraseña")) {
            return Err(Error::new("Está protegido con contraseña, y eso no se admite"));
        }
        return Err(Error::new(format!("No se pudo extraer nada. {}", made.notes[1..].join(". "))));
    }
    Ok(made)
}

/// Creates one folder. A file with that name is not one, even through a link.
fn make_folder(path: &Path) -> std::io::Result<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists && fs::symlink_metadata(path)?.is_dir() => Ok(()),
        result => result,
    }
}

/// Date and permission to run, which are not worth an error.
fn finish(file: &fs::File, item: &Item) {
    if let Some(modified) = item.modified {
        let _ = file.set_modified(modified);
    }
    #[cfg(unix)]
    if item.is_program {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(info) = file.metadata() {
            // Who can read it can run it, but never with the identity of another user.
            let mode = info.permissions().mode() & 0o777;
            let _ = file.set_permissions(fs::Permissions::from_mode(mode | (mode & 0o444) >> 2));
        }
    }
}

fn shorten(path: &str) -> String {
    let clean: String = path.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
    match clean.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &clean[..end]),
        None => clean,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_path_leaves_the_folder() {
        for path in ["../a", "a/../../b", "/etc/passwd", "\\\\server\\a", "C:\\a", "c:a", "a\\..\\..\\b", "", "/", ".", "a/.. /b", "a/.../b", "a\0b", "./.."] {
            assert_eq!(parts(path), None, "{path}");
        }
        for (path, expected) in [("a/b.txt", vec!["a", "b.txt"]), ("./a//b/", vec!["a", "b"]), ("..a/b..", vec!["..a"])] {
            let parts = parts(path).unwrap();
            assert_eq!(parts[..expected.len()], expected[..], "{path}");
            assert!(parts.iter().all(|part| !part.contains(['/', '\\']) && part != ".."));
        }
    }
}
