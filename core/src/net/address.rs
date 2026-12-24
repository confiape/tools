//! Names and addresses: those of this device, and those that the user types.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use url::Host;

use super::Stop;
use crate::error::{Error, Result};

const RESOLVE: Duration = Duration::from_secs(10);

/// Address of a network interface of this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub ip: IpAddr,
    pub prefix: u8,
}

/// Those that are in use, without the ones that only reach this device.
pub fn interfaces() -> io::Result<Vec<Interface>> {
    let all = if_addrs::get_if_addrs()?;
    let mut found: Vec<Interface> = all
        .into_iter()
        .filter(|interface| !interface.is_loopback() && interface.is_oper_up())
        .map(|interface| {
            let prefix = match &interface.addr {
                if_addrs::IfAddr::V4(address) => address.prefixlen,
                if_addrs::IfAddr::V6(address) => address.prefixlen,
            };
            Interface { ip: interface.ip(), name: interface.name, prefix }
        })
        .collect();
    // The one that goes out to the internet first, and IPv4 before IPv6.
    let main = main_address();
    found.sort_by_key(|interface| (Some(interface.ip) != main.map(IpAddr::V4), interface.ip.is_ipv6(), is_link_local(interface.ip)));
    Ok(found)
}

/// Address that this device uses to go out. Nothing is sent to know it: a UDP
/// connection only asks the system for the route.
pub fn main_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // Reserved for examples: it does not exist.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

/// Whether it is this device or in a local network, and never in the internet.
pub fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

/// Name or address as the network writes it: without spaces nor brackets, and "ñ" as "xn--…".
pub fn parse_host(text: &str) -> Result<String> {
    let text = text.trim();
    let bare = text.strip_prefix('[').and_then(|text| text.strip_suffix(']')).unwrap_or(text);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    if text.is_empty() {
        return Err(Error::new("Escribe un nombre o una dirección IP"));
    }
    if text.contains("://") || text.contains('/') {
        return Err(Error::new("Escribe solo el nombre del equipo, sin «https://» ni la ruta"));
    }
    match Host::parse(text) {
        Ok(Host::Domain(name)) if name.len() <= 253 && name.trim_end_matches('.').split('.').all(|label| !label.is_empty() && label.len() <= 63) => Ok(name),
        Ok(Host::Ipv4(ip)) => Ok(ip.to_string()),
        _ => Err(Error::new(format!("«{text}» no es un nombre ni una dirección válida"))),
    }
}

/// "host", "host:80", "1.2.3.4:80", "[::1]:80" or "::1".
pub fn split_port(text: &str) -> Result<(String, Option<u16>)> {
    let text = text.trim();
    if text.parse::<IpAddr>().is_ok() {
        return Ok((parse_host(text)?, None));
    }
    match text.rsplit_once(':') {
        Some((host, port)) => match port.parse::<u16>() {
            Ok(port) if port > 0 => Ok((parse_host(host)?, Some(port))),
            _ => Err(Error::new(format!("«{port}» no es un puerto"))),
        },
        None => Ok((parse_host(text)?, None)),
    }
}

/// Asks the system for the addresses of a host. It can take long, so this waits
/// apart and gives up when it is stopped.
pub fn resolve(host: &str, port: u16, stop: &Stop) -> Result<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let (send, receive) = channel();
    let question = (host.to_owned(), port);
    let asked = std::thread::Builder::new().name("resolve".into()).spawn(move || {
        let _ = send.send(question.to_socket_addrs().map(|found| found.collect::<Vec<_>>()));
    });
    asked.map_err(|error| Error::new(error.to_string()))?;
    let end = Instant::now() + RESOLVE;
    loop {
        match receive.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(found)) if !found.is_empty() => return Ok(found),
            Ok(_) | Err(RecvTimeoutError::Disconnected) => return Err(Error::new(format!("No se encontró «{host}». Revisa el nombre y la conexión"))),
            Err(RecvTimeoutError::Timeout) if stop.is_set() => return Err(Error::new("Cancelado")),
            Err(RecvTimeoutError::Timeout) if Instant::now() > end => return Err(Error::new(format!("No se pudo buscar «{host}»: el servidor DNS no responde"))),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// What failed in the network, for the user.
pub fn explain(error: &io::Error) -> String {
    use io::ErrorKind::*;
    match error.kind() {
        ConnectionRefused => "El equipo respondió que ese puerto está cerrado".into(),
        ConnectionReset | ConnectionAborted | BrokenPipe => "El otro equipo cerró la conexión".into(),
        UnexpectedEof => "La conexión se cortó antes de terminar".into(),
        TimedOut | WouldBlock => "No hubo respuesta a tiempo".into(),
        HostUnreachable => "No se puede llegar a ese equipo".into(),
        NetworkUnreachable | NetworkDown | AddrNotAvailable => "No hay conexión con esa red".into(),
        PermissionDenied => "El sistema no lo permite. Puede ser un firewall o un permiso".into(),
        AddrInUse => "Otro programa ya usa ese puerto".into(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_local_addresses() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.3.4", "::1", "fe80::1", "fd00::1", "::ffff:192.168.0.1"] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "192.169.0.1", "100.64.0.1", "0.0.0.0", "255.255.255.255", "224.0.0.251", "2001:4860::1", "::ffff:8.8.8.8", "::"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn reads_hosts() {
        for (text, host) in [(" Example.COM ", "example.com"), ("ñandú.pe", "xn--and-6ma2c.pe"), ("[::1]", "::1"), ("_dmarc.example.com", "_dmarc.example.com"), ("127.0.0.1", "127.0.0.1"), ("localhost", "localhost")] {
            assert_eq!(parse_host(text).unwrap(), host, "{text}");
        }
        let long = format!("{}.com", "a".repeat(64));
        for text in ["", "https://a.com", "a.com/x", "a b", "a..com", "a\0b", &long, &"a.".repeat(200)] {
            assert!(parse_host(text).is_err(), "{text}");
        }
    }

    #[test]
    fn separates_the_port() {
        let split = |text: &str| split_port(text).map(|(host, port)| (host, port.unwrap_or(0)));
        assert_eq!(split("a.com:80").unwrap(), ("a.com".into(), 80));
        assert_eq!(split("[::1]:80").unwrap(), ("::1".into(), 80));
        assert_eq!(split("fe80::1").unwrap(), ("fe80::1".into(), 0));
        assert_eq!(split("10.0.0.1").unwrap(), ("10.0.0.1".into(), 0));
        assert!(split("a.com:0").is_err() && split("a.com:99999").is_err() && split("a.com:").is_err());
    }

    #[test]
    fn resolves_and_stops() {
        assert!(resolve("localhost", 80, &Stop::default()).unwrap().iter().all(|address| address.ip().is_loopback()));
        assert_eq!(resolve("192.0.2.7", 1, &Stop::default()).unwrap(), ["192.0.2.7:1".parse().unwrap()]);
        assert!(resolve("no-existe.invalid", 80, &Stop::default()).is_err());
    }
}
