//! The window as a panel at one side of the screen, with its space for itself.

use std::time::Duration;

use slint::{ComponentHandle, Global, LogicalSize, PhysicalPosition, PhysicalSize, SharedString, Timer, TimerMode};
use tools_core::env::Env;

use super::mini::later;
use super::{App, with};
use crate::platform::{self, Area, Dock};
use crate::ui::Mini;

/// In logical pixels, with the names of `SettingsPage`.
const WIDTHS: [f32; 4] = [340.0, 400.0, 480.0, 600.0];
const USUAL: usize = 1;
/// The one of `MainWindow`.
const NORMAL: LogicalSize = LogicalSize::new(1100.0, 740.0);
/// About what the desktop puts around it: the title bar and the borders.
const FRAME: LogicalSize = LogicalSize::new(16.0, 40.0);
/// Until the window is there.
const SOON: Duration = Duration::from_millis(50);
/// A change of the screens comes in several parts.
const CHANGED: Duration = Duration::from_millis(250);
/// What the desktop takes to give the space.
const DOCKED: Duration = Duration::from_millis(900);

#[derive(Default)]
pub struct Panel {
    /// The window is one now.
    pub is_on: bool,
    /// The program ends to start again as the other kind of window.
    pub restarts: bool,
    /// Where it is.
    area: Option<Area>,
    wait: Timer,
    check: Timer,
}

impl App {
    fn wanted_dock(&self) -> (Dock, usize) {
        let at = self.services.setting("panel-width").and_then(|text| WIDTHS.iter().position(|width| text == width.to_string())).unwrap_or(USUAL);
        (Dock { is_right: self.services.setting("panel-side").as_deref() != Some("left"), width: WIDTHS[at] }, at)
    }

    /// Before the window is on the screen.
    pub(super) fn start_panel(&mut self) {
        let (dock, width) = self.wanted_dock();
        self.desktop.panel.is_on = platform::is_panel();
        let options = self.options();
        options.set_panel_restarts(platform::panel_needs_restart());
        options.set_panel_right(dock.is_right);
        options.set_panel_width(width as i32);
        options.set_panel(self.desktop.panel.is_on);
        options.set_panel_status(self.has_panel_status());
        self.connect_status(&Mini::get(&self.window));
        self.follow_status();
        if self.is_on("panel") && !self.desktop.panel.is_on {
            self.tell_no_panel();
        }
        platform::mark_panel(self.desktop.panel.is_on);
        self.shape_panel();
    }

    fn tell_no_panel(&self) {
        self.options().set_panel_note("Este escritorio no deja poner paneles: hace falta X11 o XWayland.".into());
    }

    /// Close to its size, so that it does not jump once it is there.
    fn shape_panel(&self) {
        if self.desktop.panel.is_on {
            let (dock, _) = self.wanted_dock();
            if let Some(&screen) = platform::work_areas().first() {
                self.move_window(dock.strip(screen, dock.pixels(self.window.window().scale_factor(), screen.width)));
            }
            self.dock_in(SOON);
        }
    }

    fn move_window(&self, area: Area) {
        let window = self.window.window();
        window.set_position(PhysicalPosition::new(area.x, area.y));
        window.set_size(PhysicalSize::new(area.width as u32, area.height as u32));
    }

    fn dock_in(&self, time: Duration) {
        self.desktop.panel.wait.start(TimerMode::SingleShot, time, || with(App::dock));
    }

    /// The screens can be others, or their scale.
    pub(super) fn follow_screens(&self) {
        if self.desktop.panel.is_on && !self.desktop.is_hidden {
            self.dock_in(CHANGED);
        }
    }

    /// Takes the space at its side and goes there.
    fn dock(&mut self) {
        if !self.desktop.panel.is_on || self.desktop.is_hidden {
            return;
        }
        let window = self.window.window();
        let Some(area) = platform::dock(window, self.wanted_dock().0) else { return self.dock_in(SOON) };
        platform::prepare_panel(window);
        self.desktop.panel.area = Some(area);
        let (position, size) = (window.position(), window.size());
        if (position.x, position.y, size.width as i32, size.height as i32) != (area.x, area.y, area.width, area.height) {
            self.move_window(area);
        }
        self.desktop.panel.check.start(TimerMode::SingleShot, DOCKED, || with(App::check_panel));
    }

    fn check_panel(&mut self) {
        let note = if platform::is_docked() { "" } else { "Este escritorio no le reserva el espacio, así que puede tapar otras ventanas o quedar en otro sitio." };
        self.options().set_panel_note(note.into());
    }

    pub(super) fn cover_panel(&self, is_covered: bool) {
        if self.desktop.panel.is_on && !self.desktop.is_hidden {
            platform::cover_panel(self.window.window(), is_covered);
        }
    }

    pub(super) fn set_panel(&mut self, on: bool) {
        if on && !platform::can_dock() {
            return self.tell_no_panel();
        }
        self.services.set_setting("panel", if on { "on" } else { "off" });
        self.options().set_panel_note(SharedString::default());
        if on == self.desktop.panel.is_on {
            return;
        }
        if platform::panel_needs_restart() {
            self.desktop.panel.restarts = true;
            let _ = slint::quit_event_loop();
            return;
        }
        // Its kind is chosen when it is made, so it is another window.
        platform::undock();
        let _ = self.window.hide();
        self.desktop.is_hidden = true;
        self.desktop.panel.is_on = on;
        platform::set_panel(on);
        platform::mark_panel(on);
        self.options().set_panel(on);
        if !on {
            let (scale, screen) = (self.window.window().scale_factor(), platform::work_areas().first().copied());
            let (size, frame) = (NORMAL.to_physical(scale), FRAME.to_physical(scale));
            if let Some(screen) = screen {
                // The desktop can take a moment to give the space back.
                let screen = self.desktop.panel.area.take().map_or(screen, |panel| Dock::without(panel, screen));
                let (frame_width, frame_height) = (frame.width as i32, frame.height as i32);
                let (width, height) = ((size.width as i32).min(screen.width - frame_width), (size.height as i32).min(screen.height - frame_height));
                self.move_window(Area { x: screen.x + (screen.width - width - frame_width) / 2, y: screen.y + (screen.height - height - frame_height) / 2, width, height });
            }
        }
        self.show_window(None);
    }

    pub(super) fn set_panel_place(&mut self, is_right: bool, width: usize) {
        self.services.set_setting("panel-side", if is_right { "right" } else { "left" });
        self.services.set_setting("panel-width", &WIDTHS[width.min(WIDTHS.len() - 1)].to_string());
        self.options().set_panel_right(is_right);
        self.options().set_panel_width(width as i32);
        self.dock();
    }

    /// It has no title bar with a button for it.
    fn close_panel(&mut self) {
        self.close();
        if self.desktop.is_hidden {
            let _ = self.window.hide();
        }
    }

    /// Once it is on the screen again.
    pub(super) fn show_panel(&self) {
        self.shape_panel();
    }
}

pub fn connect(options: &crate::ui::Options) {
    options.on_set_panel(|on| later(move |app| app.set_panel(on)));
    options.on_set_panel_place(|is_right, width| later(move |app| app.set_panel_place(is_right, width as usize)));
    options.on_close_panel(|| later(App::close_panel));
}
