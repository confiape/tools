//! Work with the user's files: PDF, archives, images, video and names.
//!
//! The content of a file can be broken or made to do harm, so nothing here
//! reads it in the process of the window. [`work`] starts a second process of
//! the program, which runs a [`Task`] in [`worker`] and writes its results in a
//! temporary folder. If it fails in any way, even by using all the memory, only
//! that process ends. Its memory goes away with it.

pub mod archive;
pub mod disk;
pub mod media;
pub mod names;
pub mod ocr;
pub mod office;
pub mod pdf;
pub mod picture;
pub mod rename;
pub mod sheet;
pub mod trash;
pub mod usage;
pub mod work;
pub mod worker;

use std::cell::{Cell, RefCell};
use std::fs::File;
#[cfg(unix)]
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Start of the old formats of Office, and of the new ones with a password.
const OLD_OFFICE: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

/// What the worker can do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    Pdf(pdf::Task),
    Sheet(sheet::Task),
    Office(office::Task),
    Archive(archive::Task),
    Picture(picture::Task),
    Media(media::Task),
    /// Reads the text of an image.
    Text,
    #[cfg(debug_assertions)]
    Fail(worker::Fail),
}

impl Task {
    /// Whether it handles each file on its own, so that one that fails does not stop the rest.
    fn is_for_each(&self) -> bool {
        match self {
            Self::Pdf(task) => task.is_for_each(),
            Self::Archive(_) => false,
            Self::Picture(_) | Self::Media(_) | Self::Sheet(_) | Self::Office(_) | Self::Text => true,
            #[cfg(debug_assertions)]
            Self::Fail(_) => true,
        }
    }

    /// Whether it opens images whose format only Android can read.
    fn reads_pictures(&self) -> bool {
        matches!(self, Self::Picture(picture::Task::Convert(_)) | Self::Pdf(pdf::Task::FromImages(_)) | Self::Text)
    }

    /// Whether it has to run in the process of the application.
    fn runs_here(&self) -> bool {
        cfg!(target_os = "android") && matches!(self, Self::Media(task) if task.needs_system())
    }
}

/// What the worker found or made with one file, or with all of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Found {
    Pdf(pdf::Info),
    Page(pdf::Shown),
    Sheet(sheet::Shown),
    Matches(sheet::Matches),
    Archive(archive::Listing),
    Metadata(picture::metadata::Metadata),
    Media(media::Info),
    Text(Vec<ocr::Row>),
    Made(Made),
}

/// Files that were written.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Made {
    /// Name of the only file, or of the first one.
    pub name: String,
    /// How many.
    pub count: usize,
    /// Bytes of the original.
    pub before: u64,
    /// Bytes of the results.
    pub after: u64,
    /// What the user should know about them.
    pub notes: Vec<String>,
}

/// File to read.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Input {
    pub name: String,
    place: Place,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Place {
    Path(NativePath),
    /// Open file that the worker inherits, for the files of other Android applications.
    #[cfg(unix)]
    Descriptor(i32),
}

/// A path as the system has it, even if it is not valid text.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NativePath {
    Text(String),
    Bytes(Vec<u8>),
}

impl From<&Path> for NativePath {
    fn from(path: &Path) -> Self {
        match path.to_str() {
            Some(text) => Self::Text(text.to_owned()),
            None => Self::Bytes(path.as_os_str().as_encoded_bytes().to_vec()),
        }
    }
}

impl NativePath {
    pub fn get(&self) -> PathBuf {
        match self {
            Self::Text(text) => text.into(),
            // SAFETY: the bytes come from `as_encoded_bytes` in another process of the same program.
            Self::Bytes(bytes) => unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(bytes.clone()) }.into(),
        }
    }
}

impl Input {
    pub fn from_path(path: &Path) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        Self { name, place: Place::Path(path.into()) }
    }

    /// The file from its start.
    pub fn open(&self) -> Result<File> {
        let file = match &self.place {
            Place::Path(path) => File::open(path.get()),
            #[cfg(unix)]
            Place::Descriptor(number) => {
                // SAFETY: the process that started this one opened it, and only this function uses it.
                let kept = std::mem::ManuallyDrop::new(unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(*number) });
                kept.try_clone().and_then(|mut file| file.seek(SeekFrom::Start(0)).map(|_| file))
            }
        };
        let file = file.map_err(|error| self.unreadable(&error))?;
        let info = file.metadata().map_err(|error| self.unreadable(&error))?;
        // Reading a pipe or a device could wait forever.
        if info.is_file() { Ok(file) } else { Err(Error::new(format!("«{}» no es un archivo", self.name))) }
    }

    /// Path in the disk, when it has one.
    pub fn path(&self) -> Option<PathBuf> {
        match &self.place {
            Place::Path(path) => Some(path.get()),
            #[cfg(unix)]
            Place::Descriptor(_) => None,
        }
    }

    /// All its content, without loading it: the system reads each part when it is used.
    pub fn map(&self) -> Result<memmap2::Mmap> {
        let file = self.open()?;
        // SAFETY: nothing here changes it. If another program does, the content
        // is wrong or this process ends, which is what it is for.
        let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|error| self.unreadable(&error))?;
        if map.is_empty() { Err(Error::new(format!("«{}» está vacío", self.name))) } else { Ok(map) }
    }

    fn unreadable(&self, error: &std::io::Error) -> Error {
        Error::new(format!("No se pudo leer «{}»: {}", self.name, disk::explain(error)))
    }
}

/// Error while writing the results.
pub fn unwritable(error: &std::io::Error) -> Error {
    Error::new(format!("No se pudo guardar: {}", disk::explain(error)))
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Message {
    /// Starts with this file.
    Start(usize),
    /// Part done, from 0 to 1 or negative when unknown, and what it is doing.
    Progress(f32, String),
    /// Ended with this file, or with all of them if they go together.
    Done(usize, std::result::Result<Found, String>),
    End,
}

/// The running task, as the code that does it sees it.
pub struct Job<'a> {
    pub inputs: &'a [Input],
    /// Where the results go. It starts empty.
    pub folder: &'a Path,
    report: &'a dyn Fn(Message),
    is_cancelled: &'a AtomicBool,
    last: Cell<Option<Instant>>,
    /// Results of the current file, which are deleted if it fails.
    made: RefCell<Vec<PathBuf>>,
}

impl<'a> Job<'a> {
    pub fn new(inputs: &'a [Input], folder: &'a Path, report: &'a dyn Fn(Message), is_cancelled: &'a AtomicBool) -> Self {
        Self { inputs, folder, report, is_cancelled, last: Cell::new(None), made: RefCell::default() }
    }

    /// Fails when the user cancelled.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled.load(Ordering::Relaxed) { Err(Error::new("Cancelado")) } else { Ok(()) }
    }

    /// Same, and tells how much is done. Cheap: it can be called very often.
    pub fn progress(&self, done: u64, total: u64, label: &str) -> Result<()> {
        self.check()?;
        let now = Instant::now();
        if self.last.get().is_none_or(|last| now - last > Duration::from_millis(80)) {
            self.last.set(Some(now));
            let part = if total == 0 { -1.0 } else { (done as f64 / total as f64).min(1.0) as f32 };
            (self.report)(Message::Progress(part, label.to_owned()));
        }
        Ok(())
    }

    /// New file for a result. The name changes if there is one already.
    pub fn create(&self, name: &str) -> Result<(File, PathBuf)> {
        let created = disk::create(self.folder, &names::clean(name)).map_err(|error| unwritable(&error))?;
        self.made.borrow_mut().push(created.1.clone());
        Ok(created)
    }

    /// Runs the task with one file, or with all, and tells how it ended.
    fn step(&self, at: usize, action: impl FnOnce() -> Result<Found>) {
        self.made.borrow_mut().clear();
        (self.report)(Message::Start(at));
        let result = action();
        if result.is_err() {
            for path in self.made.borrow().iter() {
                let _ = std::fs::remove_file(path);
            }
        }
        (self.report)(Message::Done(at, result.map_err(|error| error.message)));
    }
}

/// Copies telling how much, and stops if the user cancels.
pub fn copy(from: &mut dyn std::io::Read, to: &mut dyn std::io::Write, mut step: impl FnMut(u64) -> Result<()>) -> std::result::Result<u64, CopyError> {
    let mut buffer = vec![0; 128 * 1024];
    let mut total = 0;
    loop {
        let count = match from.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(CopyError::Read(error)),
        };
        to.write_all(&buffer[..count]).map_err(CopyError::Write)?;
        total += count as u64;
        step(count as u64).map_err(CopyError::Stopped)?;
    }
}

#[derive(Debug)]
pub enum CopyError {
    Read(std::io::Error),
    Write(std::io::Error),
    /// Cancelled, or over some limit.
    Stopped(Error),
}

/// Runs one task without another process, for tests.
#[cfg(test)]
pub fn perform(task: Task, inputs: &[Input], folder: &Path) -> Vec<std::result::Result<Found, String>> {
    let out = std::cell::RefCell::new(Vec::new());
    let report = |message| {
        if let Message::Done(_, result) = message {
            out.borrow_mut().push(result);
        }
    };
    worker::perform(&task, &Job::new(inputs, folder, &report, &AtomicBool::new(false)), &[]);
    out.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_survive_the_trip() {
        let paths = [
            PathBuf::from("/tmp/año nuevo/😀.pdf"),
            #[cfg(unix)]
            <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"/tmp/\xff\xfe".to_vec()).into(),
        ];
        for path in paths {
            let text = serde_json::to_string(&NativePath::from(&*path)).unwrap();
            assert_eq!(serde_json::from_str::<NativePath>(&text).unwrap().get(), path);
        }
    }

    #[test]
    fn explains_what_cannot_be_read() {
        let folder = disk::tests::Scratch::new();
        let message = |path: &Path| Input::from_path(path).map().unwrap_err().message;
        assert_eq!(message(&folder.0.join("no.pdf")), "No se pudo leer «no.pdf»: No existe: se movió o se borró");
        assert!(message(&folder.file("a.pdf", "")).contains("vacío"));
        assert!(Input::from_path(&folder.0).open().is_err());
    }
}
