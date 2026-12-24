//! Whether a program answers in a port of a host.

use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use super::{Stop, address, in_parallel};
use crate::error::{Error, Result};

/// Enough to look for a service, and too few to search a whole computer.
pub const MAX: usize = 50;
const THREADS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Open(Duration),
    Closed(Duration),
    Silent,
    Failed(String),
}

/// "22, 80 8000-8003"
pub fn parse(text: &str) -> Result<Vec<u16>> {
    let mut ports = Vec::new();
    for part in text.split([',', ';', ' ', '\n', '\t']).filter(|part| !part.is_empty()) {
        let number = |text: &str| text.parse::<u16>().ok().filter(|&port| port > 0).ok_or_else(|| Error::new(format!("«{part}» no es un puerto. Van del 1 al 65535")));
        let (first, last) = match part.split_once('-') {
            Some((first, last)) => (number(first)?, number(last)?),
            None => (number(part)?, number(part)?),
        };
        if first > last {
            return Err(Error::new(format!("El rango «{part}» está al revés")));
        }
        for port in first..=last {
            if !ports.contains(&port) {
                ports.push(port);
            }
            if ports.len() > MAX {
                return Err(Error::new(format!("Son demasiados puertos: como mucho {MAX} cada vez")));
            }
        }
    }
    if ports.is_empty() { Err(Error::new("Escribe al menos un puerto")) } else { Ok(ports) }
}

pub fn check(address: SocketAddr, timeout: Duration) -> State {
    let start = Instant::now();
    match TcpStream::connect_timeout(&address, timeout) {
        Ok(_) => State::Open(start.elapsed()),
        Err(error) => match error.kind() {
            ErrorKind::ConnectionRefused => State::Closed(start.elapsed()),
            ErrorKind::TimedOut | ErrorKind::WouldBlock => State::Silent,
            _ => State::Failed(address::explain(&error)),
        },
    }
}

/// Tries each port and tells each result as it comes.
pub fn check_all(ip: IpAddr, ports: &[u16], timeout: Duration, stop: &Stop, found: &(dyn Fn(u16, State) + Sync)) {
    in_parallel(ports, THREADS, stop, |&port| found(port, check(SocketAddr::new(ip, port), timeout)));
}

/// What usually listens there.
pub fn service(port: u16) -> &'static str {
    match port {
        20 | 21 => "FTP",
        22 => "SSH",
        23 => "Telnet",
        25 | 465 | 587 => "Correo (SMTP)",
        53 => "DNS",
        80 | 8000 | 8080 | 8888 => "HTTP",
        110 | 995 => "Correo (POP3)",
        111 => "RPC",
        135 => "RPC de Windows",
        139 | 445 => "Archivos compartidos (SMB)",
        143 | 993 => "Correo (IMAP)",
        389 | 636 => "LDAP",
        443 | 8443 => "HTTPS",
        515 | 631 | 9100 => "Impresora",
        548 => "Archivos de Apple (AFP)",
        554 => "Video (RTSP)",
        1433 => "SQL Server",
        1521 => "Oracle",
        1883 | 8883 => "MQTT",
        2049 => "NFS",
        2375 | 2376 => "Docker",
        3000 => "Desarrollo web",
        3306 => "MySQL",
        3389 => "Escritorio remoto",
        5000 => "Desarrollo web",
        5173 => "Vite",
        5432 => "PostgreSQL",
        5672 | 15672 => "RabbitMQ",
        5900 => "VNC",
        6379 => "Redis",
        6443 => "Kubernetes",
        9090 => "Prometheus",
        9092 => "Kafka",
        9200 => "Elasticsearch",
        11211 => "Memcached",
        27017 => "MongoDB",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Mutex;

    #[test]
    fn reads_lists_and_ranges() {
        assert_eq!(parse(" 80,22;8000-8002  80").unwrap(), [80, 22, 8000, 8001, 8002]);
        assert_eq!(parse("1-50").unwrap().len(), 50);
        for text in ["", " , ", "0", "65536", "a", "5-1", "1-51", "1-65535", "80-", "-1"] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn tells_open_from_closed() {
        let open = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let ports = [open.local_addr().unwrap().port(), closed];
        let found = Mutex::new(Vec::new());
        check_all("127.0.0.1".parse().unwrap(), &ports, Duration::from_secs(1), &Stop::default(), &|port, state| found.lock().unwrap().push((port, state)));
        let found = found.into_inner().unwrap();
        assert!(found.iter().any(|(port, state)| *port == ports[0] && matches!(state, State::Open(_))));
        assert!(found.iter().any(|(port, state)| *port == closed && matches!(state, State::Closed(_))));
    }

    /// A queue of connections that nobody attends does not answer.
    #[test]
    #[cfg(target_os = "linux")]
    fn tells_who_does_not_answer() {
        let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        socket.bind(&"127.0.0.1:0".parse::<SocketAddr>().unwrap().into()).unwrap();
        socket.listen(0).unwrap();
        let address = socket.local_addr().unwrap().as_socket().unwrap();
        let _first = TcpStream::connect(address).unwrap();
        assert_eq!(check(address, Duration::from_millis(300)), State::Silent);
    }
}
