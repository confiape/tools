//! The main window as a panel that keeps the space of a side of the screen for itself. Only X11
//! lets a program ask for it. Of the desktops of Wayland, some have a protocol that the window
//! library does not offer and GNOME has none, but they take it from the X programs.

use std::cell::{Cell, RefCell};

use slint::platform::WindowEvent;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
use x11rb::protocol::xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, InputFocus, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::floating::{self, Atoms};
use crate::platform::signal::{self, Signal};
use crate::platform::{Area, Dock};

type Answer<T> = Result<T, Box<dyn std::error::Error>>;

struct Desktop {
    connection: RustConnection,
    root: u32,
    atoms: Atoms,
}

/// What was asked for.
#[derive(Clone, Copy, PartialEq)]
struct Kept {
    window: u32,
    is_right: bool,
    screen: Area,
    area: Area,
    /// From the side of the screen to the panel, where the desktop has something of its own.
    gap: i32,
    scale: f32,
}

thread_local! {
    static IS_ON: Cell<bool> = const { Cell::new(false) };
    static DESKTOP: RefCell<Option<Desktop>> = const { RefCell::new(None) };
    static KEPT: Cell<Option<Kept>> = const { Cell::new(None) };
}

/// Whether the next window is the panel.
pub fn set_panel(on: bool) {
    IS_ON.set(on);
}

pub fn is_panel() -> bool {
    IS_ON.get()
}

/// The window library chooses between Wayland and X11 once in each process.
pub fn panel_needs_restart() -> bool {
    super::is_wayland()
}

pub fn can_dock() -> bool {
    with(|_| Ok(())).is_some()
}

/// None without an X server.
fn with<T>(action: impl FnOnce(&Desktop) -> Answer<T>) -> Option<T> {
    DESKTOP.with_borrow_mut(|desktop| {
        if desktop.is_none() {
            *desktop = Desktop::new().inspect_err(|error| eprintln!("tools-slint: no panel: {error}")).ok();
        }
        action(desktop.as_ref()?).inspect_err(|error| eprintln!("tools-slint: panel: {error}")).ok()
    })
}

fn id_of(window: &slint::Window) -> Option<u32> {
    window.with_winit_window(|window| match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => Some(handle.window as u32),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    })?
}

impl Desktop {
    fn new() -> Answer<Self> {
        let (connection, screen) = RustConnection::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        std::thread::Builder::new().name("screens".into()).spawn(|| {
            if let Err(error) = watch() {
                eprintln!("tools-slint: screens: {error}");
            }
        })?;
        Ok(Self { connection, root, atoms })
    }

    /// The part of a screen without the bars of the desktop. False if the desktop does not tell.
    fn work_area(&self, screen: Area) -> Answer<(Area, bool)> {
        let numbers = |property| -> Answer<Vec<u32>> {
            let answer = self.connection.get_property(false, self.root, property, AtomEnum::CARDINAL, 0, 256)?.reply()?;
            Ok(answer.value32().map(Iterator::collect).unwrap_or_default())
        };
        // GNOME tells the one of each screen, for each workspace.
        let workspace = numbers(self.atoms._NET_CURRENT_DESKTOP)?.first().copied().unwrap_or_default();
        let name = self.connection.intern_atom(true, format!("_GTK_WORKAREAS_D{workspace}").as_bytes())?.reply()?.atom;
        if name != x11rb::NONE {
            let areas = numbers(name)?;
            let mut areas = areas.as_chunks().0.iter().map(|&[x, y, width, height]| Area { x: x as i32, y: y as i32, width: width as i32, height: height as i32 });
            if let Some(area) = areas.find_map(|area| area.common(screen)) {
                return Ok((area, true));
            }
        }
        let area = floating::work_area(&self.connection, self.root, &self.atoms)?;
        Ok((area.and_then(|area| area.common(screen)).unwrap_or(screen), area.is_some()))
    }

    fn dock(&self, window: u32, wanted: Dock, scale: f32) -> Answer<Area> {
        let screens = floating::monitors(&self.connection, self.root)?;
        let root = i32::from(self.connection.get_geometry(self.root)?.reply()?.width);
        let screen = *screens.iter().find(|&&screen| wanted.is_free(screen, &screens, root)).or(screens.first()).ok_or("no screens")?;
        let work = self.work_area(screen)?.0;
        let before = KEPT.get().filter(|kept| kept.window == window);
        // Once the panel is there, the work area starts after it.
        let gap = match before.filter(|kept| kept.is_right == wanted.is_right && kept.screen.x == screen.x) {
            Some(kept) => (kept.gap as f32 * scale / kept.scale).round() as i32,
            None if wanted.is_right => screen.x + screen.width - work.x - work.width,
            None => work.x - screen.x,
        };
        let free = Area { x: if wanted.is_right { screen.x } else { screen.x + gap }, width: screen.width - gap, y: work.y, height: work.height };
        let area = wanted.strip(free, wanted.pixels(scale, screen.width));
        let kept = Kept { window, is_right: wanted.is_right, screen, area, gap, scale };
        if before != Some(kept) {
            let (top, bottom) = (area.y as u32, (area.y + area.height - 1) as u32);
            let space = if wanted.is_right { [0, (root - area.x) as u32, 0, 0, 0, 0, top, bottom, 0, 0, 0, 0] } else { [(area.x + area.width) as u32, 0, 0, 0, top, bottom, 0, 0, 0, 0, 0, 0] };
            let set = |property, values: &[u32]| self.connection.change_property32(PropMode::REPLACE, window, property, AtomEnum::CARDINAL, values).map(drop);
            // The window library only makes the first one of this kind, not when it is shown again.
            self.connection.change_property32(PropMode::REPLACE, window, self.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[self.atoms._NET_WM_WINDOW_TYPE_DOCK])?;
            set(self.atoms._NET_WM_STRUT_PARTIAL, &space)?;
            set(self.atoms._NET_WM_STRUT, &space[..4])?;
            // It has to come before the move, which goes through another connection.
            self.connection.get_input_focus()?.reply()?;
            KEPT.set(Some(kept));
        }
        Ok(area)
    }
}

/// Keeps the space and tells where the window has to be. None if it is not there yet.
pub fn dock(window: &slint::Window, wanted: Dock) -> Option<Area> {
    let id = id_of(window)?;
    // The window library only hears a new scale from a service that not all the desktops have.
    let told = with(|desktop| Ok(floating::scale_of(&desktop.connection))).flatten();
    if let Some(scale_factor) = told.filter(|told| (told - window.scale_factor()).abs() > 0.01) {
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
    }
    with(|desktop| desktop.dock(id, wanted, window.scale_factor()))
}

/// The space goes away with the window.
pub fn undock() {
    KEPT.set(None);
}

/// Whether the desktop left the space free.
pub fn is_docked() -> bool {
    let Some(kept) = KEPT.get() else { return true };
    with(|desktop| desktop.work_area(kept.screen)).is_none_or(|(area, is_known)| is_known && area.common(kept.area).is_none())
}

/// The desktops do not give the keyboard to a panel when it is clicked: it has to ask.
pub fn focus_panel(window: &slint::Window) {
    if let Some(id) = id_of(window) {
        with(|desktop| Ok(desktop.connection.set_input_focus(InputFocus::PARENT, id, x11rb::CURRENT_TIME)?.check()?));
    }
}

/// It was made as a panel.
pub fn prepare_panel(_window: &slint::Window) {}

/// The desktop puts it below what fills the screen.
pub fn cover_panel(_window: &slint::Window, _is_covered: bool) {}

/// The parts of the screens that windows can use, the main one first.
pub fn work_areas() -> Vec<Area> {
    with(|desktop| floating::monitors(&desktop.connection, desktop.root)?.into_iter().map(|screen| Ok(desktop.work_area(screen)?.0)).collect()).unwrap_or_default()
}

/// Tells when the screens, their scale or the bars of the desktop change.
fn watch() -> Answer<()> {
    let (connection, screen) = RustConnection::connect(None)?;
    let root = connection.setup().roots[screen].root;
    let areas = connection.intern_atom(false, b"_NET_WORKAREA")?.reply()?.atom;
    connection.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
    connection.randr_select_input(root, NotifyMask::SCREEN_CHANGE)?;
    connection.flush()?;
    loop {
        match connection.wait_for_event()? {
            Event::PropertyNotify(change) if ![areas, AtomEnum::RESOURCE_MANAGER.into()].contains(&change.atom) => {}
            _ => signal::send(Signal::Screens),
        }
    }
}
