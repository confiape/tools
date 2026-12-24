use std::net::IpAddr;
use std::time::Duration;

use crate::error::Error;
use crate::js;
use crate::net::ping::{HAS_TRACE, MAX_JUMPS, Pinger, Reply, Totals};
use crate::net::{Handle, Task, address};
use crate::ui::{Cell, Row, Tone, Ui};

use super::net_panel::{self, Gate, REFRESH};

const TIMEOUT: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_secs(1);
/// The last option goes on until the user stops it.
const TIMES: [(&str, u32); 3] = [("4", 4), ("20", 20), ("Sin parar", u32::MAX)];
/// Lines that are kept on the screen.
const SHOWN: usize = 50;
/// Routers in a row that say nothing. After them, there is usually no answer at all.
const MAX_SILENT: usize = 6;

#[derive(Clone, Default)]
struct Found {
    ip: Option<IpAddr>,
    /// Number of the ping, or of jumps, and what came.
    replies: Vec<(u32, Reply)>,
    totals: Totals,
    error: Option<Error>,
    /// Why a trace ended before getting there.
    end: &'static str,
}

fn start(host: String, times: Option<u32>) -> Task<Found> {
    Task::start("ping", Found::default(), move |handle| {
        if let Err(error) = run(handle, &host, times) {
            handle.update(|found| found.error = Some(error));
        }
    })
}

fn run(handle: &Handle<Found>, host: &str, times: Option<u32>) -> Result<(), Error> {
    let addresses = address::resolve(host, 0, handle.stop())?;
    let ip = addresses.iter().find(|address| address.is_ipv4()).unwrap_or(&addresses[0]).ip();
    handle.update(|found| found.ip = Some(ip));
    let explain = |error: std::io::Error| Error::new(address::explain(&error));
    let mut pinger = Pinger::new(ip).map_err(explain)?;
    match times {
        Some(times) => {
            for number in 1..=times {
                let reply = pinger.ping(None, TIMEOUT, handle.stop()).map_err(explain)?;
                if handle.stop().is_set() {
                    break;
                }
                handle.update(|found| {
                    found.totals.add(&reply);
                    found.replies.push((number, reply));
                    if found.replies.len() > SHOWN {
                        found.replies.remove(0);
                    }
                });
                if number == times || !handle.stop().sleep(PAUSE) {
                    break;
                }
            }
        }
        None => trace(handle, &mut pinger).map_err(explain)?,
    }
    Ok(())
}

fn trace(handle: &Handle<Found>, pinger: &mut Pinger) -> std::io::Result<()> {
    let mut silent = 0;
    for jumps in 1..=MAX_JUMPS {
        let mut reply = Reply::Silent;
        // Routers limit how many they answer, so silence is asked twice.
        for _ in 0..2 {
            reply = pinger.ping(Some(jumps), TIMEOUT / 2, handle.stop())?;
            if handle.stop().is_set() {
                return Ok(());
            }
            if reply != Reply::Silent {
                break;
            }
        }
        silent = if reply == Reply::Silent { silent + 1 } else { 0 };
        let is_end = matches!(reply, Reply::Echo { .. } | Reply::Unreachable { .. });
        handle.update(|found| found.replies.push((u32::from(jumps), reply)));
        if is_end {
            return Ok(());
        }
        if silent == MAX_SILENT {
            handle.update(|found| found.end = "Desde ahí nadie más responde. El destino puede estar funcionando y no contestar a esto.");
            return Ok(());
        }
    }
    handle.update(|found| found.end = "No se llegó al destino en 30 saltos.");
    Ok(())
}

#[derive(Default)]
struct State {
    task: Option<Task<Found>>,
    host: String,
    is_trace: bool,
    error: Option<Error>,
    gate: Gate,
}

fn describe(reply: &Reply, target: Option<IpAddr>) -> [Cell; 2] {
    let address = |ip: Option<IpAddr>| ip.or(target).map(|ip| ip.to_string()).unwrap_or_default();
    match reply {
        Reply::Echo { time, .. } => [Cell::mono(address(None)), Cell::new(net_panel::time(*time))],
        Reply::Expired { from, time } => [Cell::mono(address(Some(*from))), Cell::new(net_panel::time(*time))],
        Reply::Unreachable { from: Some(from) } => [Cell::mono(address(Some(*from))), Cell::new("Dice que no hay camino").tone(Tone::Danger)],
        Reply::Unreachable { from: None } => [Cell::new(""), Cell::new("No se puede llegar").tone(Tone::Danger)],
        Reply::Silent => [Cell::new(""), Cell::new("Sin respuesta").tone(Tone::Warning)],
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    let is_trace = HAS_TRACE && ui.choice("mode") == 1;
    let wants = ui.clicked("start") || ui.clicked("host:enter");
    if wants || ui.changed("mode") {
        state.task = None;
        state.error = None;
    }
    let text = ui.text("host");
    // A pasted address of a page works too.
    let text = text.split_once("://").map_or(&*text, |(_, rest)| rest.split(['/', ':', '?', '#']).next().unwrap_or_default());
    match address::parse_host(text) {
        Err(error) if wants => state.error = Some(error),
        Err(_) => {}
        Ok(host) => {
            if state.gate.pass(ui, wants, net_panel::is_local(&host)) {
                state.host.clone_from(&host);
                state.is_trace = is_trace;
                state.task = Some(start(host, (!is_trace).then(|| TIMES[ui.choice("times").min(2)].1)));
            }
        }
    }
    if ui.clicked("cancel")
        && let Some(task) = &state.task
    {
        task.stop();
    }
    let is_busy = state.task.as_ref().is_some_and(|task| !task.is_done());

    ui.query("host", "Equipo").placeholder("example.com o 192.168.1.1");
    ui.flow(|ui| {
        if HAS_TRACE {
            ui.segmented("mode", "Qué hacer", &["Ping", "Traceroute"]);
        }
        if !is_trace {
            ui.labelled("times", "Veces", &TIMES.map(|(name, _)| name));
        }
        if is_busy {
            ui.button("cancel", "Detener", "close");
        } else {
            let is_empty = js::is_blank(&ui.text("host"));
            ui.button("start", if is_trace { "Ver el camino" } else { "Hacer ping" }, "").disabled(is_empty).main();
        }
    });
    if let Some(error) = &state.error {
        ui.error(error, "");
    }
    state.gate.show(ui);
    if let Some(task) = &state.task {
        let found = task.look(|found| found.clone());
        show_found(ui, &state, &found, is_busy);
        if is_busy {
            ui.refresh_after(REFRESH);
        }
    }
    if !HAS_TRACE {
        ui.note("Traceroute solo está en Linux y Windows.");
    }
    ui.keep(state);
}

fn show_found(ui: &mut Ui, state: &State, found: &Found, is_busy: bool) {
    if let Some(ip) = found.ip.filter(|ip| ip.to_string() != state.host) {
        ui.note(&format!("{} es {ip}", state.host));
    }
    if !state.is_trace && found.totals.sent > 0 {
        let totals = &found.totals;
        let answered = format!("{} de {} respondidos, {} % perdidos", totals.times.len(), totals.sent, totals.lost());
        let range = totals.range().map(|[least, average, most]| format!(" · mínimo {}, promedio {}, máximo {}", net_panel::time(least), net_panel::time(average), net_panel::time(most)));
        ui.status(&(answered + &range.unwrap_or_default()));
    }
    let row = |(number, reply): &(u32, Reply)| {
        let [from, result] = describe(reply, found.ip);
        Row::from(vec![Cell::new(number.to_string()), from, result])
    };
    if !found.replies.is_empty() {
        let header = if state.is_trace { ["Salto", "Quién", "Tiempo"] } else { ["N.º", "Quién", "Tiempo"] };
        // The last ping first, and the way in its order.
        let rows = if state.is_trace { found.replies.iter().map(row).collect() } else { found.replies.iter().rev().map(row).collect() };
        ui.table("replies", &header, &[0.6, 2.4, 1.6], rows);
    }
    if is_busy && state.is_trace {
        ui.progress("Siguiendo el camino…", -1.0);
    }
    if let Some(error) = &found.error {
        ui.error(error, "");
    }
    ui.note(found.end);
    if !is_busy && !state.is_trace && found.totals.sent > 0 && found.totals.times.is_empty() {
        ui.note("Algunos equipos y firewalls no responden al ping aunque estén funcionando.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Driver, Event};

    fn settle(tool: &mut Driver) {
        for _ in 0..200 {
            if tool.view.refresh.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
            tool.send("", Event::Tick);
        }
        panic!("it does not end");
    }

    #[test]
    fn pings_and_traces_this_device() {
        let mut tool = Driver::new(show);
        tool.type_in("host", "http://localhost:3000/a").click("start");
        settle(&mut tool);
        assert_eq!(tool.view.find("replies").unwrap().rows.len(), 4);
        assert!(tool.view.find("status").unwrap().text.starts_with("4 de 4 respondidos, 0 % perdidos · mínimo"));
        tool.choose("mode", 1).click("start");
        settle(&mut tool);
        let rows = &tool.view.find("replies").unwrap().rows;
        assert_eq!((rows.len(), &*rows[0].cells[1].text), (1, "127.0.0.1"));
    }

    #[test]
    fn an_endless_one_can_be_stopped() {
        let mut tool = Driver::new(show);
        tool.type_in("host", "127.0.0.1").choose("times", 2).click("start");
        std::thread::sleep(Duration::from_millis(100));
        tool.send("", Event::Tick).click("cancel");
        settle(&mut tool);
        assert_eq!(tool.view.find("replies").unwrap().rows.len(), 1);
        assert!(tool.view.find("start").is_some());
    }
}
