use std::net::Ipv4Addr;

use crate::error::Error;
use crate::js;
use crate::net::wake::{self, Device, Mac};
use crate::ui::{Cell, Row, Ui};

use super::net_panel::Gate;

const SETTING: &str = "wake-devices";
const PORT: u16 = 9;

#[derive(Default)]
struct State {
    result: Option<Result<String, Error>>,
    gate: Gate,
}

/// What is needed to send, from what was typed.
fn read(name: &str, mac: &str, broadcast: &str, port: &str) -> Result<(Mac, Option<Ipv4Addr>, Device), Error> {
    let mac = wake::parse_mac(mac)?;
    let broadcast = broadcast.trim();
    let to = if broadcast.is_empty() { None } else { Some(broadcast.parse().map_err(|_| Error::new("La dirección de difusión es una IPv4, como 192.168.1.255"))?) };
    let port = if js::is_blank(port) { Some(PORT) } else { port.trim().parse().ok().filter(|&port| port > 0) };
    let port = port.ok_or_else(|| Error::new("El puerto va del 1 al 65535. El usual es el 9"))?;
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    Ok((mac, to, Device { name, mac: wake::format_mac(mac), broadcast: broadcast.into(), port }))
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    let mut devices = wake::read_devices(ui.env.setting(SETTING).as_deref());
    let save = |ui: &Ui, devices: &[Device]| ui.env.set_setting(SETTING, &serde_json::to_string(devices).unwrap_or_default());
    let at = |prefix: &str| ui.clicked_with(prefix).and_then(|at| at.parse::<usize>().ok());
    let mut wants = ui.clicked("send") || ui.clicked("mac:enter");
    if let Some(at) = at("forget:").filter(|&at| at < devices.len()) {
        devices.remove(at);
        save(ui, &devices);
    } else if ui.clicked("forget-all") {
        devices.clear();
        save(ui, &devices);
    } else if let Some(device) = at("wake:").and_then(|at| devices.get(at)).cloned() {
        ui.set_text("name", &device.name);
        ui.set_text("mac", &device.mac);
        ui.set_text("broadcast", &device.broadcast);
        ui.set_text("port", &device.port.to_string());
        wants = true;
    }
    ui.default_text("port", &PORT.to_string());
    let input = read(&ui.text("name"), &ui.text("mac"), &ui.text("broadcast"), &ui.text("port"));
    if wants {
        state.result = input.as_ref().err().map(|error| Err(error.clone()));
    }
    if let Ok((mac, to, device)) = input
        && state.gate.pass(ui, wants, true)
    {
        let port = device.port;
        state.result = Some(wake::send(mac, to, port).map(|sent| {
            let who = if device.name.is_empty() { &device.mac } else { &device.name };
            format!("Señal enviada a {who} por {}", sent.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(", "))
        }));
        if matches!(state.result, Some(Ok(_))) {
            wake::remember(&mut devices, device);
            save(ui, &devices);
        }
    }

    ui.flow(|ui| {
        ui.input("mac", "Dirección MAC", 200).placeholder("00:1A:2B:3C:4D:5E");
        ui.input("name", "Nombre (opcional)", 180).placeholder("PC del estudio");
    });
    if ui.details("more", "Red y puerto") {
        ui.flow(|ui| {
            ui.input("broadcast", "Dirección de difusión", 170).placeholder("La de tu red");
            ui.input("port", "Puerto", 80);
        });
        ui.note("Sin dirección, la señal va a todas las redes locales de este equipo.");
    }
    ui.flow(|ui| {
        let is_empty = js::is_blank(&ui.text("mac"));
        ui.button("send", "Encender", "").disabled(is_empty).main();
    });
    state.gate.show(ui);
    match &state.result {
        Some(Ok(text)) => ui.success(text),
        Some(Err(error)) => {
            ui.error(error, "");
        }
        None => {}
    }
    if !devices.is_empty() {
        ui.heading("Equipos recordados");
        let row = |(at, device): (usize, &Device)| {
            let name = if device.name.is_empty() { &device.mac } else { &device.name };
            let mut note = if device.name.is_empty() { String::new() } else { device.mac.clone() };
            if !device.broadcast.is_empty() {
                note = [note, device.broadcast.clone()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
            }
            Row::from(vec![
                Cell::new(name).note(note),
                Cell { button: format!("wake:{at}"), ..Cell::new("Encender") },
                Cell { button: format!("forget:{at}"), ..Cell::new(format!("Olvidar {name}")).note("close") },
            ])
        };
        ui.table("devices", &[], &[1.0, 96.0, 0.0], devices.iter().enumerate().map(row).collect());
        ui.flow(|ui| {
            ui.button("forget-all", "Olvidar todos", "close");
        });
    }
    ui.note("El equipo debe estar en esta red, preferiblemente por cable, y tener Wake-on-LAN activado en su BIOS y en su sistema. No hay respuesta: solo se sabe si se enciende.");
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::ui::{Event, Ui};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Memory(Mutex<HashMap<String, String>>);

    impl Env for Memory {
        fn setting(&self, key: &str) -> Option<String> {
            self.0.lock().unwrap().get(key).cloned()
        }

        fn set_setting(&self, key: &str, value: &str) {
            self.0.lock().unwrap().insert(key.into(), value.into());
        }
    }

    #[test]
    fn remembers_and_forgets() {
        let env = Arc::new(Memory::default());
        let mut ui = Ui::new(env.clone());
        for (id, text) in [("mac", "02-00-00-00-00-01"), ("name", "Estudio"), ("broadcast", "127.0.0.1")] {
            ui.run(show, id, Event::Text(text.into()));
        }
        let view = ui.run(show, "send", Event::Click);
        assert_eq!(&*view.find("success").unwrap().text, "Señal enviada a Estudio por 127.0.0.1");
        assert_eq!(view.find("devices").unwrap().rows[0].cells[0].note, "02:00:00:00:00:01 · 127.0.0.1");
        // Another run of the application.
        let mut ui = Ui::new(env.clone());
        let view = ui.run(show, "wake:0", Event::Click);
        assert!(view.find("success").is_some() && &*view.find("mac").unwrap().text == "02:00:00:00:00:01");
        let view = ui.run(show, "forget:0", Event::Click);
        assert!(view.find("devices").is_none());
        assert_eq!(env.setting(SETTING).as_deref(), Some("[]"));
    }

    #[test]
    fn says_what_is_wrong() {
        let wrong = |mac: &str, broadcast: &str, port: &str| read("", mac, broadcast, port).unwrap_err().message;
        assert!(wrong("x", "", "").contains("MAC"));
        assert!(wrong("020000000001", "a", "").contains("difusión"));
        assert!(wrong("020000000001", "", "70000").contains("puerto"));
        assert_eq!(read("", "020000000001", " ", "").unwrap().2.port, 9);
    }
}
