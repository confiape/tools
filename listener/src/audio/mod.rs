//! What sounds in the computer, as mono samples. Each system has its own file, with a `record` that only returns
//! when nobody wants more, or with an error.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as system;

use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::{Event, emit};

pub const RATE: usize = 16_000;

/// Sends the sound without end. If it is cut, as when the sound of the system starts again, it connects again.
/// Without `device`, it follows the output that the user has chosen.
pub fn capture(device: Option<String>, out: Sender<Vec<f32>>) {
    let mut last = String::new();
    while let Err(error) = system::record(device.as_deref(), &out) {
        let reason = format!("{error:#}");
        // Once for each reason, since it tries every second.
        if reason != last {
            emit(Event::Lost(reason.clone()));
            last = reason;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Sends a file at the speed of its sound.
pub fn play(file: &Path, out: Sender<Vec<f32>>) -> Result<()> {
    let bytes = std::fs::read(file).with_context(|| file.display().to_string())?;
    let samples: Vec<f32> = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair) as f32 / 32768.0).collect();
    std::thread::spawn(move || {
        for part in samples.chunks(RATE / 10) {
            std::thread::sleep(Duration::from_millis(100));
            if out.send(part.to_vec()).is_err() {
                return;
            }
        }
        // As a computer in silence, so that the last phrase is closed.
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    });
    Ok(())
}
