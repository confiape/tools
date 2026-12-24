//! Only for tests, with the feature `inspect`: tells what is on the screen as
//! text, and presses or fills controls, from a socket. Android needs it, since
//! Slint does not publish its accessibility tree there. See scripts/ui-tests.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::mpsc::sync_channel;
use std::sync::{Mutex, PoisonError};

#[cfg(target_os = "android")]
use std::os::android::net::SocketAddrExt;
#[cfg(not(target_os = "android"))]
use std::os::linux::net::SocketAddrExt;

use i_slint_core::accessibility::{AccessibilityAction, AccessibleStringProperty as Property};
use i_slint_core::item_tree::ItemRc;
use i_slint_core::items::AccessibleRole;
use i_slint_core::lengths::LogicalPoint;
use i_slint_core::window::{PopupWindowLocation, WindowInner};
use slint::ComponentHandle;

const ADDRESS: &str = "tools-slint-inspect";

/// On Android, the window can close and open again in the same process.
static WINDOW: Mutex<Option<slint::Weak<crate::ui::MainWindow>>> = Mutex::new(None);

pub fn start(window: slint::Weak<crate::ui::MainWindow>) {
    if WINDOW.lock().unwrap_or_else(PoisonError::into_inner).replace(window).is_some() {
        return;
    }
    let address = std::os::unix::net::SocketAddr::from_abstract_name(ADDRESS).expect("a valid name");
    let listener = match UnixListener::bind_addr(&address) {
        Ok(listener) => listener,
        Err(error) => return eprintln!("tools-slint: inspect: {error}"),
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).is_err() {
                continue;
            }
            let (send, receive) = sync_channel(1);
            let Some(window) = WINDOW.lock().unwrap_or_else(PoisonError::into_inner).clone() else { continue };
            let asked = slint::invoke_from_event_loop(move || {
                let _ = send.send(window.upgrade().map(|window| ask(window.window(), line.trim_end_matches('\n'))).unwrap_or_default());
            });
            if asked.is_ok() {
                let _ = (&stream).write_all(receive.recv().unwrap_or_default().as_bytes());
            }
        }
    });
}

/// Those that start with "mini" and a tab are for the small window.
fn ask(window: &slint::Window, command: &str) -> String {
    match command.strip_prefix("mini\t") {
        None => answer(window, command),
        #[cfg(target_os = "linux")]
        Some(command) => crate::app::mini_window().map_or("closed\n".into(), |mini| {
            if command == "place" {
                let (at, size) = (mini.window().position(), mini.window().size());
                return format!("{} {} {} {}\n", at.x, at.y, size.width, size.height);
            }
            answer(mini.window(), command)
        }),
        #[cfg(target_os = "android")]
        Some(_) => "closed\n".into(),
    }
}

/// "dump", "press LABEL" or "set LABEL VALUE", separated by tabs.
fn answer(window: &slint::Window, command: &str) -> String {
    let inner = WindowInner::from_pub(window);
    let scale = window.scale_factor();
    let mut out = Vec::new();
    collect(ItemRc::new_root(inner.component()), LogicalPoint::default(), &mut out);
    for popup in inner.active_popups().iter() {
        let at = if let PopupWindowLocation::ChildWindow(at) = popup.location { at } else { LogicalPoint::default() };
        collect(ItemRc::new_root(popup.component.clone()), at, &mut out);
    }
    let mut parts = command.split('\t');
    let (verb, label) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let target = || out.iter().rev().find(|(item, _)| property(item, Property::Label) == label && item.accessible_role() != AccessibleRole::Text);
    match verb {
        "dump" => {
            let rows = out.iter().map(|(item, at)| {
                let size = item.geometry().size;
                let texts = [("role", format!("{:?}", item.accessible_role()).to_lowercase()), ("label", property(item, Property::Label)), ("value", property(item, Property::Value)), ("description", property(item, Property::Description))];
                let texts = texts.map(|(name, text)| format!("\"{name}\":{}", quoted(text))).join(",");
                let states = [("checked", Property::Checked), ("expanded", Property::Expanded), ("selected", Property::ItemSelected), ("enabled", Property::Enabled)];
                let states: String = states.into_iter().filter_map(|(name, what)| Some(format!(",\"{name}\":{}", item.accessible_string_property(what)? == "true"))).collect();
                format!("{{{texts}{states},\"box\":[{:.0},{:.0},{:.0},{:.0}]}}\n", at.x * scale, at.y * scale, size.width * scale, size.height * scale)
            });
            rows.collect()
        }
        "press" | "set" => match target() {
            Some((item, _)) => {
                let value = command.splitn(3, '\t').nth(2).unwrap_or_default().replace("\\n", "\n");
                item.accessible_action(&if verb == "press" { AccessibilityAction::Default } else { AccessibilityAction::SetValue(value.into()) });
                "ok\n".into()
            }
            None => "missing\n".into(),
        },
        _ => "unknown\n".into(),
    }
}

/// As a JSON string.
fn quoted(text: String) -> String {
    let escaped: String = text
        .chars()
        .map(|c| match c {
            '"' | '\\' => format!("\\{c}"),
            c if c.is_control() => format!("\\u{:04x}", c as u32),
            c => c.into(),
        })
        .collect();
    format!("\"{escaped}\"")
}

fn property(item: &ItemRc, what: Property) -> String {
    item.accessible_string_property(what).unwrap_or_default().into()
}

/// Everything with a role that is not hidden, with its place in the window.
fn collect(root: ItemRc, offset: LogicalPoint, out: &mut Vec<(ItemRc, LogicalPoint)>) {
    let mut pending = vec![root];
    while let Some(item) = pending.pop() {
        if item.accessible_role() != AccessibleRole::None && item.is_visible() {
            let at = item.map_to_window(item.geometry().origin);
            out.push((item.clone(), LogicalPoint::new(at.x + offset.x, at.y + offset.y)));
        }
        let mut children = Vec::new();
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            children.push(item);
        }
        pending.extend(children.into_iter().rev());
    }
}
