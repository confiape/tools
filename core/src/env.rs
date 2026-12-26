//! What a tool needs from the application that runs it.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use crate::media::{ErrorCode, MediaError};

/// A file that a tool saved for the user, or a folder with several.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedFile {
    pub name: String,
    /// Where it is, in computers.
    pub path: Option<PathBuf>,
    /// Its address in the library of Android.
    pub uri: Option<String>,
}

impl SavedFile {
    /// Whether it can be opened from the application.
    pub fn is_reachable(&self) -> bool {
        self.path.is_some() || self.uri.is_some()
    }

    pub fn is_folder(&self) -> bool {
        self.path.as_ref().is_some_and(|path| path.is_dir())
    }
}

impl From<Published> for SavedFile {
    fn from(file: Published) -> Self {
        Self { name: file.name, path: None, uri: Some(file.uri) }
    }
}

/// File in the Downloads of the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub name: String,
    pub uri: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// The system has to ask the user.
    Missing,
    /// The user said no, so it can only be changed in the settings of the system.
    Denied,
}

/// Services of the platform. Called from the thread of the tool.
pub trait Env: Send + Sync {
    /// Value kept between runs of the application.
    fn setting(&self, key: &str) -> Option<String>;
    fn set_setting(&self, key: &str, value: &str);

    /// Shows a notice over any tool, and rings, until the user stops it.
    fn alarm(&self, _tool: &'static str, _message: &str) {}
    fn dismiss_alarm(&self) {}
    /// Plays the alarm once.
    fn test_sound(&self) {}
    /// Folder for files that can be deleted at any time.
    fn cache_folder(&self) -> Option<PathBuf> {
        None
    }
    /// Moves a finished file to the user's Downloads, or to a folder inside that
    /// is made if needed, under a free name.
    fn save_download(&self, _file: &Path, _name: &str, _folder: Option<&str>) -> Result<SavedFile, MediaError> {
        Err(MediaError::new(ErrorCode::CannotSave))
    }
    /// Whether [`Env::save_download`] and [`Env::publish`] can work here. Before
    /// Android 10 they cannot, so a tool has to say it before any work.
    fn can_save(&self) -> bool {
        true
    }
    /// Lets the application work in the background while a video downloads.
    fn set_downloading(&self, _active: bool) {}
    /// Lets the application work in the background while it sends or receives.
    fn set_transferring(&self, _active: bool) {}
    /// Folder of [`Env::save_download`], when it is known.
    fn download_folder(&self) -> Option<PathBuf> {
        None
    }
    /// Whether the application may talk to the devices of the local network.
    /// With `ask`, the system asks the user, and the answer comes later.
    fn local_network(&self, _ask: bool) -> Access {
        Access::Granted
    }
    /// Lets the messages for all the devices of the network come in.
    fn set_multicast(&self, _active: bool) {}
    /// What the user calls this device.
    fn device_name(&self) -> String {
        "Tools".into()
    }
    /// DNS servers that only the platform knows.
    fn dns_servers(&self) -> Vec<IpAddr> {
        Vec::new()
    }
    /// Opens a file with its usual program. Not for programs: see `files::names::is_program`.
    fn open_saved(&self, _file: &SavedFile) -> Result<(), String> {
        Err("este sistema no lo permite".into())
    }
    /// Shows a file in its folder.
    fn show_saved(&self, _file: &SavedFile) -> Result<(), String> {
        Err("este sistema no lo permite".into())
    }
    /// Moves a file or a folder to the trash of the system. If it cannot, it stays in its place.
    fn trash(&self, _path: &Path) -> Result<(), String> {
        Err("Este sistema no tiene papelera".into())
    }
    /// Whether [`Env::share_saved`] works, as in phones.
    fn can_share(&self) -> bool {
        false
    }
    /// Offers the files to other applications.
    fn share_saved(&self, _files: &[SavedFile]) -> Result<(), String> {
        Err("este sistema no lo permite".into())
    }
    /// A download or a transfer has ended, and the user can be in another application.
    fn finished(&self, _title: &str, _files: &[SavedFile]) {}

    /// This program again, to work apart from the window. Without it, the work
    /// is done in this process, which is only for tests.
    fn worker(&self) -> Option<std::process::Command> {
        None
    }
    /// Whether the results go to a folder that the user can choose. If not,
    /// [`Env::publish`] saves them.
    fn has_folders(&self) -> bool {
        true
    }
    /// Copies a finished file to the user's Downloads, or to a folder there,
    /// such as "a/b". Never replaces another one.
    fn publish(&self, _from: &Path, _name: &str, _folder: &str) -> Result<Published, String> {
        Err("No se puede guardar en Descargas".into())
    }
    /// Deletes a file that [`Env::publish`] saved, when the rest failed.
    fn unpublish(&self, _file: &Published) {}
    /// First free name for a folder in Downloads.
    fn free_folder(&self, name: &str) -> String {
        name.to_owned()
    }
    /// Opens a file by the address that another application gave.
    fn open_uri(&self, _uri: &str) -> std::io::Result<std::fs::File> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    /// Reads an image that only the system knows, and writes it as a JPEG.
    fn decode_image(&self, _uri: &str, _to: &Path) -> Result<(), String> {
        Err("Este sistema no la puede leer".into())
    }

    /// Whether [`Env::clipboard_image`] can give something here.
    fn has_clipboard_images(&self) -> bool {
        false
    }
    /// The image of the clipboard, as the content of a file, or why there is none.
    fn clipboard_image(&self) -> Result<Vec<u8>, String> {
        Err("No hay una imagen copiada".into())
    }

    /// The last sound could not be heard.
    fn is_silent(&self) -> bool {
        false
    }
}

/// Keeps nothing.
pub struct NoEnv;

impl Env for NoEnv {
    fn setting(&self, _key: &str) -> Option<String> {
        None
    }

    fn set_setting(&self, _key: &str, _value: &str) {}
}
