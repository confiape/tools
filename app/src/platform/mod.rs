//! What each system does in its own way.
//!
//! Both sides offer: `start`, `config_file`, `mono_font`, `pick`,
//! `save_file`, `open_url`, `play`, `stop_sound`, `cache_folder`,
//! `save_download`, `set_downloading`, `open_file`, `worker`, `HAS_FOLDERS`,
//! `TOUCH` and `MAX_COPY`. Android has others for the files of other applications.

use std::sync::atomic::AtomicBool;

/// The last sound could not be played.
pub static SILENT: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;

#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(target_os = "android"))]
pub use desktop::*;

/// What happened with a file to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    /// Written where the user chose.
    Done,
    /// Written to the Downloads folder without asking.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    InDownloads,
    Cancelled,
    Failed(String),
}
