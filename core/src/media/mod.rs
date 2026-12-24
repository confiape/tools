//! Video and audio downloads: what the UI asks for, and what a backend answers.
//!
//! The program or library that talks to the sites is behind [`Backend`], so
//! the UI, the file handling and the error messages do not depend on it.

mod engine;
mod error;
mod names;
mod save;
mod session;

pub use engine::{ListLink, Telluride, list_link};
pub use error::{ErrorCode, MediaError};
pub use names::file_name;
pub use save::save_into;
pub use session::{clean_stale, download, Convert, Backend, Downloaded, Job, Jobs, Saver, WorkDir};

use std::sync::Arc;

use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Best,
    P1080,
    P720,
    P480,
}

impl Quality {
    /// Largest height wanted, or `None` for the best one offered.
    pub fn max_height(self) -> Option<u32> {
        match self {
            Quality::Best => None,
            Quality::P1080 => Some(1080),
            Quality::P720 => Some(720),
            Quality::P480 => Some(480),
        }
    }
}

/// What to save. Video comes as MP4 and audio as M4A when the site has them,
/// and otherwise as the site's own format. Only MP3 is converted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Video { quality: Quality },
    Audio,
    Mp3,
}

/// Videos of a playlist or a channel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct List {
    pub title: String,
    pub entries: Vec<Entry>,
    /// There can be more, which are not here.
    pub is_cut: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub title: String,
    pub url: String,
    /// In seconds.
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaInfo {
    pub title: String,
    pub uploader: Option<String>,
    pub site: Option<String>,
    /// In seconds.
    pub duration: Option<f64>,
    /// Height of the best video, or `None` when unknown or audio only.
    pub height: Option<u32>,
    /// JPEG, PNG, WebP or GIF.
    pub thumbnail: Option<Arc<[u8]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Preparing,
    Video,
    Audio,
    /// Video and audio in a single file.
    Media,
    Merging,
    Converting,
    Saving,
}

/// Progress of the current stage. Unknown figures are left out, not guessed.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    pub downloaded: Option<u64>,
    pub total: Option<u64>,
    /// Bytes per second.
    pub speed: Option<f64>,
    /// Seconds left.
    pub eta: Option<f64>,
}

impl Progress {
    pub fn stage(stage: Stage) -> Self {
        Progress { stage, downloaded: None, total: None, speed: None, eta: None }
    }
}

/// Accepts only web addresses. Anything else could reach local files, or be
/// taken for an option by a program that receives it.
pub fn parse_url(text: &str) -> Result<Url, MediaError> {
    let url = Url::parse(text.trim()).map_err(|_| MediaError::new(ErrorCode::InvalidUrl))?;
    let web = matches!(url.scheme(), "http" | "https");
    let plain = url.username().is_empty() && url.password().is_none();
    if web && plain && url.host_str().is_some() {
        Ok(url)
    } else {
        Err(MediaError::new(ErrorCode::InvalidUrl))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_web_addresses() {
        assert_eq!(parse_url(" https://example.com/a?b=1&c=2 ").unwrap().as_str(), "https://example.com/a?b=1&c=2");
        assert!(parse_url("HTTP://Example.com").is_ok());
    }

    #[test]
    fn rejects_everything_else() {
        for text in ["", "video", "example.com/a", "--exec=ls", "-o", "file:///etc/passwd", "ftp://a.b/c", "javascript:alert(1)", "data:,x", "https://", "https://user:pass@example.com/"] {
            assert_eq!(parse_url(text).unwrap_err().code, ErrorCode::InvalidUrl, "{text}");
        }
    }

    #[test]
    fn limits_the_height() {
        assert_eq!(Quality::P480.max_height(), Some(480));
        assert_eq!(Quality::Best.max_height(), None);
    }
}
