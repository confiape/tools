//! The desktop of Linux: a single window for each user, the tray and the
//! global shortcut over D-Bus, and what X11 and Wayland do apart.

use std::collections::HashMap;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender, bounded};
use zbus::blocking::Connection;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::zvariant::{OwnedValue, Value};

use super::signal::{self, Shortcut, Signal};

pub mod floating;
pub mod panel;
mod portal;
mod tray;
mod wayland;
mod x11;

/// Name of packaging/tools-slint.desktop, which tells the system who this is.
const APPLICATION: &str = "tools-slint";
/// Only programs of the same user reach the session bus.
const NAME: &str = "com.warren.tools.slint";
const PATH: &str = "/com/warren/tools/slint";
const INTERFACE: &str = "org.freedesktop.Application";
/// Action that opens the window with a tool.
const OPEN_TOOL: &str = "open-tool";

/// None without a session bus, where there is no tray either.
static BUS: OnceLock<Option<Connection>> = OnceLock::new();

fn bus() -> Option<&'static Connection> {
    BUS.get_or_init(|| {
        let builder = zbus::blocking::connection::Builder::session().and_then(|builder| builder.method_timeout(Duration::from_secs(5)).serve_at(PATH, Instance));
        builder.and_then(|builder| builder.build()).inspect_err(|error| eprintln!("tools-slint: no session bus: {error}")).ok()
    })
    .as_ref()
}

pub fn is_wayland() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// What another start of the program asks for.
struct Instance;

fn token(data: &HashMap<String, OwnedValue>) -> Option<String> {
    let text = |name| data.get(name).and_then(|value| <&str>::try_from(value).ok()).filter(|text| !text.is_empty() && text.len() < 1000);
    text("activation-token").or_else(|| text("desktop-startup-id")).map(str::to_owned)
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Instance {
    fn activate(&self, platform_data: HashMap<String, OwnedValue>) {
        signal::send(Signal::Show { tool: None, token: token(&platform_data) });
    }

    fn open(&self, _uris: Vec<String>, platform_data: HashMap<String, OwnedValue>) {
        self.activate(platform_data);
    }

    fn activate_action(&self, action_name: &str, parameter: Vec<OwnedValue>, platform_data: HashMap<String, OwnedValue>) {
        if action_name == OPEN_TOOL {
            let tool = parameter.first().and_then(|value| <&str>::try_from(value).ok()).map(str::to_owned);
            signal::send(Signal::Show { tool, token: token(&platform_data) });
        }
    }
}

/// Whether this is the only one. If not, the other one shows its window,
/// unless this one was going to be hidden.
pub fn claim(tool: Option<&str>, hidden: bool) -> bool {
    let Some(bus) = bus() else { return true };
    match bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()) {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => return true,
        Ok(_) | Err(zbus::Error::NameTaken) => {}
        Err(error) => {
            eprintln!("tools-slint: {error}");
            return true;
        }
    }
    if hidden {
        return false;
    }
    let token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].iter().find_map(|name| std::env::var(name).ok()).unwrap_or_default();
    let data = HashMap::from([("activation-token", Value::from(token.as_str())), ("desktop-startup-id", Value::from(token.as_str()))]);
    let sent = match tool {
        Some(tool) => bus.call_method(Some(NAME), PATH, Some(INTERFACE), "ActivateAction", &(OPEN_TOOL, vec![Value::from(tool)], data)),
        None => bus.call_method(Some(NAME), PATH, Some(INTERFACE), "Activate", &(data,)),
    };
    // One that does not answer is stuck, and must not stop this one.
    sent.inspect_err(|error| eprintln!("tools-slint: the open window does not answer: {error}")).is_err()
}

/// Something that runs in its own thread until it is replaced or stopped.
struct Service {
    running: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Service {
    const fn new() -> Self {
        Self { running: None, thread: None }
    }

    fn stop(&mut self) {
        self.running = None;
    }

    /// Starts once the previous one has given back its names and keys.
    fn start(&mut self, name: &str, work: impl FnOnce(Receiver<()>) + Send + 'static) -> bool {
        self.stop();
        let previous = self.thread.take();
        let (running, stopped) = bounded(1);
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
            if let Some(previous) = previous {
                let _ = previous.join();
            }
            if !stopped.is_closed() {
                work(stopped);
            }
        });
        self.thread = thread.inspect_err(|error| eprintln!("tools-slint: {error}")).ok();
        self.running = self.thread.is_some().then_some(running);
        self.thread.is_some()
    }

    /// An asynchronous one, over the session bus.
    fn start_over_bus<F: Future<Output = zbus::Result<()>>>(&mut self, name: &'static str, work: impl FnOnce(zbus::Connection, Receiver<()>) -> F + Send + 'static) -> bool {
        self.stop();
        let Some(bus) = bus() else { return false };
        let bus = bus.inner().clone();
        self.start(name, move |stopped| {
            if let Err(error) = async_io::block_on(work(bus, stopped)) {
                eprintln!("tools-slint: {name}: {error}");
            }
        })
    }
}

static TRAY: Mutex<Service> = Mutex::new(Service::new());
static SHORTCUT: Mutex<Service> = Mutex::new(Service::new());

/// Shows or removes the icon. [`Signal::Tray`] tells when it is there, and that it is
/// not after waiting `patience` for the desktop.
pub fn set_tray(on: bool, patience: Duration) {
    let mut tray = TRAY.lock().unwrap_or_else(PoisonError::into_inner);
    if !on {
        tray.stop();
    } else if !tray.start_over_bus("tray", move |bus, stopped| tray::run(bus, stopped, patience)) {
        signal::send(Signal::Tray(false));
    }
}

/// The mark in the menu of the icon.
pub fn mark_mini(on: bool) {
    mark(tray::MINI, &tray::IS_MINI_ON, on);
}

pub fn mark_panel(on: bool) {
    mark(tray::PANEL, &tray::IS_PANEL_ON, on);
}

fn mark(entry: i32, place: &AtomicBool, on: bool) {
    if place.swap(on, Ordering::SeqCst) != on
        && let Some(Some(bus)) = BUS.get()
    {
        async_io::block_on(tray::update_menu(bus.inner(), entry));
    }
}

/// Becomes a new start of the program, which opens this page. Returns only if it cannot.
pub fn restart(page: &str) {
    use std::os::unix::process::CommandExt;
    if let Some(Some(bus)) = BUS.get() {
        // The new one must not take this one for another that is open.
        let _ = bus.release_name(NAME);
    }
    let error = std::process::Command::new("/proc/self/exe").args((!page.is_empty()).then_some(page)).exec();
    eprintln!("tools-slint: {error}");
}

/// On Wayland the system asks the user and decides the keys.
pub fn system_chooses_shortcut() -> bool {
    is_wayland()
}

/// Turns the shortcut on, with one of [`super::SHORTCUTS`], or off. [`Signal::Shortcut`] tells the result.
pub fn set_shortcut(choice: Option<usize>) {
    let mut shortcut = SHORTCUT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(choice) = choice else {
        shortcut.stop();
        return signal::send(Signal::Shortcut(Shortcut::Off));
    };
    let is_started = if is_wayland() {
        shortcut.start_over_bus("shortcut", portal::run)
    } else {
        shortcut.start("shortcut", move |stopped| {
            if let Err(error) = x11::watch_shortcut(choice, &stopped) {
                signal::send(Signal::Shortcut(Shortcut::Failed(error)));
            }
        })
    };
    if !is_started {
        signal::send(Signal::Shortcut(Shortcut::Failed("Este escritorio no ofrece atajos globales.".into())));
    }
}

/// The start of the text in the clipboard, up to about `limit` bytes. It is
/// read in another thread, so a program that does not answer stops nothing.
pub fn peek_clipboard(limit: usize, deliver: impl FnOnce(Option<String>) + Send + 'static) {
    super::in_big_thread(move || {
        let start = read_clipboard(&["text/plain;charset=utf-8", "UTF8_STRING"], limit + 4, Duration::from_secs(2));
        deliver(start.and_then(|mut start| {
            start.truncate(limit + 4);
            whole_letters(start)
        }));
    });
}

/// On Wayland it uses what the desktop has for clipboard managers. Without it, as on GNOME, it
/// asks through X11, which the desktops keep for old programs: there each program has a single
/// place to receive the clipboard, and the window library uses it to paste.
fn read_clipboard(formats: &[&str], limit: usize, time: Duration) -> Option<Vec<u8>> {
    if is_wayland()
        && let Ok(content) = wayland::read_clipboard(formats, limit, time)
    {
        return content;
    }
    x11::read_clipboard(formats, limit, time)
}

/// Waits until one of them has something to read. False when the time is over.
fn wait(descriptors: &[RawFd], limit: Option<Instant>) -> bool {
    let mut polls: Vec<libc::pollfd> = descriptors.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
    let time = limit.map_or(-1, |limit| limit.saturating_duration_since(Instant::now()).as_millis() as i32);
    // SAFETY: the pointer and the length are of the same list.
    unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, time) > 0 }
}

/// The image in the clipboard, as the content of a file.
pub fn clipboard_image() -> Option<Vec<u8>> {
    // Some programs make the PNG now, which takes a while with a large one.
    let formats = ["image/png", "image/jpeg", "image/webp", "image/bmp", "image/tiff"];
    read_clipboard(&formats, super::MAX_CLIPBOARD_IMAGE, Duration::from_secs(5)).filter(|image| !image.is_empty() && image.len() < super::MAX_CLIPBOARD_IMAGE)
}

/// Turns the start of a text into a valid one.
fn whole_letters(bytes: Vec<u8>) -> Option<String> {
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) => {
            let end = error.utf8_error().valid_up_to();
            // Only the last letter can be cut.
            let mut bytes = error.into_bytes();
            (bytes.len() - end < 4).then(|| {
                bytes.truncate(end);
                String::from_utf8(bytes).unwrap_or_default()
            })
        }
    }
}

/// Formats that password managers add to what must not be looked at.
const SECRET_FORMATS: [&str; 1] = ["x-kde-passwordManagerHint"];

/// Gives the keyboard to a window that is on the screen.
pub fn activate(window: &slint::Window, token: Option<&str>) {
    if panel::is_panel() {
        return panel::focus_panel(window);
    }
    if is_wayland() {
        if let Some(token) = token {
            wayland::activate(window, token);
        }
        return;
    }
    super::focus(window);
}

/// Gives back what the window used, once it is hidden.
pub fn release_memory() {
    #[cfg(target_env = "gnu")]
    // SAFETY: it can be called at any time from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}
