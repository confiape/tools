//! Sends files and text to another device with this same application, in the
//! local network. `channel` is the encryption; here is what is said inside.
//!
//! The sender offers names and sizes, and the receiver accepts or not. Then each
//! file goes in pieces, ends with its SHA-256, and the receiver answers when it
//! is in its folder. Either one can end it at any time and say why.

pub mod channel;
pub mod discover;
pub mod receive;
pub mod transmit;

use std::io::ErrorKind;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use self::channel::{Channel, Kind};
use super::address;

pub const PORT: u16 = 48650;
pub const MAX_FILES: usize = 1000;
/// Letters of a text, which is shown and not saved.
pub const MAX_TEXT: usize = 1024 * 1024;
const MAX_OFFER: usize = 1024 * 1024;
/// How long the receiver has to say yes.
const DECISION: Duration = Duration::from_secs(180);
const MAX_DEVICE_NAME: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    /// Not known for some files of Android.
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// Name of the device.
    pub from: String,
    #[serde(default)]
    pub files: Vec<Item>,
    /// Size of a text, which goes instead of files.
    #[serde(default)]
    pub text: Option<u64>,
}

impl Offer {
    /// Reads what the other one says, which can be anything.
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut offer: Self = serde_json::from_slice(bytes).ok()?;
        offer.from = device_name(&offer.from);
        for item in &mut offer.files {
            item.name = crate::files::names::received(&item.name);
        }
        let is_good = match offer.text {
            Some(size) => offer.files.is_empty() && size <= MAX_TEXT as u64,
            None => (1..=MAX_FILES).contains(&offer.files.len()),
        };
        // More than any disk would overflow the sums.
        (is_good && offer.files.iter().all(|item| item.size.is_none_or(|size| size < 1 << 50))).then_some(offer)
    }

    /// Of the files whose size is known.
    pub fn total(&self) -> u64 {
        self.text.unwrap_or_default() + self.files.iter().filter_map(|item| item.size).sum::<u64>()
    }

    pub fn is_exact(&self) -> bool {
        self.files.iter().all(|item| item.size.is_some())
    }
}

/// Name of a device in one line.
pub fn device_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(MAX_DEVICE_NAME).collect();
    let name = name.trim();
    if name.is_empty() { "Otro dispositivo".into() } else { name.into() }
}

/// Why a side ends it before time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reason {
    Cancelled = 1,
    Rejected = 2,
    NoSpace = 3,
    CannotSave = 4,
    /// The sender could not read the file, or it changed.
    Unreadable = 5,
    /// Something that this version does not expect.
    Broken = 6,
}

impl Reason {
    fn read(content: &[u8]) -> Self {
        let known = [Self::Cancelled, Self::Rejected, Self::NoSpace, Self::CannotSave, Self::Unreadable];
        known.into_iter().find(|reason| content == [*reason as u8]).unwrap_or(Self::Broken)
    }

    /// What to tell when the other side says it.
    fn explain(self) -> &'static str {
        match self {
            Self::Cancelled => "El otro dispositivo lo canceló",
            Self::Rejected => "El otro dispositivo no lo aceptó",
            Self::NoSpace => "El otro dispositivo no tiene espacio suficiente",
            Self::CannotSave => "El otro dispositivo no pudo guardar el archivo",
            Self::Unreadable => "El otro dispositivo no pudo leer el archivo, o cambió mientras se enviaba",
            Self::Broken => "El otro dispositivo no entendió el envío. Actualiza Tools en los dos",
        }
    }
}

/// How a transfer fails.
#[derive(Debug)]
enum Failure {
    /// The other side said why, so there is nothing to tell it.
    Theirs(Reason),
    /// The reason for the other side, and the sentence for this one.
    Ours(Reason, String),
    Connection(std::io::Error),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Connection(error)
    }
}

const CANCELLED: &str = "Cancelado";

impl Failure {
    fn cancelled() -> Self {
        Self::Ours(Reason::Cancelled, CANCELLED.into())
    }

    /// Tells the other side if needed, and gives the sentence for this one.
    fn end(self, channel: Channel) -> String {
        match self {
            Self::Theirs(reason) => {
                channel.close(None);
                reason.explain().into()
            }
            Self::Ours(reason, text) => {
                channel.close(Some((Kind::Abort, reason as u8)));
                text
            }
            // Stopped while it waited.
            Self::Connection(error) if error.kind() == ErrorKind::Interrupted => Self::cancelled().end(channel),
            Self::Connection(error) if error.kind() == ErrorKind::InvalidData => Self::Ours(Reason::Broken, "Lo que llegó del otro dispositivo no se entiende".into()).end(channel),
            Self::Connection(error) => {
                channel.close(None);
                lost(&error)
            }
        }
    }
}

fn lost(error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe | ErrorKind::NotConnected => "Se perdió la conexión con el otro dispositivo".into(),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "El otro dispositivo dejó de responder".into(),
        _ => address::explain(error),
    }
}

/// How far a transfer is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub name: String,
    /// From 1.
    pub file: usize,
    pub files: usize,
    pub done: u64,
    /// When all the sizes are known.
    pub total: Option<u64>,
}

#[cfg(test)]
mod tests;
