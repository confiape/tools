//! What X11 lets any program do: take a key for itself and read the clipboard.

use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use async_channel::Receiver;
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, GrabMode, ModMask, Property, WindowClass};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;

use super::{SECRET_FORMATS, whole_letters};
use crate::platform::SHORTCUTS;
use crate::platform::signal::{self, Shortcut, Signal};

const SPACE: u32 = 0x20;
/// The first letter of a held key comes again and again.
const REPEAT: Duration = Duration::from_millis(400);

/// Waits until one of them has something to read. False when the time is over.
fn wait(descriptors: &[RawFd], limit: Option<Instant>) -> bool {
    let mut polls: Vec<libc::pollfd> = descriptors.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
    let time = limit.map_or(-1, |limit| limit.saturating_duration_since(Instant::now()).as_millis() as i32);
    // SAFETY: the pointer and the length are of the same list.
    unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, time) > 0 }
}

pub fn watch_shortcut(choice: usize, stopped: &Receiver<()>) -> Result<(), String> {
    const LOST: &str = "Se perdió la conexión con el escritorio.";
    let lost = |_| LOST.to_owned();
    let (connection, screen) = RustConnection::connect(None).map_err(|_| "Este escritorio no permite atajos globales.")?;
    let root = connection.setup().roots[screen].root;
    let shortcut = SHORTCUTS[choice.min(SHORTCUTS.len() - 1)];
    let (first, last) = (connection.setup().min_keycode, connection.setup().max_keycode);
    let mapping = connection.get_keyboard_mapping(first, last - first + 1).map_err(|_| LOST)?.reply().map_err(|_| LOST)?;
    let per_key = usize::from(mapping.keysyms_per_keycode).max(1);
    let key = mapping.keysyms.chunks(per_key).position(|symbols| symbols.first() == Some(&SPACE)).map(|at| first + at as u8).ok_or("El teclado no tiene barra espaciadora.")?;
    let mut keys = ModMask::from(0u16);
    for (is_used, mask) in [(shortcut.control, ModMask::CONTROL), (shortcut.shift, ModMask::SHIFT), (shortcut.alt, ModMask::M1)] {
        if is_used {
            keys |= mask;
        }
    }
    // The locks count as keys that are pressed.
    for locks in [ModMask::from(0u16), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
        match connection.grab_key(false, root, keys | locks, key, GrabMode::ASYNC, GrabMode::ASYNC).map_err(|_| LOST)?.check() {
            Ok(()) => {}
            Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Access => return Err(shortcut.taken()),
            Err(error) => return Err(format!("El sistema no aceptó el atajo: {error}")),
        }
    }
    signal::send(Signal::Shortcut(Shortcut::Ready(shortcut.name.into())));

    // The end of this pipe tells the loop to finish.
    let (ours, theirs) = UnixStream::pair().map_err(|error| error.to_string())?;
    let stopped = stopped.clone();
    std::thread::Builder::new()
        .name("shortcut-stop".into())
        .spawn(move || {
            let _ = stopped.recv_blocking();
            drop(theirs);
        })
        .map_err(|error| error.to_string())?;
    let mut last_press: Option<Instant> = None;
    loop {
        while let Some(event) = connection.poll_for_event().map_err(lost)? {
            if let Event::KeyPress(_) = event {
                let is_repeated = last_press.is_some_and(|last| last.elapsed() < REPEAT);
                last_press = Some(Instant::now());
                if !is_repeated {
                    signal::send(Signal::Search { token: None });
                }
            }
        }
        let descriptors = [connection.stream().as_raw_fd(), ours.as_raw_fd()];
        wait(&descriptors, None);
        if wait(&descriptors[1..], Some(Instant::now())) {
            return Ok(());
        }
    }
}

pub fn peek_clipboard(limit: usize) -> Option<String> {
    let mut start = read_clipboard(&["UTF8_STRING"], limit + 4, Duration::from_secs(2))?;
    start.truncate(limit + 4);
    whole_letters(start)
}

/// The first of these formats that the clipboard has, up to about `limit` bytes.
pub fn read_clipboard(formats: &[&str], limit: usize, time: Duration) -> Option<Vec<u8>> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let window = connection.generate_id().ok()?;
    let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    connection.create_window(0, window, root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &aux).ok()?;
    let atom = |name: &str| Some(connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
    let (clipboard, targets, chunks) = (atom("CLIPBOARD")?, atom("TARGETS")?, atom("INCR")?);
    let secret: Vec<Atom> = SECRET_FORMATS.iter().filter_map(|name| atom(name)).collect();
    let place = atom("TOOLS_SLINT_CLIPBOARD")?;
    let end = Instant::now() + time;
    let next = || loop {
        if let Some(event) = connection.poll_for_event().ok()? {
            return Some(event);
        }
        if !wait(&[connection.stream().as_raw_fd()], Some(end)) {
            return None;
        }
    };
    let ask = |format: Atom| {
        connection.convert_selection(window, clipboard, format, place, x11rb::CURRENT_TIME).ok()?;
        connection.flush().ok()?;
        loop {
            if let Event::SelectionNotify(answer) = next()? {
                return (answer.property != x11rb::NONE).then_some(());
            }
        }
    };
    let read = |length: usize| connection.get_property(true, window, place, AtomEnum::ANY, 0, length.div_ceil(4) as u32).ok()?.reply().ok();

    ask(targets)?;
    let offered: Vec<Atom> = read(4096)?.value32()?.collect();
    if offered.iter().any(|format| secret.contains(format)) {
        return None;
    }
    let format = formats.iter().filter_map(|name| atom(name)).find(|format| offered.contains(format))?;
    ask(format)?;
    let start = read(limit)?;
    if start.type_ != chunks {
        return Some(start.value);
    }
    // A long one comes in parts, each one after the previous is deleted.
    let mut out = Vec::new();
    while out.len() < limit {
        loop {
            if let Event::PropertyNotify(change) = next()?
                && change.atom == place
                && change.state == Property::NEW_VALUE
            {
                break;
            }
        }
        let part = connection.get_property(true, window, place, AtomEnum::ANY, 0, 1 << 20).ok()?.reply().ok()?;
        if part.value.is_empty() {
            break;
        }
        out.extend(part.value);
    }
    Some(out)
}
