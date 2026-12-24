use std::net::IpAddr;
use std::time::Duration;

use crate::Result;
use crate::error::Error;
use crate::js;
use crate::net::ports::{self, State as Port};
use crate::net::{Task, address};
use crate::ui::{Cell, Row, Tone, Ui};

use super::net_panel::{self, Gate, REFRESH};

const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Default)]
struct Found {
    ip: Option<IpAddr>,
    ports: Vec<(u16, Option<Port>)>,
    error: Option<Error>,
}

#[derive(Default)]
struct State {
    task: Option<Task<Found>>,
    host: String,
    error: Option<Error>,
    gate: Gate,
}

/// The host can have the port with it: "example.com:443".
fn read(host: &str, list: &str) -> Result<(String, Vec<u16>)> {
    let (host, port) = address::split_port(host)?;
    let list = if js::is_blank(list) { port.map(|port| port.to_string()).unwrap_or_default() } else { list.to_owned() };
    Ok((host, ports::parse(&list)?))
}

fn start(host: String, list: Vec<u16>) -> Task<Found> {
    Task::start("ports", Found { ports: list.iter().map(|&port| (port, None)).collect(), ..Found::default() }, move |handle| {
        let addresses = match address::resolve(&host, 0, handle.stop()) {
            Ok(addresses) => addresses,
            Err(error) => return handle.update(|found| found.error = Some(error)),
        };
        let ip = addresses.iter().find(|address| address.is_ipv4()).unwrap_or(&addresses[0]).ip();
        handle.update(|found| found.ip = Some(ip));
        ports::check_all(ip, &list, TIMEOUT, handle.stop(), &|port, result| {
            handle.update(|found| {
                if let Some(entry) = found.ports.iter_mut().find(|entry| entry.0 == port) {
                    entry.1 = Some(result.clone());
                }
            });
        });
    })
}

fn describe(state: &Option<Port>, is_done: bool) -> Cell {
    match state {
        None if is_done => Cell::new("Sin probar").tone(Tone::Muted),
        None => Cell::new("Probando…").tone(Tone::Muted),
        Some(Port::Open(time)) => Cell::bold("Abierto").tone(Tone::Accent).note(net_panel::time(*time)),
        Some(Port::Closed(time)) => Cell::new("Cerrado").tone(Tone::Danger).note(net_panel::time(*time)),
        Some(Port::Silent) => Cell::new("Sin respuesta").tone(Tone::Warning),
        Some(Port::Failed(reason)) => Cell::new("Error").tone(Tone::Danger).note(reason),
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    ui.default_text("ports", "80, 443");
    let wants = ui.clicked("check") || ui.clicked("host:enter") || ui.clicked("ports:enter");
    if wants {
        state.task = None;
        state.error = None;
    }
    match read(&ui.text("host"), &ui.text("ports")) {
        Err(error) if wants => state.error = Some(error),
        Err(_) => {}
        Ok((host, list)) => {
            if state.gate.pass(ui, wants, net_panel::is_local(&host)) {
                state.host.clone_from(&host);
                state.task = Some(start(host, list));
            }
        }
    }
    let is_busy = state.task.as_ref().is_some_and(|task| !task.is_done());
    if ui.clicked("cancel")
        && let Some(task) = &state.task
    {
        task.stop();
    }

    ui.query("host", "Equipo").placeholder("example.com o 192.168.1.1");
    ui.flow(|ui| {
        ui.input("ports", "Puertos", 240).placeholder("22, 80, 8000-8010");
        if is_busy {
            ui.button("cancel", "Cancelar", "close");
        } else {
            let is_empty = js::is_blank(&ui.text("host"));
            ui.button("check", "Probar", "search").disabled(is_empty).main();
        }
    });
    if let Some(error) = &state.error {
        ui.error(error, "");
    }
    state.gate.show(ui);
    if let Some(task) = &state.task {
        let found = task.look(|found| found.clone());
        if let Some(error) = &found.error {
            ui.error(error, "");
        } else {
            if let Some(ip) = found.ip.filter(|ip| ip.to_string() != state.host) {
                ui.note(&format!("{} es {ip}", state.host));
            }
            let is_done = task.is_done();
            let row = |(port, result): &(u16, Option<Port>)| Row::from(vec![Cell::mono(port.to_string()).note(ports::service(*port)), describe(result, is_done)]);
            ui.table("results", &["Puerto", "Resultado"], &[1.0, 1.4], found.ports.iter().map(row).collect());
            if found.ports.iter().any(|(_, result)| *result == Some(Port::Silent)) {
                ui.note("«Sin respuesta» suele ser un firewall que descarta la conexión, o un equipo apagado.");
            }
        }
        if is_busy {
            ui.refresh_after(REFRESH);
        }
    }
    ui.note(&format!("Solo TCP, hasta {} puertos cada vez.", ports::MAX));
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::file_panel::tests::settle;
    use crate::ui::Driver;
    use std::net::TcpListener;

    #[test]
    fn shows_each_port() {
        let open = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let port = open.local_addr().unwrap().port();
        let mut tool = Driver::new(show);
        tool.type_in("host", "localhost").type_in("ports", &format!("{port}, {closed}")).click("check");
        settle(&mut tool);
        let rows = &tool.view.find("results").unwrap().rows;
        assert_eq!(rows.iter().map(|row| (&*row.cells[0].text, &*row.cells[1].text)).collect::<Vec<_>>(), [(&*port.to_string(), "Abierto"), (&*closed.to_string(), "Cerrado")]);
        assert_eq!(read("a.com:81", " ").unwrap(), ("a.com".into(), vec![81]));
    }

    #[test]
    fn says_what_is_wrong() {
        let mut tool = Driver::new(show);
        tool.type_in("host", "localhost").type_in("ports", "1-60000").click("check");
        assert!(tool.error().unwrap().contains("demasiados"));
        tool.type_in("ports", "80").type_in("host", "no-existe.invalid").click("check");
        settle(&mut tool);
        assert!(tool.error().unwrap().contains("No se encontró"));
    }
}
