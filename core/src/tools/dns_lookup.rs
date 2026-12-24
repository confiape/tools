use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use crate::Result;
use crate::error::Error;
use crate::js;
use crate::net::dns::{self, Kind, Record};
use crate::net::{Stop, Task, address, in_parallel};
use crate::ui::{Cell, Row, Ui};

use super::net_panel::{self, Gate, REFRESH};

const TIMEOUT: Duration = Duration::from_secs(3);
/// What a domain usually has. PTR is for addresses.
const USUAL: [Kind; 7] = [Kind::A, Kind::Aaaa, Kind::Cname, Kind::Mx, Kind::Txt, Kind::Ns, Kind::Soa];
const KINDS: [&str; 9] = ["Todos", "A", "AAAA", "CNAME", "MX", "TXT", "NS", "SOA", "PTR"];
const SERVERS: [(&str, Option<IpAddr>); 5] = [
    ("Del sistema", None),
    ("Cloudflare (1.1.1.1)", Some(IpAddr::V4(std::net::Ipv4Addr::new(1, 1, 1, 1)))),
    ("Google (8.8.8.8)", Some(IpAddr::V4(std::net::Ipv4Addr::new(8, 8, 8, 8)))),
    ("Quad9 (9.9.9.9)", Some(IpAddr::V4(std::net::Ipv4Addr::new(9, 9, 9, 9)))),
    ("Otro", None),
];
const OTHER: usize = 4;

#[derive(Clone, Default)]
struct Found {
    records: Vec<Record>,
    /// Why some questions have no answer, once each.
    problems: Vec<String>,
    is_missing: bool,
    is_cut: bool,
    server: Option<IpAddr>,
    time: Duration,
}

/// Meaning of the code of an answer.
fn explain(code: u8) -> String {
    match code {
        1 => "El servidor no entendió la pregunta".into(),
        2 => "El servidor no pudo averiguarlo. El dominio puede estar mal configurado".into(),
        5 => "El servidor se negó a responder".into(),
        code => format!("El servidor respondió con el error {code}"),
    }
}

/// Applies a change to what is known.
type Update<'a> = dyn Fn(&dyn Fn(&mut Found)) + Sync + 'a;

/// Asks each kind to the first server that answers.
fn look_up(servers: &[SocketAddr], name: &str, kinds: &[Kind], stop: &Stop, update: &Update) {
    let start = Instant::now();
    in_parallel(kinds, kinds.len(), stop, |&kind| {
        let mut last = Error::new("No hay ningún servidor DNS configurado");
        for &server in servers {
            match dns::ask(server, name, kind, TIMEOUT, stop) {
                Ok(answer) => {
                    return update(&|found| {
                        found.server = Some(server.ip());
                        found.time = start.elapsed();
                        found.is_cut |= answer.is_cut;
                        match answer.code {
                            0 => {}
                            3 => found.is_missing = true,
                            code => add(&mut found.problems, explain(code)),
                        }
                        for record in &answer.records {
                            if !found.records.contains(record) {
                                found.records.push(record.clone());
                            }
                        }
                        found.records.sort_by_key(|record| Kind::ALL.iter().position(|kind| *kind == record.kind));
                    });
                }
                Err(error) => last = error,
            }
        }
        update(&|found| add(&mut found.problems, last.message.clone()));
    });
}

fn add(problems: &mut Vec<String>, problem: String) {
    if !problems.contains(&problem) {
        problems.push(problem);
    }
}

struct Question {
    name: String,
    kinds: Vec<Kind>,
    /// None is the system.
    server: Option<SocketAddr>,
}

fn read(text: &str, kind: usize, server: usize, other: &str) -> Result<Question> {
    // A pasted address of a page works too.
    let text = text.trim();
    let text = text.split_once("://").map_or(text, |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    let host = address::parse_host(text)?;
    let ip = host.parse::<IpAddr>().ok();
    let kinds = match (ip, kind) {
        (Some(_), 0 | 8) => vec![Kind::Ptr],
        (Some(_), _) => return Err(Error::new("De una dirección IP solo se puede preguntar su nombre (PTR)")),
        (None, 0) => USUAL.to_vec(),
        (None, kind) => Kind::ALL.into_iter().filter(|known| known.name() == KINDS[kind]).collect(),
    };
    let server = match SERVERS[server.min(OTHER)] {
        _ if server == OTHER => {
            let (host, port) = address::split_port(other)?;
            let ip: IpAddr = host.parse().map_err(|_| Error::new("El servidor DNS se escribe con su dirección IP, como 1.1.1.1"))?;
            Some(SocketAddr::new(ip, port.unwrap_or(53)))
        }
        (_, ip) => ip.map(|ip| SocketAddr::new(ip, 53)),
    };
    Ok(Question { name: ip.map_or(host, dns::reverse_name), kinds, server })
}

#[derive(Default)]
struct State {
    task: Option<Task<Found>>,
    name: String,
    error: Option<Error>,
    gate: Gate,
}

/// 3700 is "1 h 1 min".
fn lifetime(seconds: u32) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..86400 if seconds % 3600 < 60 => format!("{} h", seconds / 3600),
        3600..86400 => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{} d", seconds / 86400),
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    let wants = ui.clicked("ask") || ui.clicked("name:enter") || ui.clicked("server-ip:enter");
    if wants {
        state.task = None;
        state.error = None;
    }
    let question = read(&ui.text("name"), ui.choice("kind"), ui.choice("server"), &ui.text("server-ip"));
    if wants && let Err(error) = &question {
        state.error = Some(error.clone());
    }
    if let Ok(question) = question {
        let is_local = question.server.is_some_and(|server| net_panel::is_local(&server.ip().to_string()));
        if state.gate.pass(ui, wants, is_local) {
            state.name.clone_from(&question.name);
            let env = ui.env.clone();
            state.task = Some(Task::start("dns", Found::default(), move |handle| {
                let servers = match question.server {
                    Some(server) => vec![server],
                    None => [env.dns_servers(), dns::system_servers()].concat().into_iter().take(3).map(|ip| SocketAddr::new(ip, 53)).collect(),
                };
                look_up(&servers, &question.name, &question.kinds, handle.stop(), &|change| handle.update(|found| change(found)));
            }));
        }
    }

    ui.query("name", "Dominio o dirección IP").placeholder("example.com").invalid(state.error.is_some());
    ui.flow(|ui| {
        ui.select("kind", "Tipo", &KINDS);
        let server = ui.select("server", "Servidor", &SERVERS.map(|(name, _)| name));
        if server == OTHER {
            ui.input("server-ip", "IP del servidor", 180).placeholder("192.168.1.1");
        }
        let is_empty = js::is_blank(&ui.text("name"));
        ui.button("ask", "Consultar", "search").disabled(is_empty).main();
    });
    if let Some(error) = &state.error {
        ui.error(error, "");
    }
    state.gate.show(ui);
    if let Some(task) = &state.task {
        let is_done = task.is_done();
        let found = task.look(|found| found.clone());
        if !is_done {
            ui.progress("Consultando…", -1.0);
            ui.refresh_after(REFRESH);
        }
        show_found(ui, &state.name, &found, is_done);
    }
    ui.keep(state);
}

fn show_found(ui: &mut Ui, name: &str, found: &Found, is_done: bool) {
    if !found.records.is_empty() {
        let row = |record: &Record| {
            let mut value = Cell { copy: true, ..Cell::mono(&record.data) };
            if !record.name.eq_ignore_ascii_case(name) {
                value = value.note(format!("de {}", record.name));
            }
            Row::from(vec![Cell::bold(record.kind.name()).note(lifetime(record.ttl)), value])
        };
        ui.table("records", &["Tipo y duración", "Valor"], &[1.0, 3.2], found.records.iter().map(row).collect());
    } else if is_done && found.is_missing {
        ui.error(&Error::new(format!("«{name}» no existe")), "");
    } else if is_done && found.problems.is_empty() {
        ui.status("El nombre existe, pero no tiene registros de este tipo");
    }
    if is_done && found.records.is_empty() && !found.problems.is_empty() {
        ui.error(&Error::new(found.problems.join(". ")), "");
    } else if is_done {
        ui.warnings(found.problems.clone());
    }
    if found.is_cut {
        ui.warnings(vec!["La respuesta no cabía y el servidor no la dio completa".into()]);
    }
    if let (true, Some(server)) = (is_done, found.server) {
        let private = if address::is_local(server) { ", el de este equipo o de la red" } else { "" };
        ui.note(&format!("Respondió {server}{private} en {}", net_panel::time(found.time)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::dns::tests::{reply, serve};
    use crate::tools::file_panel::tests::settle;
    use crate::ui::Driver;

    #[test]
    fn asks_and_shows_the_records() {
        let server = serve(|query, _| {
            let kind = query[query.len() - 14];
            match kind {
                1 => reply(query, 0, &[(1, vec![1, 2, 3, 4]), (5, b"\x01x\x00".to_vec())]),
                16 => reply(query, 2, &[]),
                12 => reply(query, 0, &[(12, b"\x04casa\x00".to_vec())]),
                _ => reply(query, 0, &[]),
            }
        });
        let mut tool = Driver::new(show);
        assert!(tool.view.find("ask").unwrap().disabled);
        tool.type_in("name", "https://Example.com/a?b").choose("server", OTHER).type_in("server-ip", &server.to_string()).click("ask");
        settle(&mut tool);
        let rows = &tool.view.find("records").unwrap().rows;
        assert_eq!(rows.iter().map(|row| (&*row.cells[0].text, &*row.cells[1].text)).collect::<Vec<_>>(), [("A", "1.2.3.4"), ("CNAME", "x")]);
        assert_eq!(rows[0].cells[0].note, "5 min");
        assert!(tool.view.find("warnings:Avisos").unwrap().options[0].contains("no pudo averiguarlo"));
        tool.type_in("name", "192.0.2.1").click("ask");
        settle(&mut tool);
        assert_eq!(tool.view.find("records").unwrap().rows[0].cells[1].text, "casa");
    }

    #[test]
    fn says_what_is_wrong() {
        let mut tool = Driver::new(show);
        tool.type_in("name", "a b").click("ask");
        assert!(tool.error().unwrap().contains("no es un nombre"));
        tool.type_in("name", "8.8.8.8").choose("kind", 1).click("ask");
        assert!(tool.error().unwrap().contains("PTR"));
        tool.type_in("name", "a.com").choose("server", OTHER).type_in("server-ip", "dns.com").click("ask");
        assert!(tool.error().unwrap().contains("dirección IP"));
        let server = serve(|query, _| reply(query, 3, &[]));
        tool.type_in("server-ip", &server.to_string()).click("ask");
        settle(&mut tool);
        assert_eq!(tool.error(), Some("«a.com» no existe"));
    }

    #[test]
    fn tells_how_long_a_record_lasts() {
        assert_eq!([5, 300, 3600, 5400, 172_800].map(lifetime), ["5 s", "5 min", "1 h", "1 h 30 min", "2 d"]);
    }
}
