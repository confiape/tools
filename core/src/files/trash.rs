//! Sends files and folders to the trash of the system. Nothing here deletes them: what
//! cannot go to the trash stays where it is.

use std::path::Path;

/// Moves a file or a folder to the trash, or tells why it is still in its place.
pub fn send(path: &Path) -> Result<(), String> {
    system::send(path)
}

/// Whether it is in a trash, where it can only be deleted, or is one.
pub fn is_inside(path: &Path) -> bool {
    let names: Vec<_> = path.components().map(|part| part.as_os_str().to_string_lossy()).collect();
    if cfg!(windows) {
        return names.iter().any(|name| name.eq_ignore_ascii_case("$Recycle.Bin"));
    }
    names.iter().any(|name| name == ".Trash" || name.strip_prefix(".Trash-").is_some_and(|user| user.parse::<u32>().is_ok()))
        || names.windows(2).any(|pair| pair[0] == "share" && pair[1] == "Trash")
}

/// The trash of the desktops: https://specifications.freedesktop.org/trash-spec/latest/
#[cfg(target_os = "linux")]
mod system {
    use std::fs;
    use std::io::{self, ErrorKind, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    use crate::files::disk;

    pub fn send(path: &Path) -> Result<(), String> {
        let home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|folder| folder.is_absolute()).or_else(|| Some(std::env::home_dir()?.join(".local/share")));
        send_with(path, home.map(|folder| folder.join("Trash")).as_deref())
    }

    pub(super) fn send_with(path: &Path, home: Option<&Path>) -> Result<(), String> {
        let explain = |error: io::Error| disk::explain(&error);
        // The folder can be reached through a link, but what is sent is never followed.
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Err("Un disco entero no se puede enviar".into()) };
        let folder = folder.canonicalize().map_err(explain)?;
        let path = folder.join(name);
        let device = fs::symlink_metadata(&path).map_err(explain)?.dev();
        if fs::metadata(&folder).map_err(explain)?.dev() != device {
            return Err("Es el principio de otro disco".into());
        }
        if let Some(home) = home
            && create(home).and_then(|()| fs::metadata(home)).is_ok_and(|info| info.dev() == device)
        {
            match put(&path, &path, home) {
                // Parts of the same disk can still be apart, as in Btrfs.
                Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
                result => return result.map_err(explain),
            }
        }
        let top = folder.ancestors().take_while(|at| fs::metadata(at).is_ok_and(|info| info.dev() == device)).last().unwrap_or(&folder);
        let trash = of_disk(top).map_err(|error| format!("Su disco no tiene papelera: {}", disk::explain(&error)))?;
        put(&path, path.strip_prefix(top).unwrap_or(&path), &trash).map_err(explain)
    }

    fn create(folder: &Path) -> io::Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
    }

    /// The one of this user in a disk that is not the one of their folder.
    fn of_disk(top: &Path) -> io::Result<PathBuf> {
        // SAFETY: it only returns a number.
        let user = unsafe { libc::getuid() };
        let shared = top.join(".Trash");
        // The administrator can make one for everybody, which is only safe if nobody can change what others have.
        if fs::symlink_metadata(&shared).is_ok_and(|info| info.is_dir() && info.mode() & 0o1000 != 0) {
            let own = shared.join(user.to_string());
            if create(&own).is_ok() && is_own(&own, user) {
                return Ok(own);
            }
        }
        let own = top.join(format!(".Trash-{user}"));
        create(&own)?;
        if is_own(&own, user) { Ok(own) } else { Err(ErrorKind::PermissionDenied.into()) }
    }

    fn is_own(folder: &Path, user: u32) -> bool {
        fs::symlink_metadata(folder).is_ok_and(|info| info.is_dir() && info.uid() == user)
    }

    /// First the note that says where it was, which also reserves the name, and then the file.
    fn put(path: &Path, original: &Path, trash: &Path) -> io::Result<()> {
        let (files, notes) = (trash.join("files"), trash.join("info"));
        create(&files)?;
        create(&notes)?;
        let mut name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // With room for the number and the extension of the note.
        if name.len() > 230 {
            name.truncate(name.floor_char_boundary(230));
        }
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encode(original), jiff::ZonedDateTime::now().strftime("%Y-%m-%dT%H:%M:%S"));
        for copy in 0..100_000 {
            let name = disk::numbered(&name, copy);
            let note = notes.join(format!("{name}.trashinfo"));
            let mut file = match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&note) {
                Ok(file) => file,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            let result = file.write_all(text.as_bytes()).and_then(|()| disk::rename_new(path, &files.join(&name)));
            if let Err(error) = result {
                // Only the note that was just written.
                let _ = fs::remove_file(&note);
                if error.kind() == ErrorKind::AlreadyExists {
                    continue;
                }
                return Err(error);
            }
            return Ok(());
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// As in an address, but keeping the separators.
    fn encode(path: &Path) -> String {
        let mut text = String::new();
        for &byte in path.as_os_str().as_bytes() {
            if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
                text.push(byte.into());
            } else {
                text += &format!("%{byte:02X}");
            }
        }
        text
    }
}

#[cfg(windows)]
mod system {
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows::Win32::Foundation::{E_ABORT, ERROR_SUCCESS};
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW};
    use windows::Win32::UI::Shell::{
        FILEOPERATION_FLAGS, FOF_NO_CONNECTED_ELEMENTS, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_SILENT, FOFX_ADDUNDORECORD, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
        IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, HSTRING, PCWSTR, PWSTR, Ref, Result, implement};

    /// Stops the operation when the system was going to delete for good.
    #[implement(IFileOperationProgressSink)]
    struct Guard(Arc<Seen>);

    #[derive(Default)]
    struct Seen {
        was_stopped: AtomicBool,
        /// It has a place in the recycle bin.
        is_kept: AtomicBool,
    }

    impl IFileOperationProgressSink_Impl for Guard_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            // Without this mark, its disk has no recycle bin, or the folder does not fit. For a file
            // that does not fit, the system puts the mark and then deletes it: see `limit`.
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 != 0 {
                return Ok(());
            }
            self.0.was_stopped.store(true, Ordering::SeqCst);
            Err(E_ABORT.into())
        }

        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, new: Ref<IShellItem>) -> Result<()> {
            self.0.is_kept.fetch_or(new.is_some(), Ordering::SeqCst);
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }

    /// Uninitializes COM at the end, after everything that uses it.
    struct Com;

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: it is only made after a successful initialization in this thread.
            unsafe { CoUninitialize() };
        }
    }

    pub fn send(path: &Path) -> std::result::Result<(), String> {
        const NO_BIN: &str = "No cabe en la papelera, o su disco no tiene. Sigue en su sitio";
        let info = path.symlink_metadata().map_err(|error| crate::files::disk::explain(&error))?;
        if !info.is_dir() && limit(path).is_none_or(|limit| info.len() >= limit) {
            return Err(NO_BIN.into());
        }
        let seen = Arc::new(Seen::default());
        let result = operate(path, seen.clone());
        if seen.was_stopped.load(Ordering::SeqCst) {
            return Err(NO_BIN.into());
        }
        if path.symlink_metadata().is_ok() {
            return Err(match result {
                Err(error) if !error.message().trim().is_empty() => format!("Windows no lo pudo enviar: {}", error.message().trim()),
                _ => "Windows no lo pudo enviar. Puede estar en uso".into(),
            });
        }
        // It should never happen, but it would be worse not to say it.
        if seen.is_kept.load(Ordering::SeqCst) { Ok(()) } else { Err("Windows lo quitó, pero no aparece en la papelera".into()) }
    }

    const BIN: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket";

    /// Size from which the system could delete a file instead of keeping it, or `None` if its disk is unknown.
    /// No function tells it, so it is read from where the properties of the recycle bin save it.
    fn limit(path: &Path) -> Option<u64> {
        let (mut root, mut volume) = ([0; 1024], [0; 64]);
        let mut total = 0;
        // SAFETY: the texts end in zero, and the buffers and the number live during the calls.
        unsafe {
            GetVolumePathNameW(&HSTRING::from(path.as_os_str()), &mut root).ok()?;
            GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut volume).ok()?;
            GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut total), None).ok()?;
        }
        let volume = String::from_utf16_lossy(&volume);
        let volume = &volume[volume.find('{')?..=volume.find('}')?];
        // Until the user changes it, it is at least this part of the disk.
        let mut limit = total / 20;
        let megabytes = |key: &str| number(HKEY_CURRENT_USER, key, "MaxCapacity").map(|size| u64::from(size) << 20);
        if let Some(own) = megabytes(&format!(r"{BIN}\Volume\{volume}")) {
            limit = own;
        }
        // Folders such as Documents can have their own. The smallest one is enough to be safe.
        let folders = format!(r"{BIN}\KnownFolder");
        limit = keys(&folders).iter().filter_map(|key| megabytes(&format!(r"{folders}\{key}"))).fold(limit, u64::min);
        // The administrator can set a part of the disk.
        let policy = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().filter_map(|root| number(root, r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer", "RecycleBinSize"));
        Some(policy.fold(limit, |limit, percent| limit.min(total / 100 * u64::from(percent))))
    }

    fn number(root: HKEY, key: &str, name: &str) -> Option<u32> {
        let (mut value, mut size) = (0_u32, 4);
        // SAFETY: the value has room for the 4 bytes that it says, and the call only accepts that type.
        let result = unsafe { RegGetValueW(root, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some((&raw mut value).cast()), Some(&mut size)) };
        (result == ERROR_SUCCESS).then_some(value)
    }

    /// Names of the keys inside of one of the user.
    fn keys(key: &str) -> Vec<String> {
        let mut open = HKEY::default();
        let mut names = Vec::new();
        // SAFETY: the key is closed once, after its last use, and each name has the length that the call says.
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_READ, &mut open) != ERROR_SUCCESS {
                return names;
            }
            loop {
                let mut name = [0; 256];
                let mut length = name.len() as u32;
                if RegEnumKeyExW(open, names.len() as u32, Some(PWSTR(name.as_mut_ptr())), &mut length, None, None, None, None) != ERROR_SUCCESS {
                    break;
                }
                names.push(String::from_utf16_lossy(&name[..length as usize]));
            }
            let _ = RegCloseKey(open);
        }
        names
    }

    /// Whether something was left undone.
    fn operate(path: &Path, seen: Arc<Seen>) -> Result<bool> {
        let flags = FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NOCONFIRMMKDIR | FOF_NO_CONNECTED_ELEMENTS;
        // SAFETY: each object is used in this thread, between the start and the end of COM.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
            let _com = Com;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(FILEOPERATION_FLAGS(flags.0) | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
            let guard: IFileOperationProgressSink = Guard(seen).into();
            operation.DeleteItem(&item, &guard)?;
            operation.PerformOperations()?;
            Ok(operation.GetAnyOperationsAborted()?.as_bool())
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    pub fn send(_path: &std::path::Path) -> Result<(), String> {
        Err("Este sistema no tiene papelera".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn knows_what_is_in_a_trash() {
        for path in ["/home/a/.local/share/Trash/files/x", "/media/usb/.Trash-1000/files/x", "/media/usb/.Trash/1000/files", "/home/a/.local/share/Trash"] {
            assert!(is_inside(Path::new(path)), "{path}");
        }
        for path in ["/home/a/Trash/x", "/home/a/.Trash-vieja/x", "/home/a/.local/share"] {
            assert!(!is_inside(Path::new(path)), "{path}");
        }
    }

    /// Sends what TRASH_ITEMS has, one path in each line, to the real trash. For a virtual machine.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    #[ignore = "uses the trash of the user"]
    fn recycle_bin() {
        for path in std::env::var("TRASH_ITEMS").unwrap().lines() {
            let result = send(Path::new(path));
            println!("{path}: {result:?}, exists: {}", Path::new(path).symlink_metadata().is_ok());
            assert_eq!(result.is_ok(), Path::new(path).symlink_metadata().is_err());
        }
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use crate::files::disk::tests::Scratch;
        use crate::files::trash::system::send_with;

        #[test]
        fn moves_to_the_trash_with_a_note_and_never_replaces() {
            let scratch = Scratch::new();
            let trash = scratch.0.join("Trash");
            for content in ["1", "2"] {
                let file = scratch.file("datos/año 1%.txt", content);
                send_with(&file, Some(&trash)).unwrap();
                assert!(!file.exists());
            }
            assert_eq!(std::fs::read_to_string(trash.join("files/año 1%.txt")).unwrap(), "1");
            assert_eq!(std::fs::read_to_string(trash.join("files/año 1% (1).txt")).unwrap(), "2");
            let note = std::fs::read_to_string(trash.join("info/año 1%.txt.trashinfo")).unwrap();
            let lines: Vec<&str> = note.lines().collect();
            assert_eq!(lines[0], "[Trash Info]");
            assert!(lines[1].starts_with("Path=/") && lines[1].ends_with("/datos/a%C3%B1o%201%25.txt"), "{note}");
            assert!(lines[2].starts_with("DeletionDate=20") && lines[2].len() == "DeletionDate=2026-01-01T00:00:00".len(), "{note}");
        }

        #[test]
        fn moves_folders_and_links_but_not_what_a_link_points_to() {
            let scratch = Scratch::new();
            let trash = scratch.0.join("Trash");
            scratch.file("carpeta/sub/a", "x");
            let target = scratch.file("original", "x");
            std::os::unix::fs::symlink(&target, scratch.0.join("enlace")).unwrap();
            send_with(&scratch.0.join("carpeta"), Some(&trash)).unwrap();
            send_with(&scratch.0.join("enlace"), Some(&trash)).unwrap();
            assert!(target.exists() && trash.join("files/carpeta/sub/a").exists());
            assert!(trash.join("files/enlace").symlink_metadata().unwrap().is_symlink());
        }

        #[test]
        fn what_fails_stays_without_a_note() {
            let scratch = Scratch::new();
            let trash = scratch.0.join("datos/Trash");
            scratch.file("datos/a", "x");
            // The trash is inside of what is sent.
            assert!(send_with(&scratch.0.join("datos"), Some(&trash)).is_err());
            assert!(scratch.0.join("datos/a").exists());
            assert_eq!(std::fs::read_dir(trash.join("info")).unwrap().count(), 0);
            assert!(send_with(&scratch.0.join("no existe"), Some(&trash)).unwrap_err().starts_with("No existe"));
            assert!(send_with(std::path::Path::new("/"), Some(&trash)).is_err());
        }

        #[test]
        fn accepts_the_longest_names() {
            let scratch = Scratch::new();
            let file = scratch.file(&"ñ".repeat(127), "x");
            send_with(&file, Some(&scratch.0.join("Trash"))).unwrap();
            assert!(!file.exists());
        }
    }
}
