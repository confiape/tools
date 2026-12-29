//! What the desktop tells the application, from any thread.

use std::sync::{Mutex, PoisonError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// Bring the window to the front, with this tool if there is one. The token
    /// is the permission of Wayland to take the keyboard.
    Show { tool: Option<String>, token: Option<String> },
    /// The global shortcut.
    Search { token: Option<String> },
    Quit,
    /// Show or close the small window.
    ToggleMini,
    /// Make the window a panel, or a normal one again.
    TogglePanel,
    /// The screens or the bars of the desktop are others.
    Screens,
    /// Something fills the screen of the panel, or does not any more.
    #[cfg_attr(not(windows), allow(dead_code))]
    Filled(bool),
    /// The desktop closed the small window by itself.
    #[cfg_attr(windows, allow(dead_code))]
    MiniLost,
    /// Whether the icon is on the screen, so the window can hide.
    Tray(bool),
    Shortcut(Shortcut),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Shortcut {
    #[default]
    Off,
    /// The system is asking the user. Only on Wayland.
    #[cfg_attr(windows, allow(dead_code))]
    Waiting,
    /// The keys, as the system describes them.
    Ready(String),
    Failed(String),
}

/// Those that came before the window existed wait here.
static WAITING: Mutex<Vec<Signal>> = Mutex::new(Vec::new());

pub fn send(signal: Signal) {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner).push(signal);
    // Fails before the window exists, which looks at them once.
    let _ = slint::invoke_from_event_loop(crate::app::receive_signals);
}

pub fn take() -> Vec<Signal> {
    std::mem::take(&mut WAITING.lock().unwrap_or_else(PoisonError::into_inner))
}
