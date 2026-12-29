use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rfd::FileDialog;
use tools_core::env::{Access, SavedFile};
use tools_core::media::{ErrorCode, MediaError, save_into};
use tools_core::ui::{File, Pick, Picked, PickedSource};

use super::Saved;

pub mod autostart;
pub mod signal;
mod dock;
mod place;
mod sound;
use crate::app::in_big_thread;
pub use dock::Dock;
pub use place::{Area, Place};
pub use sound::{play, stop_sound};

#[cfg(not(windows))]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(not(windows))]
pub use linux::floating::{copy as copy_from_mini, create as create_mini, follow_scale, is_free as is_mini_free, keeps_above as keeps_mini_above, prepare as prepare_windows, prepare_window as prepare_mini, screens};
#[cfg(not(windows))]
pub use linux::panel::{can_dock, cover_panel, dock, focus_panel, is_docked, is_panel, panel_needs_restart, prepare_panel, set_panel, undock, work_areas};
#[cfg(not(windows))]
pub use linux::{activate, claim, clipboard_image, mark_mini, mark_panel, peek_clipboard, release_memory, restart, set_shortcut, set_tray, system_chooses_shortcut};
#[cfg(windows)]
pub use windows::panel::{can_dock, cover_panel, dock, focus_panel, is_docked, is_panel, panel_needs_restart, prepare_panel, set_panel, undock};
#[cfg(windows)]
pub use windows::{activate, claim, clipboard_image, copy_from_mini, create_mini, follow_scale, is_mini_free, keeps_above as keeps_mini_above, leave, mark_mini, mark_panel, restart, screens as work_areas, peek_clipboard, prepare_mini, prepare_windows, screens, release_memory, set_shortcut, set_tray, system_chooses_shortcut};

const MAX_CLIPBOARD_IMAGE: usize = 256 * 1024 * 1024;

/// Keys for the global shortcut, always with the space bar.
#[derive(Clone, Copy)]
pub struct Keys {
    pub name: &'static str,
    control: bool,
    shift: bool,
    alt: bool,
}

impl Keys {
    fn taken(self) -> String {
        format!("Otro programa ya usa {}. Elige otra combinación.", self.name)
    }
}

pub const SHORTCUTS: [Keys; 3] = [
    Keys { name: "Ctrl+Mayús+Espacio", control: true, shift: true, alt: false },
    Keys { name: "Ctrl+Alt+Espacio", control: true, shift: false, alt: true },
    Keys { name: "Alt+Mayús+Espacio", control: false, shift: true, alt: true },
];

/// The host removes the icon by itself when the program ends.
#[cfg(not(windows))]
pub fn leave() {}

fn focus(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    window.with_winit_window(|window| {
        window.set_minimized(false);
        window.focus_window();
    });
}

/// With a zero at the end, as Windows wants its texts.
#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub const TOUCH: bool = false;
/// The user can choose where to save.
pub const HAS_FOLDERS: bool = true;
/// The clipboard has no limit.
pub const MAX_COPY: usize = usize::MAX;

/// The folder that a variable gives, or this one inside the user's.
fn folder(variable: &str, default: &str) -> Option<PathBuf> {
    let configured = std::env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute());
    configured.or_else(|| Some(home()?.join(default)))
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

pub fn config_file() -> Option<PathBuf> {
    let folder = if cfg!(windows) { folder("APPDATA", "AppData\\Roaming") } else { folder("XDG_CONFIG_HOME", ".config") };
    Some(folder?.join("tools-slint").join("settings"))
}

pub fn cache_folder() -> Option<PathBuf> {
    let folder = if cfg!(windows) { folder("LOCALAPPDATA", "AppData\\Local") } else { folder("XDG_CACHE_HOME", ".cache") };
    Some(folder?.join("tools-slint").join(if cfg!(windows) { "cache" } else { "" }))
}

/// Computers do not stop applications in the background.
pub fn set_downloading(_active: bool) {}
pub fn set_transferring(_active: bool) {}
pub fn set_multicast(_active: bool) {}

/// The firewall asks by itself when something listens.
pub fn local_network(_ask: bool) -> Access {
    Access::Granted
}

/// The logic already reads them from the system.
pub fn dns_servers() -> Vec<IpAddr> {
    Vec::new()
}

pub fn device_name() -> String {
    let name = if cfg!(windows) { std::env::var("COMPUTERNAME").ok() } else { std::fs::read_to_string("/proc/sys/kernel/hostname").ok() };
    let name = name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty() && name != "localhost");
    name.unwrap_or_else(|| if cfg!(windows) { "PC con Windows" } else { "PC con Linux" }.into())
}

pub fn download_folder() -> Option<PathBuf> {
    // It may not exist yet, and the free space is that of where it will be.
    downloads()?.ancestors().find(|folder| folder.exists()).map(Path::to_path_buf)
}

pub fn save_download(file: &Path, name: &str, folder: Option<&str>) -> Result<SavedFile, MediaError> {
    let downloads = downloads().ok_or_else(|| MediaError::new(ErrorCode::CannotSave))?;
    let folder = folder.map_or(downloads.clone(), |folder| downloads.join(folder));
    let path = save_into(&folder, file, name).map_err(|error| MediaError::from_io(&error))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(SavedFile { name, path: Some(path), uri: None })
}

#[cfg(not(windows))]
fn downloads() -> Option<PathBuf> {
    let home = home()?;
    let settings = folder("XDG_CONFIG_HOME", ".config").and_then(|folder| std::fs::read_to_string(folder.join("user-dirs.dirs")).ok());
    let configured = settings.as_deref().and_then(|settings| user_folder(settings, "XDG_DOWNLOAD_DIR", &home));
    Some(configured.unwrap_or_else(|| home.join("Downloads")))
}

/// Reads a line such as `XDG_DOWNLOAD_DIR="$HOME/Descargas"`.
#[cfg(not(windows))]
fn user_folder(settings: &str, name: &str, home: &Path) -> Option<PathBuf> {
    let value = settings.lines().rev().find_map(|line| line.trim().strip_prefix(name)?.strip_prefix("=\"")?.strip_suffix('"'))?;
    match value.strip_prefix("$HOME") {
        // The user has no folder of its own for this.
        Some("" | "/") => None,
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
    }
}

#[cfg(windows)]
fn downloads() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

    let mut text = std::ptr::null_mut();
    // SAFETY: on success `text` ends in zero. It has to be freed in any case.
    let path = unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut text);
        let path = (result == 0).then(|| {
            let length = (0..).take_while(|&at| *text.add(at) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, length)))
        });
        CoTaskMemFree(text.cast());
        path
    };
    path.or_else(|| Some(home()?.join("Downloads")))
}

fn existing(file: &SavedFile) -> Result<&Path, String> {
    file.path.as_deref().filter(|path| path.exists()).ok_or_else(|| "el archivo se movió o se borró".into())
}

/// Opens a file with its usual program.
pub fn open_saved(file: &SavedFile) -> Result<(), String> {
    open(existing(file)?.as_os_str()).map_err(|error| error.to_string())
}

/// Shows a file in its folder.
pub fn show_saved(file: &SavedFile) -> Result<(), String> {
    show_in_folder(existing(file)?).map_err(|error| error.to_string())
}

/// Name of an installed monospace font.
pub fn mono_font() -> String {
    if cfg!(windows) { "Consolas" } else { "DejaVu Sans Mono" }.into()
}

pub fn picked(path: PathBuf) -> Picked {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    Picked { name, mime: String::new(), source: PickedSource::Path(path) }
}

/// Dialogs wait for the user, so each one has its own thread.
fn in_thread(work: impl FnOnce() + Send + 'static) {
    if let Err(error) = std::thread::Builder::new().name("dialog".into()).spawn(work) {
        eprintln!("tools-slint: {error}");
    }
}

/// Asks for files or a folder. Nothing is delivered if the user cancels.
pub fn pick(pick: Pick, deliver: impl FnOnce(Vec<Picked>) + Send + 'static) {
    in_thread(move || {
        let dialog = FileDialog::new();
        let paths = match pick {
            Pick::Default => dialog.pick_file().map(|path| vec![path]),
            Pick::Folder => dialog.pick_folder().map(|path| vec![path]),
            Pick::Files { extensions, several } => {
                let dialog = if extensions.is_empty() {
                    dialog
                } else {
                    let mut filter: Vec<String> = extensions.iter().map(|&extension| extension.to_owned()).collect();
                    if !cfg!(windows) {
                        // Cameras like "IMG_1.JPG", and here it is another name.
                        filter.extend(extensions.iter().map(|extension| extension.to_uppercase()));
                    }
                    dialog.add_filter("Archivos admitidos", &filter).add_filter("Todos los archivos", &["*"])
                };
                if several { dialog.pick_files() } else { dialog.pick_file().map(|path| vec![path]) }
            }
        };
        if let Some(paths) = paths {
            deliver(paths.into_iter().map(picked).collect());
        }
    });
}

/// This same program, for the work with files.
pub fn worker() -> Option<std::process::Command> {
    // The path can be of a newer version after an update, but this is always the one that runs.
    let program = if cfg!(target_os = "linux") { Ok("/proc/self/exe".into()) } else { std::env::current_exe() };
    let mut command = std::process::Command::new(program.ok()?);
    command.arg(tools_core::files::worker::ARGUMENT);
    Some(command)
}

pub fn save_file(file: Arc<File>, deliver: impl FnOnce(Saved) + Send + 'static) {
    in_thread(move || {
        deliver(match FileDialog::new().set_file_name(&file.name).save_file() {
            None => Saved::Cancelled,
            Some(path) => match std::fs::write(&path, file.content.bytes()) {
                Ok(()) => Saved::Done(SavedFile { name: picked(path.clone()).name, path: Some(path), uri: None }),
                Err(error) => Saved::Failed(error.to_string()),
            },
        });
    });
}

pub fn open_url(url: &str) {
    if let Err(error) = open(url.as_ref()) {
        eprintln!("tools-slint: {url}: {error}");
    }
}

/// Opens a file or an address with its usual program.
#[cfg(not(windows))]
fn open(target: &std::ffi::OsStr) -> io::Result<()> {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(target).stdin(std::process::Stdio::null());
    command.env_clear().envs(tools_core::child_env::clean(std::env::vars_os()));
    let mut child = command.spawn()?;
    // Waits for it, so it does not remain as a zombie.
    in_thread(move || drop(child.wait()));
    Ok(())
}

#[cfg(not(windows))]
fn show_in_folder(file: &Path) -> io::Result<()> {
    open(file.parent().unwrap_or(file).as_os_str())
}

#[cfg(windows)]
fn open(target: &std::ffi::OsStr) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide: Vec<u16> = target.encode_wide().chain([0]).collect();
    // SAFETY: the text ends in zero and lives until the call returns. The other pointers may be null.
    let result = unsafe { ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), wide.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    // By contract, values up to 32 are errors.
    if result as usize > 32 { Ok(()) } else { Err(io::Error::other(format!("error {} de ShellExecute", result as usize))) }
}

#[cfg(windows)]
fn show_in_folder(file: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;

    // Explorer reads its own command line, where only the path goes in quotes.
    // Windows paths cannot contain quotes.
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    std::process::Command::new(Path::new(&system).join("explorer.exe")).raw_arg(format!("/select,\"{}\"", file.display())).spawn().map(drop)
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn finds_the_downloads_folder() {
        let read = |text: &str| user_folder(text, "XDG_DOWNLOAD_DIR", Path::new("/home/ana"));
        assert_eq!(read("# x\nXDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\n"), Some("/home/ana/Descargas".into()));
        assert_eq!(read("XDG_DOWNLOAD_DIR=\"/datos/bajadas\""), Some("/datos/bajadas".into()));
        assert_eq!(read("XDG_DOWNLOAD_DIR=\"$HOME/\""), None);
        assert_eq!(read("XDG_DESKTOP_DIR=\"$HOME/Escritorio\""), None);
    }
}
