//! Goes through the entries of an archive of any format, one at a time.

use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use flate2::read::MultiGzDecoder;
use bzip2::read::MultiBzDecoder;
use lzma_rust2::XzReader;

use crate::error::{Error, Result};
use crate::files::{Input, Job, names};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    Link,
    /// Devices, pipes and others.
    Special,
}

pub struct Item<'a> {
    pub path: &'a str,
    pub kind: Kind,
    /// What the archive says, which can be false.
    pub size: u64,
    pub modified: Option<SystemTime>,
    #[cfg_attr(windows, expect(dead_code, reason = "Windows has no such mark"))]
    pub is_program: bool,
    pub is_encrypted: bool,
}

/// Gets each entry with its content, which may be left without reading.
pub type Visit<'v> = dyn FnMut(&Item, &mut dyn Read) -> Result<()> + 'v;

/// Memory for the dictionaries of the compression.
const MEMORY_KB: usize = if cfg!(target_os = "android") { 300 * 1024 } else { 1100 * 1024 };

/// Zeros that can follow the last entry of a TAR.
const MAX_REST: u64 = 256 << 20;

/// Counts what was read from the archive, for the progress.
struct Counted<R> {
    inner: R,
    count: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.count.set(self.count.get() + count as u64);
        Ok(count)
    }
}

pub fn broken(error: &dyn std::fmt::Display) -> Error {
    eprintln!("archive: {error}");
    Error::new("Está dañado o incompleto: no se puede leer completo")
}

/// Calls `visit` for each entry, and gives the name of the format.
pub fn read(input: &Input, job: &Job, visit: &mut Visit) -> Result<String> {
    let mut file = input.open()?;
    let total = file.metadata().map_or(0, |info| info.len());
    let mut start = Vec::new();
    let begin = |file: &mut File| file.seek(SeekFrom::Start(0)).map_err(|error| broken(&error));
    (&mut file).take(512).read_to_end(&mut start).map_err(|error| broken(&error))?;
    begin(&mut file)?;
    let has = |mark: &[u8]| start.starts_with(mark);

    if has(b"PK\x03\x04") || has(b"PK\x05\x06") || has(b"PK\x07\x08") {
        return zip(file, job, visit).map(|()| "ZIP".into());
    }
    if has(b"7z\xbc\xaf\x27\x1c") {
        return seven(file, job, visit).map(|()| "7z".into());
    }
    let count = Rc::new(Cell::new(0));
    let counted = |file| Counted { inner: BufReader::with_capacity(64 * 1024, file), count: count.clone() };
    let progress = || job.progress(count.get(), total, "");
    if is_tar(&start) {
        return tar(counted(file), &progress, visit).map(|()| "TAR".into());
    }
    type Open = fn(Counted<BufReader<File>>) -> Box<dyn Read>;
    let (name, open): (_, Open) = if has(b"\x1f\x8b") {
        ("GZ", |file| Box::new(MultiGzDecoder::new(file)))
    } else if has(b"\xfd7zXZ\0") {
        ("XZ", |file| Box::new(XzReader::new_mem_limit(file, true, MEMORY_KB as u32)))
    } else if has(b"BZh") {
        ("BZ2", |file| Box::new(MultiBzDecoder::new(file)))
    } else {
        return Err(Error::new(match () {
            () if has(b"Rar!") => "Los archivos RAR no se admiten",
            () if has(b"\x28\xb5\x2f\xfd") => "Los archivos ZST no se admiten",
            () => "No es un archivo comprimido de un formato conocido: ZIP, 7z, TAR, GZ, BZ2 o XZ",
        }));
    };
    let mut inside = Vec::new();
    open(counted(file)).take(512).read_to_end(&mut inside).map_err(|error| broken(&error))?;
    count.set(0);
    let content = open(counted(input.open()?));
    if is_tar(&inside) {
        return tar(content, &progress, visit).map(|()| format!("TAR.{name}"));
    }
    // A single file: its name is the one of the archive, without the last extension.
    let mut content = Watched { inner: content, progress: &progress, stopped: None };
    let item = Item { path: names::stem(&input.name), kind: Kind::File, size: 0, modified: None, is_program: false, is_encrypted: false };
    visit(&item, &mut content)?;
    Ok(name.into())
}

/// Tells the progress while the content is read.
struct Watched<'a, R> {
    inner: R,
    progress: &'a dyn Fn() -> Result<()>,
    stopped: Option<Error>,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Err(error) = (self.progress)() {
            self.stopped = Some(error);
            return Err(io::Error::other("stopped"));
        }
        self.inner.read(buffer)
    }
}

fn is_tar(start: &[u8]) -> bool {
    let Some(header) = start.get(..512) else { return false };
    if header.get(257..262) == Some(b"ustar") {
        return true;
    }
    // The oldest ones have no mark, but have a sum of their header.
    let told = std::str::from_utf8(&header[148..156]).ok().and_then(|text| u32::from_str_radix(text.trim_matches(['\0', ' ']), 8).ok());
    let sum = header.iter().enumerate().map(|(at, &byte)| if (148..156).contains(&at) { 32 } else { u32::from(byte) }).sum::<u32>();
    header[0] != 0 && told == Some(sum)
}

fn tar(source: impl Read, progress: &dyn Fn() -> Result<()>, visit: &mut Visit) -> Result<()> {
    let mut archive = tar::Archive::new(source);
    for entry in archive.entries().map_err(|error| broken(&error))? {
        progress()?;
        let mut entry = entry.map_err(|error| broken(&error))?;
        let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let header = entry.header();
        let kind = match header.entry_type() {
            tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::GNUSparse => Kind::File,
            tar::EntryType::Directory => Kind::Folder,
            tar::EntryType::Link | tar::EntryType::Symlink => Kind::Link,
            // Notes for the whole archive, such as the version of git.
            tar::EntryType::XGlobalHeader => continue,
            _ => Kind::Special,
        };
        let item = Item {
            path: &path,
            kind,
            size: entry.size(),
            modified: header.mtime().ok().and_then(|seconds| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))),
            is_program: header.mode().is_ok_and(|mode| mode & 0o100 != 0),
            is_encrypted: false,
        };
        visit(&item, &mut Watched { inner: &mut entry, progress, stopped: None })?;
    }
    // Up to the end, where the compression has the sum that tells whether it is complete.
    let mut rest = archive.into_inner().take(MAX_REST);
    io::copy(&mut Watched { inner: &mut rest, progress, stopped: None }, &mut io::sink()).map_err(|error| broken(&error))?;
    Ok(())
}

fn zip(file: File, job: &Job, visit: &mut Visit) -> Result<()> {
    let mut archive = zip::ZipArchive::new(BufReader::with_capacity(64 * 1024, file)).map_err(|error| broken(&error))?;
    if archive.len() > super::MAX_ENTRIES {
        return Err(super::too_many());
    }
    // By index, the size that the list tells is known before opening each one.
    let total: u64 = (0..archive.len()).filter_map(|at| Some(archive.by_index_data(at).ok()?.compressed_size())).sum();
    let mut done = 0;
    for at in 0..archive.len() {
        // The reader is made even for methods that are not known, which only fail when they are read.
        let entry = archive.by_index_raw(at).map_err(|error| broken(&error))?;
        let raw = entry.name_raw();
        let path = match std::str::from_utf8(raw) {
            Ok(text) => text.to_owned(),
            Err(_) => entry.name().map_or_else(|_| String::from_utf8_lossy(raw).into_owned(), std::borrow::Cow::into_owned),
        };
        let mode = entry.unix_mode();
        let kind = match mode.map(|mode| mode & 0o170_000) {
            _ if entry.is_symlink() => Kind::Link,
            Some(0o010_000 | 0o020_000 | 0o060_000 | 0o140_000) => Kind::Special,
            _ if entry.is_dir() || path.ends_with(['/', '\\']) => Kind::Folder,
            _ => Kind::File,
        };
        let (size, packed, method) = (entry.size(), entry.compressed_size(), entry.compression());
        let modified = entry.last_modified().and_then(|time| {
            let time = jiff::civil::date(time.year() as i16, 1, 1).with().month(time.month() as i8).day(time.day() as i8).build().ok()?.at(time.hour() as i8, time.minute() as i8, 0, 0).with().second(time.second().min(59) as i8).build().ok()?;
            let seconds = time.to_zoned_datetime(jiff::tz::TimeZone::system()).ok()?.timestamp().as_second();
            SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds.try_into().ok()?))
        });
        let item = Item { path: &path, kind, size, modified, is_program: mode.is_some_and(|mode| mode & 0o100 != 0), is_encrypted: entry.encrypted() };
        drop(entry);
        let progress = || job.progress(done, total, "");
        if item.is_encrypted || kind != Kind::File {
            visit(&item, &mut io::empty())?;
        } else {
            match archive.by_index(at) {
                Ok(mut entry) => visit(&item, &mut Watched { inner: &mut entry, progress: &progress, stopped: None })?,
                Err(zip::result::ZipError::UnsupportedArchive(_)) => return Err(Error::new(format!("«{path}» usa una compresión que no se admite: {method}"))),
                Err(error) => return Err(broken(&error)),
            }
        }
        done += packed;
    }
    Ok(())
}

fn seven(file: File, job: &Job, visit: &mut Visit) -> Result<()> {
    use sevenz_rust2::{ArchiveReader, Error as Wrong, Password};
    let explain = |error: Wrong| match error {
        Wrong::PasswordRequired | Wrong::MaybeBadPassword(_) => Error::new("Está protegido con contraseña, y eso no se admite"),
        Wrong::UnsupportedCompressionMethod(name) if name.contains("AES") => Error::new("Está protegido con contraseña, y eso no se admite"),
        Wrong::UnsupportedCompressionMethod(name) => Error::new(format!("Usa una compresión que no se admite: {name}")),
        Wrong::MaxMemLimited { .. } => Error::new("Necesita demasiada memoria para abrirse"),
        error => broken(&error),
    };
    let mut reader = ArchiveReader::new_with_memory_limit(BufReader::with_capacity(64 * 1024, file), Password::empty(), MEMORY_KB).map_err(explain)?;
    // More threads need more memory.
    reader.set_thread_count(if cfg!(target_os = "android") { 1 } else { 4 });
    if reader.archive().files.len() > super::MAX_ENTRIES {
        return Err(super::too_many());
    }
    let total: u64 = reader.archive().files.iter().fold(0, |sum, file| sum.saturating_add(file.size()));
    let mut done = 0_u64;
    let mut stopped = None;
    let mut item_of = |entry: &sevenz_rust2::ArchiveEntry, content: &mut dyn Read| {
        // The unix mode is in the high part when the lowest bit of it is set.
        let mode = if entry.windows_attributes & 0x8000 != 0 { entry.windows_attributes >> 16 } else { 0 };
        const REPARSE_POINT: u32 = 0x400;
        let kind = match mode & 0o170_000 {
            _ if entry.windows_attributes & REPARSE_POINT != 0 => Kind::Link,
            0o120_000 => Kind::Link,
            0o010_000 | 0o020_000 | 0o060_000 | 0o140_000 => Kind::Special,
            _ if entry.is_directory => Kind::Folder,
            _ => Kind::File,
        };
        // In tenths of a microsecond, from 1601.
        let ticks = u64::from(entry.last_modified_date).checked_sub(11_644_473_600 * 10_000_000).filter(|_| entry.has_last_modified_date);
        let modified = ticks.and_then(|ticks| SystemTime::UNIX_EPOCH.checked_add(Duration::from_micros(ticks / 10)));
        let item = Item { path: &entry.name, kind, size: entry.size, modified, is_program: mode & 0o100 != 0, is_encrypted: false };
        let progress = || job.progress(done, total, "");
        let result = progress().and_then(|()| visit(&item, &mut Watched { inner: content, progress: &progress, stopped: None }));
        done = done.saturating_add(entry.size);
        result.is_err().then(|| stopped = result.err());
        Ok(stopped.is_none())
    };
    if job.folder.as_os_str().is_empty() {
        // Only for the list: nothing has to be decompressed.
        let archive = reader.archive();
        for entry in &archive.files {
            if !item_of(entry, &mut io::empty()).map_err(explain)? {
                break;
            }
        }
    } else {
        let mut is_first_error = true;
        reader
            .for_each_entries(|entry, content| {
                let goes_on = item_of(entry, content)?;
                if !goes_on && std::mem::take(&mut is_first_error) {
                    return Err(Wrong::Other("stopped".into()));
                }
                Ok(goes_on)
            })
            .or_else(|error| if is_first_error { Err(explain(error)) } else { Ok(()) })?;
    }
    match stopped {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
