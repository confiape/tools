//! Logic of every tool. Nothing here knows about the user interface toolkit:
//! a tool is a function that describes its screen with [`ui::Ui`].

pub mod child_env;
pub mod collate;
pub mod component;
pub mod detect;
pub mod encoding;
pub mod env;
pub mod error;
pub mod files;
pub mod fuzzy;
pub mod js;
pub mod json;
#[cfg(any(target_os = "linux", windows))]
pub mod listen;
pub mod media;
pub mod net;
pub mod registry;
pub mod shell;
#[cfg(not(target_os = "android"))]
pub mod status;
#[cfg(not(target_os = "android"))]
pub mod terminal;
pub mod text;
pub mod tools;
pub mod ui;
pub mod warnings;
pub mod xml;
pub mod yaml;

pub use error::{Error, Result};
