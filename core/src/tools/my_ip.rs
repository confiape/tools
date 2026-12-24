use std::net::IpAddr;

use crate::Result;
use crate::error::Error;
use crate::net::address::{self, Interface};
use crate::net::{Stop, Task, http};
use crate::ui::{Cell, Row, Ui};

use super::net_panel::REFRESH;

/// They answer with the address of who asks, and nothing else.
pub const SERVICES: [&str; 2] = ["https://api.ipify.org", "https://api6.ipify.org"];

pub fn ask(url: &str, stop: &Stop) -> Result<IpAddr> {
    let response = http::send(&http::Request::get(url), 1000, stop, &|_| {})?;
    let ip = std::str::from_utf8(&response.body).ok().and_then(|text| text.trim().parse().ok());
    ip.filter(|_| response.status == 200).ok_or_else(|| Error::new("El servicio respondió otra cosa. Prueba más tarde"))
}

/// The one of IPv4 and the one of IPv6.
type Public = [Option<Result<IpAddr>>; 2];

fn start(services: [&'static str; 2]) -> Task<Public> {
    Task::start("my-ip", [None, None], move |handle| {
        std::thread::scope(|scope| {
            for (at, url) in services.into_iter().enumerate() {
                scope.spawn(move || {
                    let result = ask(url, handle.stop());
                    handle.update(|state| state[at] = Some(result));
                });
            }
        });
    })
}

#[derive(Default)]
struct State {
    local: Option<std::result::Result<Vec<Interface>, String>>,
    public: Option<Task<Public>>,
}

fn describe(ip: IpAddr, prefix: u8, is_main: bool) -> String {
    let kind = match ip {
        IpAddr::V4(ip) if ip.is_link_local() => "sin red: se la puso el propio equipo",
        IpAddr::V4(_) if is_main => "la que usa para salir",
        IpAddr::V6(ip) if ip.is_unicast_link_local() => "solo para la red local",
        IpAddr::V6(ip) if ip.is_unique_local() => "privada",
        IpAddr::V6(_) => "pública",
        IpAddr::V4(ip) if !ip.is_private() => "no es de una red privada",
        IpAddr::V4(_) => "",
    };
    let version = if ip.is_ipv4() { "IPv4" } else { "IPv6" };
    [version, &format!("/{prefix}"), kind].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    if state.local.is_none() || ui.clicked("refresh") {
        state.local = Some(address::interfaces().map_err(|error| address::explain(&error)));
    }
    if ui.clicked("public") {
        state.public = Some(start(SERVICES));
    }

    ui.heading("En la red local");
    match state.local.as_ref().expect("just read") {
        Err(error) => {
            ui.error(&Error::new(error.clone()), "");
        }
        Ok(list) if list.is_empty() => ui.status("Este equipo no está conectado a ninguna red"),
        Ok(list) => {
            let main = address::main_address().map(IpAddr::V4);
            let row = |interface: &Interface| Row::from(vec![Cell { copy: true, ..Cell::mono(interface.ip.to_string()) }.note(describe(interface.ip, interface.prefix, Some(interface.ip) == main)), Cell::new(&interface.name)]);
            ui.table("local", &["Dirección", "Interfaz"], &[2.2, 1.0], list.iter().map(row).collect());
        }
    }
    ui.flow(|ui| {
        ui.button("refresh", "Actualizar", "");
    });

    ui.heading("En internet");
    let is_busy = state.public.as_ref().is_some_and(|task| !task.is_done());
    if let Some(task) = &state.public {
        let public = task.look(|state| state.clone());
        let row = |(result, version): (&Option<Result<IpAddr>>, &str)| {
            let cell = match result {
                None => Cell::new("Consultando…"),
                Some(Ok(ip)) => Cell { copy: true, ..Cell::mono(ip.to_string()) },
                Some(Err(_)) if version == "IPv6" => Cell::new("Esta conexión no tiene IPv6"),
                Some(Err(error)) => Cell::new(&error.message),
            };
            Row::from(vec![cell.note(version)])
        };
        ui.table("public-ip", &[], &[1.0], public.iter().zip(["IPv4", "IPv6"]).map(row).collect());
    }
    ui.flow(|ui| {
        ui.button("public", "Consultar mi IP pública", "").disabled(is_busy).main();
    });
    ui.note("Al pulsar se pregunta a ipify.org, un servicio externo. Recibe tu IP pública, como cualquier sitio que visitas, y nada más.");
    if is_busy {
        ui.refresh_after(REFRESH);
    }
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::http::tests::serve;
    use crate::ui::Driver;
    use std::io::Write;

    #[test]
    fn believes_only_an_address() {
        let answer = |body: &'static str| {
            let url = serve(move |request, stream| {
                assert!(request.starts_with("GET / ") && request.to_lowercase().contains("user-agent: tools\r\n"));
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            });
            ask(&url, &Stop::default())
        };
        assert_eq!(answer("203.0.113.7\n").unwrap(), "203.0.113.7".parse::<IpAddr>().unwrap());
        assert_eq!(answer("2001:db8::1").unwrap(), "2001:db8::1".parse::<IpAddr>().unwrap());
        assert!(answer("<html>").is_err() && answer("").is_err());
    }

    #[test]
    fn asks_nobody_until_the_button() {
        let tool = Driver::new(show);
        assert!(tool.view.find("public-ip").is_none() && tool.view.refresh.is_none());
        assert!(tool.view.items().any(|item| item.text.contains("ipify.org")));
    }

    #[test]
    fn tells_what_each_address_is() {
        let of = |ip: &str, main| describe(ip.parse().unwrap(), 24, main);
        assert_eq!(of("192.168.1.2", true), "IPv4 · /24 · la que usa para salir");
        assert_eq!(of("192.168.1.2", false), "IPv4 · /24");
        assert_eq!(of("fe80::1", false), "IPv6 · /24 · solo para la red local");
    }
}
