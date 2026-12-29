//! Icon in the tray: StatusNotifierItem and its menu, over D-Bus.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_channel::Receiver;
use async_io::Timer;
use futures_lite::{FutureExt, StreamExt};
use zbus::fdo::DBusProxy;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Structure, Value};
use zbus::{Connection, MatchRule, MessageStream, Result, interface};

use crate::platform::signal::{self, Signal};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/StatusNotifierItem/Menu";
/// The tray can come back soon, as when the desktop starts again.
const GRACE: Duration = Duration::from_secs(10);

/// Width, height and pixels in the order alpha, red, green and blue.
type Pixmap = (i32, i32, Vec<u8>);

struct Item {
    icons: Vec<Pixmap>,
}

/// Permission to take the keyboard, which comes right before the click.
static TOKEN: Mutex<Option<String>> = Mutex::new(None);

fn show() {
    let token = TOKEN.lock().unwrap_or_else(PoisonError::into_inner).take();
    signal::send(Signal::Show { tool: None, token });
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "tools-slint"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "Tools"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<Pixmap> {
        self.icons.clone()
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (&str, Vec<Pixmap>, &str, &str) {
        ("", Vec::new(), "Tools", "")
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    fn activate(&self, _x: i32, _y: i32) {
        show();
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        show();
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}
    fn provide_xdg_activation_token(&self, token: String) {
        *TOKEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(token);
    }

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> Result<()>;
}

struct Menu;

type Properties = HashMap<&'static str, Value<'static>>;
const ENTRIES: [(i32, &str); 4] = [(1, "Abrir"), (3, "Miniventana"), (4, "Panel fijo"), (2, "Salir")];
pub const MINI: i32 = 3;
pub const PANEL: i32 = 4;

pub static IS_MINI_ON: AtomicBool = AtomicBool::new(false);
pub static IS_PANEL_ON: AtomicBool = AtomicBool::new(false);
/// Changes with the menu.
static REVISION: AtomicU32 = AtomicU32::new(1);

/// Its mark is another one. Without an icon nobody listens.
pub async fn update_menu(bus: &Connection, entry: i32) {
    let revision = REVISION.fetch_add(1, Ordering::SeqCst) + 1;
    let Ok(emitter) = SignalEmitter::new(bus, MENU_PATH) else { return };
    let changed = vec![(entry, properties(entry))];
    let _ = Menu::items_properties_updated(&emitter, changed, Vec::new()).await;
    let _ = Menu::layout_updated(&emitter, revision, 0).await;
}

fn properties(id: i32) -> Properties {
    match ENTRIES.iter().find(|entry| entry.0 == id) {
        Some((_, label)) => {
            let mut properties = HashMap::from([("label", Value::from(*label)), ("enabled", true.into()), ("visible", true.into())]);
            if id == MINI || id == PANEL {
                let mark = if id == MINI { &IS_MINI_ON } else { &IS_PANEL_ON };
                properties.insert("toggle-type", "checkmark".into());
                properties.insert("toggle-state", i32::from(mark.load(Ordering::SeqCst)).into());
            }
            properties
        }
        None => HashMap::from([("children-display", Value::from("submenu"))]),
    }
}

fn click(id: i32, event: &str) {
    if event == "clicked" {
        match id {
            1 => show(),
            2 => signal::send(Signal::Quit),
            MINI => signal::send(Signal::ToggleMini),
            PANEL => signal::send(Signal::TogglePanel),
            _ => {}
        }
    }
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(&self, parent_id: i32, recursion_depth: i32, _property_names: Vec<String>) -> (u32, (i32, Properties, Vec<Value<'static>>)) {
        let children = if parent_id == 0 && recursion_depth != 0 {
            ENTRIES.iter().map(|&(id, _)| Value::from(Structure::from((id, properties(id), Vec::<Value>::new())))).collect()
        } else {
            Vec::new()
        };
        (REVISION.load(Ordering::SeqCst), (parent_id, properties(parent_id), children))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _property_names: Vec<String>) -> Vec<(i32, Properties)> {
        let known = [0, 1, 2, MINI, PANEL].into_iter().filter(|id| ids.is_empty() || ids.contains(id));
        known.map(|id| (id, properties(id))).collect()
    }

    fn get_property(&self, id: i32, name: &str) -> zbus::fdo::Result<Value<'static>> {
        properties(id).remove(name).ok_or_else(|| zbus::fdo::Error::InvalidArgs(name.into()))
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        click(id, event_id);
    }

    fn event_group(&self, events: Vec<(i32, String, Value<'_>, u32)>) -> Vec<i32> {
        events.iter().for_each(|(id, event, ..)| click(*id, event));
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(signal)]
    async fn items_properties_updated(emitter: &SignalEmitter<'_>, updated: Vec<(i32, Properties)>, removed: Vec<(i32, Vec<String>)>) -> Result<()>;
    #[zbus(signal)]
    async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> Result<()>;
}

fn icons() -> Vec<Pixmap> {
    let icon = |bytes| {
        let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.into_rgba8();
        let pixels = image.pixels().flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]]).collect();
        Some((image.width() as i32, image.height() as i32, pixels))
    };
    [icon(include_bytes!("../../../../assets/32x32.png")), icon(include_bytes!("../../../../assets/icon.png"))].into_iter().flatten().collect()
}

/// Whether something shows the icons, and who listens for them.
async fn host(bus: &Connection, dbus: &DBusProxy<'_>) -> Option<String> {
    let owner = dbus.get_name_owner(WATCHER.try_into().ok()?).await.ok()?;
    let reply = bus.call_method(Some(WATCHER), WATCHER_PATH, Some("org.freedesktop.DBus.Properties"), "Get", &(WATCHER, "IsStatusNotifierHostRegistered")).await;
    // Without an answer, the watcher is enough.
    let is_shown = reply.ok().and_then(|reply| reply.body().deserialize::<Value>().ok().and_then(|value| bool::try_from(value).ok())).unwrap_or(true);
    is_shown.then(|| owner.to_string())
}

/// GNOME has no tray while the screen is locked.
async fn is_locked(bus: &Connection) -> bool {
    for (name, path) in [("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"), ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver")] {
        if let Ok(reply) = bus.call_method(Some(name), path, Some(name), "GetActive", &()).await {
            return reply.body().deserialize().unwrap_or(false);
        }
    }
    false
}

pub async fn run(bus: Connection, stopped: Receiver<()>, patience: Duration) -> Result<()> {
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let server = bus.object_server();
    let work = async {
        server.at(ITEM_PATH, Item { icons: icons() }).await?;
        server.at(MENU_PATH, Menu).await?;
        bus.request_name(name.as_str()).await?;
        keep(&bus, &name, patience).await
    };
    let work = async {
        let result = work.await;
        signal::send(Signal::Tray(false));
        result
    };
    let result = work.or(async {
        let _ = stopped.recv().await;
        Ok(())
    });
    let result = result.await;
    // Its host removes the icon when the name goes away.
    let _ = bus.release_name(name.as_str()).await;
    let _ = server.remove::<Item, _>(ITEM_PATH).await;
    let _ = server.remove::<Menu, _>(MENU_PATH).await;
    result
}

/// Registers the icon each time that the desktop has a tray again.
async fn keep(bus: &Connection, name: &str, patience: Duration) -> Result<()> {
    let rule = |interface: &'static str| MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(interface);
    let dbus = DBusProxy::new(bus).await?;
    let owners = MessageStream::for_match_rule(rule("org.freedesktop.DBus")?.member("NameOwnerChanged")?.arg(0, WATCHER)?.build(), bus, None).await?;
    let hosts = MessageStream::for_match_rule(rule(WATCHER)?.path(WATCHER_PATH)?.build(), bus, None).await?;
    let unlocked = MessageStream::for_match_rule(MatchRule::builder().msg_type(zbus::message::Type::Signal).member("ActiveChanged")?.build(), bus, None).await?;
    let mut changes = owners.or(hosts).or(unlocked);
    // Who has the icon now.
    let mut registered: Option<String> = None;
    // How long to look for a tray before saying that there is none. None once it was said.
    let mut wait = Some(patience);
    loop {
        match host(bus, &dbus).await {
            Some(owner) if registered.as_ref() == Some(&owner) => {}
            Some(owner) => match bus.call_method(Some(WATCHER), WATCHER_PATH, Some(WATCHER), "RegisterStatusNotifierItem", &name).await {
                Err(error) if !is_timeout(&error) => {
                    eprintln!("tools-slint: tray: {error}");
                    registered = None;
                }
                // GNOME answers late while it starts, but it has taken note.
                _ => {
                    registered = Some(owner);
                    wait = Some(GRACE);
                    signal::send(Signal::Tray(true));
                }
            },
            None => registered = None,
        }
        let changed = async { changes.next().await.is_some() };
        let goes_on = match wait {
            Some(wait_time) if registered.is_none() => {
                let late = async {
                    Timer::after(wait_time).await;
                    if !is_locked(bus).await {
                        wait = None;
                        signal::send(Signal::Tray(false));
                    }
                    false
                };
                changed.or(late).await || changes.next().await.is_some()
            }
            _ => changed.await,
        };
        if !goes_on {
            return Ok(());
        }
    }
}

fn is_timeout(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::InputOutput(error) if error.kind() == std::io::ErrorKind::TimedOut)
}
