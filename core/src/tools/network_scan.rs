use std::net::Ipv4Addr;

use crate::error::Error;
use crate::net::address::Interface;
use crate::net::scan::{self, Device, Progress};
use crate::net::{Task, dns, wake};
use crate::ui::{Cell, Row, Tone, Ui};

use super::file_panel::count;
use super::net_panel::{self, Gate, REFRESH};

/// Lets the announcements of other devices come in while it exists.
struct Multicast(std::sync::Arc<dyn crate::env::Env>);

impl Drop for Multicast {
    fn drop(&mut self) {
        self.0.set_multicast(false);
    }
}

#[derive(Default)]
struct State {
    networks: Option<Vec<Interface>>,
    task: Option<Task<(Progress, Option<Error>)>>,
    gate: Gate,
}

fn start(ui: &Ui, network: Interface) -> Task<(Progress, Option<Error>)> {
    let env = ui.env.clone();
    Task::start("scan", Default::default(), move |handle| {
        env.set_multicast(true);
        let _multicast = Multicast(env.clone());
        let servers = [env.dns_servers(), dns::system_servers()].concat();
        let result = scan::search(&network, &servers, handle.stop(), &|change| handle.update(|state| change(&mut state.0)));
        handle.update(|state| state.1 = result.err());
    })
}

fn label(network: &Interface) -> String {
    format!("{} ({})", network.ip, network.name)
}

fn describe(ip: Ipv4Addr, device: &Device) -> Row {
    let name = if device.is_this { "Este equipo" } else { device.names.first().map_or("Sin nombre", String::as_str) };
    let skipped = usize::from(!device.is_this);
    let mut notes: Vec<String> = Vec::new();
    if device.is_router {
        notes.push("Router".into());
    }
    notes.extend(device.names.iter().skip(skipped).cloned());
    notes.extend(device.services.iter().cloned());
    let mac = device.mac.map(wake::format_mac).unwrap_or_default();
    let has_name = device.is_this || !device.names.is_empty();
    let named = Cell { extra: notes.join(" · "), bold: has_name, tone: if has_name { Tone::Normal } else { Tone::Muted }, ..Cell::new(name) };
    Row::from(vec![Cell { copy: true, ..Cell::mono(ip.to_string()) }.note(mac), named, Cell::new(device.time.map(net_panel::time).unwrap_or_default())])
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    if state.networks.is_none() || ui.clicked("start") {
        state.networks = Some(scan::networks());
    }
    let networks = state.networks.clone().unwrap_or_default();
    let network = networks.get(ui.choice("network").min(networks.len().saturating_sub(1))).cloned();
    let wants = ui.clicked("start") && network.is_some();
    if let Some(network) = network
        && state.gate.pass(ui, wants, true)
    {
        state.task = Some(start(ui, network));
    }
    if ui.clicked("cancel")
        && let Some(task) = &state.task
    {
        task.stop();
    }
    let is_busy = state.task.as_ref().is_some_and(|task| !task.is_done());

    ui.flow(|ui| {
        if networks.len() > 1 {
            let labels: Vec<String> = networks.iter().map(label).collect();
            ui.select("network", "Red", &labels.iter().map(String::as_str).collect::<Vec<_>>());
        }
        if is_busy {
            ui.button("cancel", "Detener", "close");
        } else {
            ui.button("start", "Buscar dispositivos", "search").main();
        }
    });
    if networks.is_empty() {
        ui.error(&Error::new("Este equipo no está en ninguna red local"), "");
    }
    state.gate.show(ui);
    if let Some(task) = &state.task {
        let (progress, error) = task.look(|state| state.clone());
        if is_busy {
            ui.progress(&format!("{}…", if progress.step.is_empty() { "Empezando" } else { progress.step }), -1.0);
            ui.refresh_after(REFRESH * 2);
        }
        if let Some(error) = &error {
            ui.error(error, "");
        } else {
            ui.status(&count(progress.devices.len(), "dispositivo", "dispositivos"));
            let rows = progress.devices.iter().map(|(ip, device)| describe(*ip, device)).collect();
            ui.table("devices", &["Dirección", "Nombre y servicios", "Tiempo"], &[1.6, 2.2, 0.8], rows);
        }
    }
    ui.note("Pregunta una vez a cada dirección de tu red local, como mucho a 254. Úsalo solo en redes tuyas o donde tengas permiso. Los móviles dormidos pueden no aparecer.");
    net_panel::firewall_note(ui);
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use crate::ui::Driver;

    #[test]
    fn asks_nobody_until_the_button() {
        let tool = Driver::new(show);
        assert!(tool.view.find("devices").is_none() && tool.view.refresh.is_none());
    }

    #[test]
    fn describes_a_device() {
        let ip = Ipv4Addr::new(10, 0, 0, 5);
        let device = Device { names: vec!["Sala".into(), "tv.local".into()], services: vec!["Google Cast".into()], mac: Some([2, 0, 0, 0, 0, 1]), is_router: true, ..Device::default() };
        let row = describe(ip, &device);
        assert_eq!([&row.cells[0].text, &row.cells[0].note, &row.cells[1].text, &row.cells[1].extra], ["10.0.0.5", "02:00:00:00:00:01", "Sala", "Router · tv.local · Google Cast"]);
        assert_eq!(describe(ip, &Device::default()).cells[1].text, "Sin nombre");
        assert_eq!(label(&Interface { name: "eth0".into(), ip: IpAddr::V4(ip), prefix: 24 }), "10.0.0.5 (eth0)");
    }
}
