//! Writing next to the user's files without ever replacing one of them.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Moves a file or a folder to a new name in the same disk. Fails with
/// `AlreadyExists` when the name is taken, whatever it is.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    system::rename_new(from, to)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
mod system {
    use super::*;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        let text = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from(ErrorKind::InvalidInput));
        let (old, new) = (text(from)?, text(to)?);
        // SAFETY: both texts end in zero and live during the call.
        let result = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE) };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            // Neither the oldest systems nor some file systems offer it.
            Some(libc::ENOSYS | libc::EINVAL | libc::EPERM | libc::EOPNOTSUPP) => super::rename_checking(from, to),
            _ => Err(error),
        }
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    /// Accepts paths longer than 260 letters, as the functions of the standard library do.
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let full = std::path::absolute(path)?;
        let mut text: Vec<u16> = full.as_os_str().encode_wide().collect();
        if text.contains(&0) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let start = |prefix: &str| text.starts_with(&prefix.encode_utf16().collect::<Vec<_>>());
        if text.len() >= 240 && !start(r"\\?\") && !start(r"\\.\") {
            let (prefix, skip) = if start(r"\\") { (r"\\?\UNC", 1) } else { (r"\\?\", 0) };
            text = prefix.encode_utf16().chain(text[skip..].iter().copied()).collect();
        }
        text.push(0);
        Ok(text)
    }

    pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
        let (old, new) = (wide(from)?, wide(to)?);
        // SAFETY: both texts end in zero and live during the call. Without flags, it does not replace.
        if unsafe { MoveFileExW(old.as_ptr(), new.as_ptr(), 0) } != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
mod system {
    pub use super::rename_checking as rename_new;
}

/// For systems without a rename that refuses to replace: a second name for a
/// file is created only if it is free. Folders, and disks without second
/// names, are checked just before.
#[cfg(not(windows))]
fn rename_checking(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_file() {
        match fs::hard_link(from, to) {
            Ok(()) => return fs::remove_file(from),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error),
            Err(_) => {}
        }
    }
    match fs::symlink_metadata(to) {
        Ok(_) => Err(ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => fs::rename(from, to),
        Err(error) => Err(error),
    }
}

/// "name.ext", "name (1).ext", "name (2).ext"…
pub fn numbered(name: &str, copy: u32) -> String {
    if copy == 0 {
        return name.to_owned();
    }
    match name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) {
        Some((stem, extension)) => format!("{stem} ({copy}).{extension}"),
        None => format!("{name} ({copy})"),
    }
}

/// Moves `from` into `folder` under the first free name. A folder keeps its
/// whole name before the number.
pub fn place(from: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    let is_folder = fs::symlink_metadata(from)?.is_dir();
    for copy in 0..10_000 {
        let candidate = match is_folder {
            true if copy > 0 => format!("{name} ({copy})"),
            true => name.to_owned(),
            false => numbered(name, copy),
        };
        let to = folder.join(candidate);
        let mut attempts = 0;
        loop {
            match rename_new(from, &to) {
                Ok(()) => return Ok(to),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => break,
                // An antivirus can still be reading what was just written.
                Err(error) if cfg!(windows) && error.kind() == ErrorKind::PermissionDenied && attempts < 20 => {
                    // Windows also says this about a folder that exists.
                    if to.symlink_metadata().is_ok() {
                        break;
                    }
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(error),
            }
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Creates a new file in `folder` under the first free name.
pub fn create(folder: &Path, name: &str) -> io::Result<(fs::File, PathBuf)> {
    for copy in 0..100_000 {
        let path = folder.join(numbered(name, copy));
        match fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            // Windows says this when a folder has the name.
            Err(error) if error.kind() == ErrorKind::PermissionDenied && path.is_dir() => {}
            Err(error) => return Err(error),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// New hidden folder where the results are written before they get their final
/// name. It is in the same folder, so that last step is instant. Deleted with
/// all its content when dropped, unless it was moved.
pub struct WorkFolder(PathBuf);

impl WorkFolder {
    pub fn new(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let path = parent.join(format!("{PREFIX}{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

pub const PREFIX: &str = ".tools-slint-";

impl Drop for WorkFolder {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

/// Deletes a work folder. Windows frees the files of a stopped process slightly late.
pub fn remove(folder: &Path) {
    // Never anything else, whatever the caller says.
    if !folder.file_name().is_some_and(|name| name.to_string_lossy().starts_with(PREFIX)) {
        return;
    }
    for _ in 0..40 {
        match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(50)),
            _ => return,
        }
    }
}

/// Deletes from a folder of the application the work folders of this process,
/// and those that another one left when it was stopped. Not the recent ones of
/// others, which may be in use. For when the application starts and ends.
pub fn clean_stale(root: &Path) {
    const AGE: Duration = Duration::from_secs(60 * 60);
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let is_own = entry.file_name().to_string_lossy().starts_with(&format!("{PREFIX}{}-", std::process::id()));
        let is_old = entry.metadata().and_then(|info| info.modified()).is_ok_and(|time| time.elapsed().is_ok_and(|age| age > AGE));
        if is_own || is_old {
            remove(&entry.path());
        }
    }
}

/// Bytes that can still be written in the disk of a folder.
pub fn free_space(folder: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
        // SAFETY: the structure is only read if the call fills it.
        unsafe {
            let mut info = std::mem::zeroed::<libc::statvfs>();
            (libc::statvfs(path.as_ptr(), &mut info) == 0).then(|| (info.f_bavail as u64).saturating_mul(info.f_frsize as u64))
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0;
        // SAFETY: the text ends in zero, and the pointers that are not needed can be null.
        let known = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (known != 0).then_some(free)
    }
}

/// What failed, for the user.
pub fn explain(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "No existe: se movió o se borró".into(),
        ErrorKind::PermissionDenied => "No hay permiso".into(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "No queda espacio en el disco".into(),
        ErrorKind::ReadOnlyFilesystem => "El disco es de solo lectura".into(),
        ErrorKind::AlreadyExists => "Ya existe un archivo con ese nombre".into(),
        ErrorKind::InvalidFilename => "El nombre no es válido o es demasiado largo".into(),
        ErrorKind::UnexpectedEof => "El archivo está incompleto".into(),
        ErrorKind::FileTooLarge => "El disco no admite archivos tan grandes".into(),
        ErrorKind::IsADirectory => "Es una carpeta".into(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Windows does not open folders like this.
    #[cfg(unix)]
    #[test]
    fn deletes_only_old_work() {
        let scratch = Scratch::new();
        scratch.file(".tools-slint-1-0/video", "x");
        scratch.file("mío/video", "x");
        clean_stale(&scratch.0);
        assert_eq!(scratch.list().len(), 4);
        for name in [".tools-slint-1-0", "mío"] {
            let old = std::time::SystemTime::now() - Duration::from_secs(7200);
            fs::File::open(scratch.0.join(name)).and_then(|folder| folder.set_modified(old)).unwrap();
        }
        clean_stale(&scratch.0);
        assert_eq!(scratch.list(), ["mío/", "mío/video"]);
    }

    /// New empty folder, deleted at the end of the test.
    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!("tools-files-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        pub fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        /// Every file and folder below, sorted, with "/" as separator.
        pub fn list(&self) -> Vec<String> {
            list(&self.0)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn list(root: &Path) -> Vec<String> {
        fn walk(root: &Path, folder: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if entry.file_type().unwrap().is_dir() {
                    out.push(format!("{name}/"));
                    walk(root, &path, out);
                } else {
                    out.push(name);
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    #[test]
    fn never_replaces() {
        let scratch = Scratch::new();
        let (a, b) = (scratch.file("a", "1"), scratch.file("b", "2"));
        assert_eq!(rename_new(&a, &b).unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!((fs::read_to_string(&a).unwrap(), fs::read_to_string(&b).unwrap()), ("1".into(), "2".into()));
        rename_new(&a, &scratch.0.join("c")).unwrap();
        assert_eq!(scratch.list(), ["b", "c"]);
        #[cfg(not(windows))]
        {
            assert_eq!(rename_checking(&b, &scratch.0.join("c")).unwrap_err().kind(), ErrorKind::AlreadyExists);
            rename_checking(&b, &scratch.0.join("d")).unwrap();
            assert_eq!(scratch.list(), ["c", "d"]);
        }
        // An empty folder would be replaced by a plain rename.
        for name in ["one", "two"] {
            fs::create_dir(scratch.0.join(name)).unwrap();
        }
        assert!(rename_new(&scratch.0.join("one"), &scratch.0.join("two")).is_err());
    }

    #[test]
    fn numbers_taken_names() {
        assert_eq!(numbered("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(numbered(".env", 1), ".env (1)");
        assert_eq!(numbered("LEEME", 1), "LEEME (1)");
        let scratch = Scratch::new();
        for expected in ["x.pdf", "x (1).pdf", "x (2).pdf"] {
            let (file, path) = create(&scratch.0, "nuevo").unwrap();
            drop(file);
            assert_eq!(place(&path, &scratch.0, "x.pdf").unwrap(), scratch.0.join(expected));
        }
        for expected in ["v1.2", "v1.2 (1)"] {
            let work = WorkFolder::new(&scratch.0).unwrap();
            assert_eq!(place(work.path(), &scratch.0, "v1.2").unwrap(), scratch.0.join(expected));
        }
    }

    #[test]
    fn work_folders_disappear_with_their_content() {
        let scratch = Scratch::new();
        let work = WorkFolder::new(&scratch.0).unwrap();
        fs::write(work.path().join("a"), "x").unwrap();
        drop(work);
        assert!(scratch.list().is_empty());
        let other = scratch.file("carpeta/a", "x");
        remove(other.parent().unwrap());
        assert!(other.exists(), "only work folders");
    }

    #[test]
    fn knows_the_free_space() {
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
        assert_eq!(free_space(Path::new("/no/existe/de/verdad")), None);
    }
}
