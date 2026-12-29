//! The main window as a bar of the desktop, like the taskbar, so that maximized windows end where
//! it starts. For Windows the bar is the hidden window, which hears what changes, and the main one is put in its place.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::platform::windows::{CornerPreference, WindowExtWindows};
use slint::winit_030::winit::window::WindowLevel;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows_sys::Win32::UI::Shell::{ABE_LEFT, ABE_RIGHT, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage};

use super::{PANEL_EVENT, WINDOW, screens};
use crate::platform::{Area, Dock};

thread_local! {
    static IS_ON: Cell<bool> = const { Cell::new(false) };
    /// What was asked for, with its side.
    static KEPT: Cell<Option<(bool, Area)>> = const { Cell::new(None) };
}

pub fn set_panel(on: bool) {
    IS_ON.set(on);
}

pub fn is_panel() -> bool {
    IS_ON.get()
}

pub fn panel_needs_restart() -> bool {
    false
}

pub fn can_dock() -> bool {
    true
}

fn bar(window: HWND) -> APPBARDATA {
    // SAFETY: zeros are valid for all its fields.
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = window;
    data.uCallbackMessage = PANEL_EVENT;
    data
}

/// Keeps the space in the main screen and tells where the window has to be. None if Windows cannot yet.
pub fn dock(window: &slint::Window, wanted: Dock) -> Option<Area> {
    window.with_winit_window(|_| ())?;
    let bar_window = WINDOW.load(Ordering::SeqCst) as HWND;
    if bar_window.is_null() {
        return None;
    }
    let mut data = bar(bar_window);
    // SAFETY: the structures tell their sizes and live until each call returns.
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut info) == 0 {
            return None;
        }
        // It says no when it already has it, unless the taskbar started again.
        let is_new = SHAppBarMessage(ABM_NEW, &mut data) != 0;
        let RECT { left, top, right, bottom } = info.rcMonitor;
        let width = wanted.pixels(window.scale_factor(), right - left);
        // Windows moves the outer side away from the other bars, so the inner one has to follow.
        let follow = |rect: &mut RECT| if wanted.is_right { rect.left = rect.right - width } else { rect.right = rect.left + width };
        data.uEdge = if wanted.is_right { ABE_RIGHT } else { ABE_LEFT };
        data.rc = RECT { left, top, right, bottom };
        follow(&mut data.rc);
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        follow(&mut data.rc);
        let area = |rect: RECT| Area { x: rect.left, y: rect.top, width: rect.right - rect.left, height: rect.bottom - rect.top };
        // Each time that it is set, the other bars hear it.
        if is_new || KEPT.get() != Some((wanted.is_right, area(data.rc))) {
            SHAppBarMessage(ABM_SETPOS, &mut data);
            follow(&mut data.rc);
        }
        KEPT.set(Some((wanted.is_right, area(data.rc))));
        Some(area(data.rc))
    }
}

/// Gives the space back.
pub fn undock() {
    if KEPT.take().is_some() {
        // SAFETY: the structure lives until the call returns.
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut bar(WINDOW.load(Ordering::SeqCst) as HWND)) };
    }
}

/// Whether Windows left the space free.
pub fn is_docked() -> bool {
    KEPT.get().is_none_or(|(_, area)| screens().iter().all(|screen| screen.common(area).is_none()))
}

/// A click already gives it the keyboard.
pub fn focus_panel(_window: &slint::Window) {}

/// Over the windows that are dragged there, without a button in the taskbar, and up to the corners of the screen.
pub fn prepare_panel(window: &slint::Window) {
    window.with_winit_window(|window| {
        window.set_skip_taskbar(true);
        window.set_corner_preference(CornerPreference::DoNotRound);
        window.set_window_level(WindowLevel::AlwaysOnTop);
    });
}

/// Goes below what fills the screen, such as a video.
pub fn cover_panel(window: &slint::Window, is_covered: bool) {
    window.with_winit_window(|window| window.set_window_level(if is_covered { WindowLevel::AlwaysOnBottom } else { WindowLevel::AlwaysOnTop }));
}
