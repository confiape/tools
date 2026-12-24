//! Makes an archive from files and folders.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use flate2::Compression;
use flate2::write::GzEncoder;

use super::Format;
use crate::error::{Error, Result};
use crate::files::{Job, Made, disk, names, unwritable};

struct Entry {
    path: String,
    /// None for folders.
    source: Option<Source>,
    size: u64,
    modified: Option<SystemTime>,
    is_program: bool,
}

enum Source {
    Input(usize),
    Path(PathBuf),
}

/// Already compressed: trying again takes time and saves nothing.
const PACKED: [&str; 34] = [
    "7z", "aac", "apk", "avi", "avif", "br", "bz2", "docx", "epub", "flac", "gif", "gz", "heic", "jar", "jpeg", "jpg", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "odt", "ogg", "opus", "png", "pptx", "rar", "webm", "webp", "xlsx", "xz", "zip",
    "zst",
];

const MAX_DEPTH: usize = 90;

/// Everything that goes in, and how many links and special files do not.
fn collect(job: &Job) -> Result<(Vec<Entry>, usize)> {
    let (mut entries, mut left_out) = (Vec::new(), 0);
    let mut names = HashSet::new();
    for (at, input) in job.inputs.iter().enumerate() {
        // Two files with the same name can come from different folders.
        let name = names::clean(&input.name);
        let name = std::iter::once(name.clone()).chain((1..).map(|copy| disk::numbered(&name, copy))).find(|name| names.insert(name.to_lowercase())).expect("there is always another number");
        match input.path().filter(|path| path.is_dir()) {
            Some(folder) => walk(&folder, name, 0, job, &mut entries, &mut left_out)?,
            None => {
                let info = input.open()?.metadata().map_err(|error| unreadable(&input.name, &error))?;
                entries.push(entry(name, Some(Source::Input(at)), &info));
            }
        }
    }
    Ok((entries, left_out))
}

fn unreadable(name: &str, error: &io::Error) -> Error {
    Error::new(format!("No se pudo leer «{name}»: {}", disk::explain(error)))
}

fn entry(path: String, source: Option<Source>, info: &fs::Metadata) -> Entry {
    #[cfg(unix)]
    let is_program = std::os::unix::fs::PermissionsExt::mode(&info.permissions()) & 0o100 != 0;
    #[cfg(not(unix))]
    let is_program = false;
    Entry { path, size: if source.is_some() { info.len() } else { 0 }, source, modified: info.modified().ok(), is_program }
}

fn walk(folder: &Path, path: String, depth: usize, job: &Job, entries: &mut Vec<Entry>, left_out: &mut usize) -> Result<()> {
    job.progress(0, 0, "Buscando archivos")?;
    if depth > MAX_DEPTH || entries.len() >= super::MAX_ENTRIES {
        return Err(Error::new(format!("«{path}» tiene demasiados archivos o carpetas")));
    }
    let failed = |error: io::Error| unreadable(&path, &error);
    entries.push(entry(path.clone(), None, &fs::metadata(folder).map_err(failed)?));
    let mut items = fs::read_dir(folder).and_then(|items| items.collect::<io::Result<Vec<_>>>()).map_err(failed)?;
    items.sort_by_key(fs::DirEntry::file_name);
    for item in items {
        // Its type without following links: one could lead to the same folder again.
        let kind = item.file_type().map_err(failed)?;
        let name = item.file_name().to_string_lossy().into_owned();
        // The one where this archive is being written can be here.
        if name.starts_with(disk::PREFIX) {
            continue;
        }
        let inside = format!("{path}/{name}");
        if kind.is_dir() {
            walk(&item.path(), inside, depth + 1, job, entries, left_out)?;
        } else if kind.is_file() {
            let info = item.metadata().map_err(|error| unreadable(&inside, &error))?;
            entries.push(entry(inside, Some(Source::Path(item.path())), &info));
        } else {
            *left_out += 1;
        }
    }
    Ok(())
}

/// Content of a file with exactly the size that was told, with its progress.
struct Content<'a> {
    file: File,
    left: u64,
    done: &'a mut u64,
    total: u64,
    label: &'a str,
    job: &'a Job<'a>,
    /// Why it stopped, since the archivers only tell that it did.
    reason: &'a RefCell<Option<Error>>,
}

impl Read for Content<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Err(error) = self.job.progress(*self.done, self.total, self.label) {
            *self.reason.borrow_mut() = Some(error);
            return Err(io::Error::other("stopped"));
        }
        let most = buffer.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let count = self.file.read(&mut buffer[..most]).inspect_err(|error| *self.reason.borrow_mut() = Some(unreadable(self.label, error)))?;
        if count == 0 {
            *self.reason.borrow_mut() = Some(Error::new(format!("«{}» cambió mientras se leía. Vuelve a intentarlo.", self.label)));
            return Err(io::Error::other("changed"));
        }
        self.left -= count as u64;
        *self.done += count as u64;
        Ok(count)
    }
}

enum Writer {
    Zip(Box<zip::ZipWriter<BufWriter<File>>>),
    Tar(Box<tar::Builder<GzEncoder<BufWriter<File>>>>),
    Seven(Box<sevenz_rust2::ArchiveWriter<BufWriter<File>>>),
}

/// The formats have different errors, but nearly all are of the disk.
fn failed(error: impl Into<io::Error>) -> Error {
    unwritable(&error.into())
}

fn failed_seven(error: sevenz_rust2::Error) -> Error {
    match error {
        sevenz_rust2::Error::Io(error, _) => unwritable(&error),
        error => Error::new(format!("No se pudo crear el 7z: {error}")),
    }
}

impl Writer {
    fn new(format: Format, file: File) -> Result<Self> {
        let file = BufWriter::with_capacity(256 * 1024, file);
        Ok(match format {
            Format::Zip => Self::Zip(Box::new(zip::ZipWriter::new(file))),
            Format::TarGz => Self::Tar(Box::new(tar::Builder::new(GzEncoder::new(file, Compression::new(6))))),
            Format::SevenZ => Self::Seven(Box::new(sevenz_rust2::ArchiveWriter::new(file).map_err(failed_seven)?)),
        })
    }

    fn add(&mut self, entry: &Entry, content: Option<&mut Content>) -> Result<()> {
        let is_packed = PACKED.contains(&names::extension(&entry.path).as_str());
        let mode = if entry.is_program || entry.source.is_none() { 0o755 } else { 0o644 };
        match self {
            Self::Zip(writer) => {
                let method = if is_packed { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
                let mut options = zip::write::SimpleFileOptions::default().compression_method(method).unix_permissions(mode).large_file(entry.size > 0xf000_0000);
                if let Some(time) = entry.modified.and_then(zip_time) {
                    options = options.last_modified_time(time);
                }
                match content {
                    None => writer.add_directory(&*entry.path, options).map_err(failed),
                    Some(content) => {
                        writer.start_file(&*entry.path, options).map_err(failed)?;
                        io::copy(content, writer).map(drop).map_err(failed)
                    }
                }
            }
            Self::Tar(writer) => {
                let mut header = tar::Header::new_gnu();
                header.set_mode(mode);
                header.set_size(entry.size);
                header.set_uid(0);
                header.set_gid(0);
                let seconds = entry.modified.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
                header.set_mtime(seconds.map_or(0, |time| time.as_secs()));
                header.set_entry_type(if content.is_some() { tar::EntryType::Regular } else { tar::EntryType::Directory });
                match content {
                    None => writer.append_data(&mut header, format!("{}/", entry.path), io::empty()),
                    Some(content) => writer.append_data(&mut header, &entry.path, content),
                }
                .map_err(failed)
            }
            Self::Seven(writer) => {
                use sevenz_rust2::{ArchiveEntry, EncoderConfiguration, EncoderMethod, encoder_options::Lzma2Options};
                let method = if is_packed { EncoderConfiguration::new(EncoderMethod::COPY) } else { Lzma2Options::from_level(5).into() };
                writer.set_content_methods(vec![method]);
                let mut item = if content.is_some() { ArchiveEntry::new_file(&entry.path) } else { ArchiveEntry::new_directory(&entry.path) };
                if let Some(time) = entry.modified.and_then(|time| time.try_into().ok()) {
                    item.last_modified_date = time;
                    item.has_last_modified_date = true;
                }
                // As the programs for Linux do: the permissions in the high part.
                item.has_windows_attributes = true;
                let kind = if content.is_some() { (0o100_000, 0x20) } else { (0o040_000, 0x10) };
                item.windows_attributes = (kind.0 | mode) << 16 | 0x8000 | kind.1;
                writer.push_archive_entry(item, content).map(drop).map_err(failed_seven)
            }
        }
    }

    fn finish(self) -> Result<()> {
        let file = match self {
            Self::Zip(writer) => writer.finish().map_err(failed)?,
            Self::Tar(writer) => writer.into_inner().and_then(GzEncoder::finish).map_err(failed)?,
            Self::Seven(writer) => writer.finish().map_err(failed)?,
        };
        file.into_inner().map(drop).map_err(|error| failed(error.into_error()))
    }
}

/// Local time, without its zone: the format has no place for it.
fn zip_time(time: SystemTime) -> Option<zip::DateTime> {
    let time = jiff::Timestamp::try_from(time).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system());
    zip::DateTime::from_date_and_time(time.year().try_into().ok()?, time.month() as u8, time.day() as u8, time.hour() as u8, time.minute() as u8, time.second() as u8).ok()
}

pub fn run(format: Format, name: &str, job: &Job) -> Result<Made> {
    let (entries, left_out) = collect(job)?;
    let total = entries.iter().map(|entry| entry.size).sum();
    let count = entries.iter().filter(|entry| entry.source.is_some()).count();
    let (file, path) = job.create(name)?;
    let mut writer = Writer::new(format, file)?;
    let mut done = 0;
    for entry in &entries {
        let reason = RefCell::new(None);
        let result = match &entry.source {
            None => writer.add(entry, None),
            Some(source) => {
                let file = match source {
                    Source::Input(at) => job.inputs[*at].open()?,
                    Source::Path(path) => File::open(path).map_err(|error| unreadable(&entry.path, &error))?,
                };
                // An empty 7z entry has no stream.
                let mut content = Content { file, left: entry.size, done: &mut done, total, label: &entry.path, job, reason: &reason };
                writer.add(entry, Some(&mut content))
            }
        };
        result.map_err(|error| reason.take().unwrap_or(error))?;
    }
    writer.finish()?;
    let mut made = Made { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), count: 1, before: total, after: path.metadata().map_or(0, |info| info.len()), notes: Vec::new() };
    made.notes.push(if count == 1 { "1 archivo dentro".into() } else { format!("{count} archivos dentro") });
    if left_out > 0 {
        made.notes.push(if left_out == 1 { "un enlace o archivo especial quedó fuera".into() } else { format!("{left_out} enlaces o archivos especiales quedaron fuera") });
    }
    Ok(made)
}
