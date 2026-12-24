//! The global shortcut on Wayland, where only the system can listen to the
//! keyboard: org.freedesktop.portal.GlobalShortcuts.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use async_channel::Receiver;
use async_io::Timer;
use futures_lite::{FutureExt, StreamExt};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, Message, MessageStream, Result, message::Type};

use crate::platform::signal::{self, Shortcut, Signal};

const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const ID: &str = "open";
/// Name of packaging/tools-slint.desktop, which tells the system who asks.
const APPLICATION: &str = "tools-slint";

type Options<'a> = HashMap<&'a str, Value<'a>>;
type Shortcuts = Vec<(String, HashMap<String, OwnedValue>)>;

const UNSUPPORTED: &str = "Este escritorio no ofrece atajos globales.";
const NO_KEYS: &str = "El sistema no asignó ninguna tecla. Puedes ponerla en su configuración de atajos de teclado o de aplicaciones.";

fn report(shortcut: Shortcut) {
    signal::send(Signal::Shortcut(shortcut));
}

pub async fn run(bus: Connection, stopped: Receiver<()>) -> Result<()> {
    let work = async {
        loop {
            // Ends when the portal does, as after an update.
            if let Err(error) = listen(&bus).await {
                eprintln!("tools-slint: shortcut: {error}");
                report(Shortcut::Failed(UNSUPPORTED.into()));
                return Ok(());
            }
            Timer::after(Duration::from_secs(2)).await;
        }
    };
    let stop = async {
        let _ = stopped.recv().await;
        Ok(())
    };
    work.or(stop).await
}

/// Ends the permission when the shortcut is turned off.
struct Session<'a> {
    bus: &'a Connection,
    path: OwnedObjectPath,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let message = Message::method_call(self.path.as_ref(), "Close").and_then(|call| call.destination(NAME)?.interface("org.freedesktop.portal.Session")?.build(&()));
        if let Ok(message) = message {
            let bus = self.bus.clone();
            let sent = async move {
                let _ = bus.send(&message).await;
            };
            async_io::block_on(sent);
        }
    }
}

fn token() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("tools{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Calls a method that answers later, with a signal.
async fn request(bus: &Connection, method: &str, arguments: impl FnOnce(&str) -> Result<Message>) -> Result<(u32, HashMap<String, OwnedValue>)> {
    let token = token();
    let sender = bus.unique_name().map(|name| name.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let rule = MatchRule::builder().msg_type(Type::Signal).interface("org.freedesktop.portal.Request")?.member("Response")?.path(format!("{PATH}/request/{sender}/{token}"))?.build();
    let mut answers = MessageStream::for_match_rule(rule, bus, None).await?;
    let call = arguments(&token)?;
    let mut replies = MessageStream::from(bus);
    bus.send(&call).await?;
    let serial = call.primary_header().serial_num();
    let accepted = async {
        while let Some(reply) = replies.next().await {
            let reply = reply?;
            let header = reply.header();
            if header.reply_serial() == Some(serial) {
                return if header.message_type() == Type::Error { Err(zbus::Error::Failure(format!("{method}: {}", reply.body().deserialize::<String>().unwrap_or_default()))) } else { Ok(()) };
            }
        }
        Err(zbus::Error::InvalidReply)
    };
    let late = async {
        Timer::after(Duration::from_secs(25)).await;
        Err(zbus::Error::Failure(format!("{method}: no answer")))
    };
    accepted.or(late).await?;
    // The user can take any time.
    let answer = answers.next().await.ok_or(zbus::Error::InvalidReply)??;
    answer.body().deserialize()
}

fn describe(shortcuts: Shortcuts) -> Shortcut {
    let ours = shortcuts.into_iter().find(|(id, _)| id == ID);
    let keys = ours.and_then(|(_, properties)| properties.get("trigger_description").and_then(|keys| <&str>::try_from(keys).ok().map(str::to_owned)));
    match keys.filter(|keys| !keys.trim().is_empty()) {
        Some(keys) => Shortcut::Ready(readable(&keys)),
        None => Shortcut::Failed(NO_KEYS.into()),
    }
}

/// GNOME writes "Press <Shift><Control>space", and others "Ctrl+Shift+Space".
fn readable(keys: &str) -> String {
    let Some(start) = keys.find('<') else { return keys.to_owned() };
    let names = keys[start..].split(['<', '>', '+']).map(str::trim).filter(|name| !name.is_empty());
    let name = |name: &str| match name.to_ascii_lowercase().as_str() {
        "control" | "ctrl" | "primary" => "Ctrl".to_owned(),
        "shift" => "Mayús".into(),
        "space" => "Espacio".into(),
        _ => name.to_owned(),
    };
    let mut names: Vec<String> = names.map(name).collect();
    // As they are usually written.
    if let Some(at) = names.iter().position(|name| name == "Ctrl") {
        names[..=at].rotate_right(1);
    }
    names.join("+")
}

async fn listen(bus: &Connection) -> Result<()> {
    // Without a sandbox, the system does not know who asks. It can only be said once, so
    // it fails the next times, and also when the application is not installed.
    let _ = bus.call_method(Some(NAME), PATH, Some("org.freedesktop.host.portal.Registry"), "Register", &(APPLICATION, Options::new())).await;
    let call = |method: &'static str| Message::method_call(PATH, method).and_then(|call| call.destination(NAME)?.interface(SHORTCUTS));
    report(Shortcut::Waiting);

    let session_token = token();
    let (code, results) = request(bus, "CreateSession", |token| {
        call("CreateSession")?.build(&(Options::from([("handle_token", token.into()), ("session_handle_token", session_token.as_str().into())]),))
    })
    .await?;
    let path = results.get("session_handle").and_then(|path| <&str>::try_from(path).ok().and_then(|path| ObjectPath::try_from(path.to_owned()).ok()).or_else(|| <&ObjectPath>::try_from(path).ok().map(|path| path.to_owned())));
    let (0, Some(path)) = (code, path) else { return Err(zbus::Error::Failure(format!("CreateSession: {code}"))) };
    let session = Session { bus, path: path.into() };

    let rule = |interface: &'static str| MatchRule::builder().msg_type(Type::Signal).interface(interface);
    let signals = MessageStream::for_match_rule(rule(SHORTCUTS)?.path(PATH)?.build(), bus, None).await?;
    let closed = MessageStream::for_match_rule(rule("org.freedesktop.portal.Session")?.path(session.path.as_ref())?.build(), bus, None).await?;
    let gone = MessageStream::for_match_rule(rule("org.freedesktop.DBus")?.member("NameOwnerChanged")?.arg(0, NAME)?.build(), bus, None).await?;

    let description = Options::from([("description", "Abrir Tools y buscar".into()), ("preferred_trigger", "CTRL+SHIFT+space".into())]);
    let (code, mut results) = request(bus, "BindShortcuts", |token| {
        call("BindShortcuts")?.build(&(session.path.as_ref(), vec![(ID, description)], "", Options::from([("handle_token", token.into())])))
    })
    .await?;
    if code != 0 {
        let reason = if code == 1 { "No diste permiso para el atajo. Desactívalo y vuelve a activarlo para que el sistema pregunte otra vez." } else { "El sistema no aceptó el atajo. Necesita que Tools esté instalada con su paquete." };
        report(Shortcut::Failed(reason.into()));
        // Nothing to listen to.
        return std::future::pending().await;
    }
    let bound = results.remove("shortcuts").and_then(|shortcuts| Shortcuts::try_from(shortcuts).ok()).unwrap_or_default();
    report(describe(bound));

    let mut events = signals.or(closed).or(gone);
    while let Some(event) = events.next().await {
        let event = event?;
        let header = event.header();
        let body = event.body();
        match header.member().map(|member| member.as_str()) {
            Some("Activated") => {
                let (from, id, _time, mut options): (OwnedObjectPath, String, u64, HashMap<String, OwnedValue>) = body.deserialize()?;
                if from == session.path && id == ID {
                    let token = options.remove("activation_token").and_then(|token| String::try_from(token).ok());
                    signal::send(Signal::Search { token });
                }
            }
            Some("ShortcutsChanged") => {
                let (from, shortcuts): (OwnedObjectPath, Shortcuts) = body.deserialize()?;
                if from == session.path {
                    report(describe(shortcuts));
                }
            }
            Some("Closed" | "NameOwnerChanged") => return Ok(()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn writes_the_keys_for_people() {
        assert_eq!(readable("Press <Shift><Control>space"), "Ctrl+Mayús+Espacio");
        assert_eq!(readable("Ctrl+Shift+Space"), "Ctrl+Shift+Space");
        assert_eq!(readable("Presione <Super>F1"), "Super+F1");
    }
}
