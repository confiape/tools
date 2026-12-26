//! What each folder of a disk takes. Only names and sizes are read, never the content.
//!
//! The folders stay in memory, but not their files, which can be millions: those of one
//! folder are read again with [`list`] when it is shown.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Files that are kept of each list. The rest are only added up.
pub const MAX_FILES: usize = 200;
const REPORT: Duration = Duration::from_millis(100);

enum Kind {
    Folder,
    /// The start of another disk, which does not take space of this one.
    #[cfg_attr(not(unix), allow(dead_code))]
    OtherDisk,
    File,
}

struct Entry {
    name: OsString,
    kind: Kind,
    size: u64,
    /// Same number, same file under another name. Unknown in some disks.
    id: Option<u64>,
    /// It is known to have several names.
    is_linked: bool,
}

struct Folder {
    name: Box<OsStr>,
    /// The first one is its own parent.
    parent: u32,
    size: u64,
    files: u64,
    is_gone: bool,
}

/// A file, with the space that it takes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct File {
    pub size: u64,
    pub name: OsString,
    /// Number of its folder.
    pub folder: usize,
    /// It has other names, so its space is not only of this one.
    pub is_linked: bool,
}

/// The biggest files seen, without keeping the others.
#[derive(Default)]
struct Biggest(BinaryHeap<Reverse<File>>);

impl Biggest {
    fn add(&mut self, size: u64, file: impl FnOnce() -> File) {
        if self.0.len() < MAX_FILES || self.0.peek().is_some_and(|least| least.0.size < size) {
            self.0.push(Reverse(file()));
            if self.0.len() > MAX_FILES {
                self.0.pop();
            }
        }
    }

    fn sorted(self) -> Vec<File> {
        self.0.into_sorted_vec().into_iter().map(|file| file.0).collect()
    }
}

/// The files that are directly in a folder, the biggest first.
#[derive(Debug, Default, PartialEq)]
pub struct Listing {
    pub files: Vec<File>,
    /// All of them, also those that are not in the list.
    pub count: u64,
    pub size: u64,
}

pub struct Usage {
    root: PathBuf,
    /// Each one is after its parent.
    folders: Vec<Folder>,
    biggest: Vec<File>,
    /// Folders that could not be read, or not whole, and why.
    pub unread: Vec<(PathBuf, String)>,
    /// Folders where another disk starts.
    pub other_disks: Vec<PathBuf>,
}

impl Usage {
    /// Measures a folder. `None` if it was cancelled.
    pub fn measure(root: &Path, report: &dyn Fn(u64, u64), is_cancelled: &AtomicBool) -> io::Result<Option<Self>> {
        let first = Folder { name: Box::default(), parent: 0, size: 0, files: 0, is_gone: false };
        let mut usage = Self { root: root.to_path_buf(), folders: vec![first], biggest: Vec::new(), unread: Vec::new(), other_disks: Vec::new() };
        let disk = system::disk(root)?;
        let mut biggest = Biggest::default();
        let mut seen = HashSet::new();
        let (mut files, mut total) = (0, 0);
        let mut last = Instant::now();
        let mut pending = vec![0];
        while let Some(at) = pending.pop() {
            let path = usage.path(at);
            let result = system::read(&path, disk, &mut |entry| {
                match entry.kind {
                    Kind::Folder => {
                        pending.push(usage.folders.len());
                        usage.folders.push(Folder { name: entry.name.into(), parent: at as u32, size: 0, files: 0, is_gone: false });
                    }
                    Kind::OtherDisk => usage.other_disks.push(path.join(entry.name)),
                    Kind::File => {
                        files += 1;
                        usage.folders[at].files += 1;
                        if entry.id.is_none_or(|id| seen.insert(id)) {
                            total += entry.size;
                            usage.folders[at].size += entry.size;
                            biggest.add(entry.size, || File { size: entry.size, name: entry.name, folder: at, is_linked: entry.is_linked });
                        }
                    }
                }
                if last.elapsed() > REPORT {
                    last = Instant::now();
                    report(files, total);
                }
                !is_cancelled.load(Ordering::Relaxed)
            });
            if is_cancelled.load(Ordering::Relaxed) {
                return Ok(None);
            }
            match result {
                Err(error) if at == 0 && files == 0 && usage.folders.len() == 1 => return Err(error),
                // It was deleted meanwhile.
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => usage.unread.push((path, super::disk::explain(&error))),
                Ok(()) => {}
            }
        }
        for at in (1..usage.folders.len()).rev() {
            let Folder { parent, size, files, .. } = usage.folders[at];
            let parent = &mut usage.folders[parent as usize];
            parent.size += size;
            parent.files += files;
        }
        usage.biggest = biggest.sorted();
        Ok(Some(usage))
    }

    pub fn path(&self, folder: usize) -> PathBuf {
        let mut names = Vec::new();
        let mut at = folder;
        while at != 0 {
            names.push(&self.folders[at].name);
            at = self.folders[at].parent as usize;
        }
        let mut path = self.root.clone();
        path.extend(names.into_iter().rev().map(|name| &**name));
        path
    }

    pub fn name(&self, folder: usize) -> &OsStr {
        &self.folders[folder].name
    }

    pub fn parent(&self, folder: usize) -> Option<usize> {
        (folder != 0).then(|| self.folders[folder].parent as usize)
    }

    pub fn size(&self, folder: usize) -> u64 {
        self.folders[folder].size
    }

    /// Files in it and in all the folders below.
    pub fn files(&self, folder: usize) -> u64 {
        self.folders[folder].files
    }

    /// The folders that are directly in one, the biggest first.
    pub fn folders(&self, parent: usize) -> Vec<usize> {
        let mut found: Vec<usize> = (1..self.folders.len()).filter(|&at| self.folders[at].parent as usize == parent && !self.folders[at].is_gone).collect();
        found.sort_by(|&a, &b| self.size(b).cmp(&self.size(a)).then_with(|| self.name(a).cmp(self.name(b))));
        found
    }

    /// The biggest files of all the folders.
    pub fn biggest(&self) -> &[File] {
        &self.biggest
    }

    fn is_gone(&self, folder: usize) -> bool {
        self.folders[folder].is_gone || self.parent(folder).is_some_and(|parent| self.is_gone(parent))
    }

    fn subtract(&mut self, folder: usize, size: u64, files: u64) {
        let mut next = Some(folder);
        while let Some(at) = next {
            let folder = &mut self.folders[at];
            folder.size = folder.size.saturating_sub(size);
            folder.files = folder.files.saturating_sub(files);
            next = self.parent(at);
        }
    }

    /// The folder is no longer there.
    pub fn remove_folder(&mut self, folder: usize) {
        let Some(parent) = self.parent(folder).filter(|_| !self.is_gone(folder)) else { return };
        self.subtract(parent, self.size(folder), self.files(folder));
        self.folders[folder].is_gone = true;
        let mut biggest = std::mem::take(&mut self.biggest);
        biggest.retain(|file| !self.is_gone(file.folder));
        self.biggest = biggest;
    }

    /// The file is no longer there. With other names, its space is still taken.
    pub fn remove_file(&mut self, file: &File) {
        self.subtract(file.folder, if file.is_linked { 0 } else { file.size }, 1);
        self.biggest.retain(|other| (other.folder, &other.name) != (file.folder, &file.name));
    }
}

/// Reads the files of one folder, whose number they will have.
pub fn list(path: &Path, folder: usize, is_cancelled: &AtomicBool) -> io::Result<Listing> {
    let mut listing = Listing::default();
    let mut biggest = Biggest::default();
    system::read(path, system::disk(path)?, &mut |entry| {
        if let Kind::File = entry.kind {
            listing.count += 1;
            listing.size += entry.size;
            biggest.add(entry.size, || File { size: entry.size, name: entry.name, folder, is_linked: entry.is_linked });
        }
        !is_cancelled.load(Ordering::Relaxed)
    })?;
    listing.files = biggest.sorted();
    Ok(listing)
}

/// Any system, with what the standard library tells. Links are not followed nor counted.
#[cfg(not(unix))]
fn read_plain(folder: &Path, each: &mut dyn FnMut(Entry) -> bool) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(info) = entry.metadata() else { continue };
        let kind = match info.file_type() {
            kind if kind.is_symlink() => continue,
            kind if kind.is_dir() => Kind::Folder,
            _ => Kind::File,
        };
        if !each(Entry { name: entry.file_name(), kind, size: info.len(), id: None, is_linked: false }) {
            break;
        }
    }
    Ok(())
}

#[cfg(unix)]
mod system {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    pub fn disk(folder: &Path) -> io::Result<u64> {
        Ok(std::fs::metadata(folder)?.dev())
    }

    /// Calls `each` with every entry until it returns false.
    pub fn read(folder: &Path, disk: u64, each: &mut dyn FnMut(Entry) -> bool) -> io::Result<()> {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let info = match entry.metadata() {
                Ok(info) => info,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let kind = match info.file_type() {
                kind if kind.is_symlink() => continue,
                kind if kind.is_dir() => if info.dev() == disk { Kind::Folder } else { Kind::OtherDisk },
                _ => Kind::File,
            };
            let is_linked = info.nlink() > 1;
            // What it takes, which is less than its length in a file with holes.
            if !each(Entry { name: entry.file_name(), kind, size: info.blocks() * 512, id: is_linked.then(|| info.ino()), is_linked }) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::mem::offset_of;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY, FileIdBothDirectoryInfo, GetFileInformationByHandleEx,
    };

    /// Set in the links and in the folders where another disk starts. Those of OneDrive do not have it.
    const NAME_SURROGATE: u32 = 0x2000_0000;

    /// Another disk only starts at a link, and links are not followed.
    pub fn disk(folder: &Path) -> io::Result<u64> {
        std::fs::metadata(folder).map(|_| 0)
    }

    /// Calls `each` with every entry until it returns false. The folder tells the space and
    /// the number of each file, so none has to be opened.
    pub fn read(folder: &Path, _disk: u64, each: &mut dyn FnMut(Entry) -> bool) -> io::Result<()> {
        let handle = std::fs::OpenOptions::new().access_mode(FILE_LIST_DIRECTORY).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(folder)?;
        // Of 8 bytes, as the structures need to be aligned.
        let mut buffer = vec![0_u64; 8 * 1024];
        let length = buffer.len() * 8;
        let mut is_first = true;
        loop {
            // SAFETY: the handle is open, and the buffer has that length.
            if unsafe { GetFileInformationByHandleEx(handle.as_raw_handle(), FileIdBothDirectoryInfo, buffer.as_mut_ptr().cast(), length as u32) } == 0 {
                let error = io::Error::last_os_error();
                return match error.raw_os_error().map(|code| code as u32) {
                    Some(ERROR_NO_MORE_FILES) => Ok(()),
                    // Some disks of the network do not offer it.
                    Some(ERROR_INVALID_PARAMETER | ERROR_INVALID_FUNCTION | ERROR_INVALID_LEVEL | ERROR_NOT_SUPPORTED) if is_first => read_plain(folder, each),
                    _ => Err(error),
                };
            }
            is_first = false;
            let mut at = 0;
            loop {
                assert!(at + size_of::<FILE_ID_BOTH_DIR_INFO>() <= length);
                // SAFETY: the system wrote an entry there, aligned to 8 bytes, and it was just checked to be inside.
                let entry = unsafe { buffer.as_ptr().cast::<u8>().add(at) };
                let info = unsafe { &*entry.cast::<FILE_ID_BOTH_DIR_INFO>() };
                let start = at + offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
                let letters = info.FileNameLength as usize / 2;
                assert!(start + letters * 2 <= length);
                // SAFETY: the name is inside of the buffer, as just checked.
                let name = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>().add(start).cast::<u16>(), letters) };
                let has = |attribute| info.FileAttributes & attribute != 0;
                // In these entries, that field has the kind of link.
                let is_link = has(FILE_ATTRIBUTE_REPARSE_POINT) && info.EaSize & NAME_SURROGATE != 0;
                let is_itself = name == [u16::from(b'.')] || name == [u16::from(b'.'); 2];
                if !is_link && !is_itself {
                    let kind = if has(FILE_ATTRIBUTE_DIRECTORY) { Kind::Folder } else { Kind::File };
                    let id = Some(info.FileId as u64).filter(|&id| id != 0);
                    if !each(Entry { name: OsString::from_wide(name), kind, size: info.AllocationSize.max(0) as u64, id, is_linked: false }) {
                        return Ok(());
                    }
                }
                if info.NextEntryOffset == 0 {
                    break;
                }
                at += info.NextEntryOffset as usize;
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod system {
    use super::*;

    pub fn disk(folder: &Path) -> io::Result<u64> {
        std::fs::metadata(folder).map(|_| 0)
    }

    pub fn read(folder: &Path, _disk: u64, each: &mut dyn FnMut(Entry) -> bool) -> io::Result<()> {
        read_plain(folder, each)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::Scratch;

    fn measure(root: &Path) -> Usage {
        Usage::measure(root, &|_, _| {}, &AtomicBool::new(false)).unwrap().unwrap()
    }

    fn block(blocks: usize) -> Vec<u8> {
        vec![7; blocks * 65_536]
    }

    fn names(usage: &Usage, folder: usize) -> Vec<String> {
        usage.folders(folder).into_iter().map(|at| usage.name(at).to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn adds_up_the_folders_and_sorts_them() {
        let scratch = Scratch::new();
        scratch.file("chica/a", block(1));
        scratch.file("grande/b", block(2));
        scratch.file("grande/más/c", block(3));
        scratch.file("suelto", block(1));
        let usage = measure(&scratch.0);
        assert_eq!(names(&usage, 0), ["grande", "chica"]);
        assert_eq!((usage.size(0), usage.files(0)), (7 * 65_536, 4));
        let big = usage.folders(0)[0];
        assert_eq!((usage.size(big), usage.files(big)), (5 * 65_536, 2));
        let inner = usage.folders(big)[0];
        assert_eq!(usage.path(inner), scratch.0.join("grande").join("más"));
        assert_eq!(usage.parent(inner), Some(big));
        let biggest: Vec<_> = usage.biggest().iter().map(|file| file.name.to_string_lossy().into_owned()).collect();
        assert_eq!(biggest[..2], ["c", "b"]);
        assert!(usage.unread.is_empty() && usage.other_disks.is_empty());
    }

    #[test]
    fn counts_once_a_file_with_two_names() {
        let scratch = Scratch::new();
        let file = scratch.file("a/uno", block(4));
        std::fs::create_dir(scratch.0.join("b")).unwrap();
        std::fs::hard_link(&file, scratch.0.join("b/dos")).unwrap();
        let usage = measure(&scratch.0);
        assert_eq!((usage.size(0), usage.files(0), usage.biggest().len()), (4 * 65_536, 2, 1));
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links() {
        let scratch = Scratch::new();
        scratch.file("dentro/a", block(1));
        let other = Scratch::new();
        other.file("fuera", block(9));
        std::os::unix::fs::symlink(&other.0, scratch.0.join("dentro/enlace")).unwrap();
        std::os::unix::fs::symlink(&scratch.0, scratch.0.join("dentro/círculo")).unwrap();
        let usage = measure(&scratch.0);
        assert_eq!((usage.size(0), usage.files(0)), (65_536, 1));
    }

    #[cfg(windows)]
    #[test]
    fn does_not_follow_junctions() {
        let scratch = Scratch::new();
        scratch.file("dentro/a", block(1));
        let other = Scratch::new();
        other.file("fuera", block(9));
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(scratch.0.join("dentro").join("enlace")).arg(&other.0).output().unwrap();
        assert!(made.status.success(), "{made:?}");
        let usage = measure(&scratch.0);
        assert_eq!((usage.size(0), usage.files(0)), (65_536, 1));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_holes_takes_what_it_uses() {
        let scratch = Scratch::new();
        std::fs::File::create(scratch.0.join("disco.img")).unwrap().set_len(1 << 32).unwrap();
        assert!(measure(&scratch.0).size(0) < 65_536);
    }

    #[cfg(unix)]
    #[test]
    fn tells_the_folders_that_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new();
        scratch.file("a", block(1));
        scratch.file("cerrada/b", block(1));
        let closed = scratch.0.join("cerrada");
        let allow = |mode| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
        allow(0);
        let is_root = std::fs::read_dir(&closed).is_ok();
        let usage = measure(&scratch.0);
        allow(0o700);
        if !is_root {
            assert_eq!(usage.unread, [(closed, "No hay permiso".to_owned())]);
            assert_eq!(usage.size(0), 65_536);
        }
        assert!(Usage::measure(&scratch.0.join("no existe"), &|_, _| {}, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn can_be_cancelled() {
        let scratch = Scratch::new();
        scratch.file("a", "x");
        assert!(Usage::measure(&scratch.0, &|_, _| {}, &AtomicBool::new(true)).unwrap().is_none());
    }

    #[test]
    fn follows_what_is_removed() {
        let scratch = Scratch::new();
        scratch.file("a/b/c", block(3));
        scratch.file("a/d", block(2));
        scratch.file("e", block(1));
        let mut usage = measure(&scratch.0);
        let a = usage.folders(0)[0];
        let b = usage.folders(a)[0];
        usage.remove_folder(b);
        usage.remove_folder(b);
        assert_eq!((usage.size(0), usage.files(0), usage.size(a)), (3 * 65_536, 2, 2 * 65_536));
        assert!(usage.folders(a).is_empty());
        assert_eq!(usage.biggest().len(), 2);
        let file = usage.biggest()[0].clone();
        usage.remove_file(&file);
        assert_eq!((usage.size(0), usage.size(a), usage.biggest().len()), (65_536, 0, 1));
    }

    #[test]
    fn lists_the_biggest_files_and_counts_the_rest() {
        let scratch = Scratch::new();
        for at in 0..MAX_FILES + 5 {
            scratch.file(&format!("{at}"), "x");
        }
        scratch.file("grande", block(2));
        scratch.file("carpeta/no", block(5));
        let listing = list(&scratch.0, 0, &AtomicBool::new(false)).unwrap();
        assert_eq!((listing.files.len(), listing.count), (MAX_FILES, MAX_FILES as u64 + 6));
        assert_eq!(listing.files[0].name, "grande");
    }
}
