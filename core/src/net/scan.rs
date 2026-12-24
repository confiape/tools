//! Devices of the local network. It only looks at private networks, and at no
//! more than the 254 addresses around this device.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};

use super::address::{self, Interface};
use super::{Stop, dns, in_parallel, lock, ping, ports, wake};
use crate::error::{Error, Result};

/// Ports that say that a device is there even if it does not answer a ping.
const PORTS: [u16; 2] = [80, 445];
const THREADS: usize = 24;
const MDNS: Duration = Duration::from_secs(6);
/// What other devices announce is not trusted, not even in how much it is.
const MAX_TYPES: usize = 60;
const MAX_NAME: usize = 80;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    pub names: Vec<String>,
    pub services: Vec<String>,
    pub mac: Option<wake::Mac>,
    pub time: Option<Duration>,
    pub is_this: bool,
    pub is_router: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub step: &'static str,
    pub devices: BTreeMap<Ipv4Addr, Device>,
}

/// Applies a change to what is known.
pub type Update<'a> = dyn Fn(&dyn Fn(&mut Progress)) + Sync + 'a;

/// Networks that can be searched, the main one first.
pub fn networks() -> Vec<Interface> {
    let all = address::interfaces().unwrap_or_default();
    all.into_iter().filter(|interface| matches!(interface.ip, IpAddr::V4(ip) if ip.is_private() && interface.prefix < 32)).collect()
}

/// Addresses to ask: the network of this device or, if it is large, the 254 around.
pub fn addresses(ip: Ipv4Addr, prefix: u8) -> Vec<Ipv4Addr> {
    if !ip.is_private() {
        return Vec::new();
    }
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix.clamp(24, 32))).unwrap_or(0);
    let first = u32::from(ip) & mask;
    let last = first | !mask;
    (first..=last)
        .map(Ipv4Addr::from)
        // The ends of the real network are not devices.
        .filter(|other| *other != ip && (prefix >= 31 || !is_end(*other, prefix)))
        .collect()
}

fn is_end(ip: Ipv4Addr, prefix: u8) -> bool {
    let host = u32::MAX.checked_shr(prefix.into()).unwrap_or(0);
    let bits = u32::from(ip) & host;
    bits == 0 || bits == host
}

/// Text of another device, for a line of the screen.
fn clean(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    text.trim().to_owned()
}

fn add(list: &mut Vec<String>, text: &str) {
    let text = clean(text);
    if !text.is_empty() && list.len() < 12 && !list.iter().any(|known| known.eq_ignore_ascii_case(&text)) {
        list.push(text);
    }
}

/// Searches one of [`networks`], and gives what is known each time that there is more.
pub fn search(network: &Interface, servers: &[IpAddr], stop: &Stop, update: &Update) -> Result<()> {
    let IpAddr::V4(own) = network.ip else { return Err(Error::new("Solo se buscan equipos en redes IPv4")) };
    let all = addresses(own, network.prefix);
    if all.is_empty() {
        return Err(Error::new("Solo se buscan equipos en redes locales privadas"));
    }
    let gateway = gateway();
    let change = |ip: Ipv4Addr, action: &dyn Fn(&mut Device)| {
        update(&|progress| {
            let device = progress.devices.entry(ip).or_default();
            device.is_router = Some(ip) == gateway;
            action(device);
        });
    };
    change(own, &|device| device.is_this = true);
    std::thread::scope(|scope| {
        // Both at the same time: who answers to one may not answer to the other.
        scope.spawn(|| {
            announced(network, stop, &|ip, names, service| {
                if ip == own || all.contains(&ip) {
                    change(ip, &|device| {
                        names.iter().for_each(|name| add(&mut device.names, name));
                        add(&mut device.services, service);
                    });
                }
            });
        });
        update(&|progress| progress.step = "Preguntando a cada dirección");
        let mut alive = vec![own];
        ping::sweep(&all, stop, &mut |ip, time| {
            alive.push(ip);
            change(ip, &|device| device.time = Some(time));
        });
        update(&|progress| progress.step = "Buscando a los que no responden al ping");
        let rest: Vec<Ipv4Addr> = all.iter().copied().filter(|ip| !alive.contains(ip)).collect();
        let quiet = super::Mutex::new(Vec::new());
        in_parallel(&rest, THREADS, stop, |&ip| {
            for port in PORTS {
                if let ports::State::Open(time) | ports::State::Closed(time) = ports::check(SocketAddr::from((ip, port)), Duration::from_millis(500)) {
                    lock(&quiet).push(ip);
                    return change(ip, &|device| device.time = Some(time));
                }
            }
        });
        alive.extend(super::lock(&quiet).iter());
        // Who does not answer anything has had to give its address to the network.
        for (ip, mac) in neighbours() {
            if ip == own || all.contains(&ip) {
                change(ip, &|device| device.mac = Some(mac));
                if !alive.contains(&ip) {
                    alive.push(ip);
                }
            }
        }
        update(&|progress| progress.step = "Buscando los nombres");
        // The question says which devices there are, so it does not leave the network.
        if let Some(server) = servers.iter().copied().find(|&server| address::is_local(server)) {
            in_parallel(&alive, 8, stop, |&ip| {
                let answer = dns::ask(SocketAddr::new(server, 53), &dns::reverse_name(ip.into()), dns::Kind::Ptr, Duration::from_millis(700), stop);
                for record in answer.map(|answer| answer.records).unwrap_or_default() {
                    if record.kind == dns::Kind::Ptr {
                        change(ip, &|device| add(&mut device.names, record.data.trim_end_matches('.')));
                    }
                }
            });
        }
        update(&|progress| progress.step = "Escuchando lo que anuncian");
    });
    Ok(())
}

/// Asks for every type of service, and then for who has each.
fn announced(network: &Interface, stop: &Stop, found: &dyn Fn(Ipv4Addr, &[String], &str)) {
    const ALL: &str = "_services._dns-sd._udp.local.";
    let Ok(daemon) = daemon_on(network.ip) else { return };
    let mut types: Vec<String> = Vec::new();
    let mut searches = Vec::new();
    if let Ok(search) = daemon.browse(ALL) {
        searches.push(search);
    }
    let start = Instant::now();
    while start.elapsed() < MDNS && stop.sleep(Duration::from_millis(60)) {
        let events: Vec<ServiceEvent> = searches.iter().flat_map(|search| search.try_iter()).collect();
        for event in events {
            match event {
                ServiceEvent::ServiceFound(kind, name) if kind == ALL && types.len() < MAX_TYPES && !types.contains(&name) => {
                    if let Ok(search) = daemon.browse(&name) {
                        searches.push(search);
                    }
                    types.push(name);
                }
                ServiceEvent::ServiceResolved(service) => {
                    // Such as "Impresora de la sala".
                    let friendly = match service.txt_properties.get_property_val_str("fn") {
                        Some(name) => name.to_owned(),
                        None => mdns_sd::instance_name_unescaped(&service.fullname),
                    };
                    let names = [friendly, service.host.trim_end_matches('.').to_owned()];
                    for address in &service.addresses {
                        if let IpAddr::V4(ip) = address.to_ip_addr() {
                            found(ip, &names, describe(&service.ty_domain));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if let Ok(done) = daemon.shutdown() {
        let _ = done.recv_timeout(Duration::from_millis(500));
    }
}

/// Finds and announces services only in the network of this address.
pub(crate) fn daemon_on(ip: IpAddr) -> Result<ServiceDaemon> {
    let fail = |error: mdns_sd::Error| Error::new(format!("No se pueden buscar equipos: {error}"));
    let daemon = ServiceDaemon::new().map_err(fail)?;
    daemon.disable_interface(IfKind::All).map_err(fail)?;
    daemon.enable_interface(IfKind::Addr(ip)).map_err(fail)?;
    Ok(daemon)
}

/// "_ipp._tcp.local." is "Impresora".
fn describe(kind: &str) -> &str {
    let name = kind.split('.').next().unwrap_or_default().trim_start_matches('_');
    match name {
        "http" => "Página web",
        "https" => "Página web segura",
        "ipp" | "ipps" | "printer" | "pdl-datastream" | "scanner" | "uscan" | "uscans" => "Impresora o escáner",
        "ssh" | "sftp-ssh" => "SSH",
        "smb" => "Archivos compartidos (SMB)",
        "afpovertcp" => "Archivos de Apple",
        "nfs" => "NFS",
        "airplay" | "raop" => "AirPlay",
        "googlecast" => "Google Cast",
        "spotify-connect" => "Spotify Connect",
        "hap" | "homekit" => "HomeKit",
        "matter" | "matterc" => "Matter",
        "workstation" => "Computadora",
        "device-info" => "",
        "adb" | "adb-tls-connect" | "adb-tls-pairing" => "Depuración de Android",
        "companion-link" | "rdlink" => "Apple",
        "tools-slint" => "Tools, esperando archivos",
        other => other,
    }
}

/// Router of the main network.
#[cfg(all(unix, not(target_os = "android")))]
fn gateway() -> Option<Ipv4Addr> {
    read_routes(&std::fs::read_to_string("/proc/net/route").ok()?)
}

#[cfg(not(all(unix, not(target_os = "android"))))]
fn gateway() -> Option<Ipv4Addr> {
    None
}

#[cfg_attr(not(all(unix, not(target_os = "android"))), allow(dead_code))]
fn read_routes(text: &str) -> Option<Ipv4Addr> {
    text.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let gateway = u32::from_str_radix(fields.get(2)?, 16).ok()?;
        (fields[1] == "00000000" && gateway != 0).then(|| Ipv4Addr::from(gateway.to_ne_bytes()))
    })
}

/// What the system knows of who is near. Android does not tell it to applications.
#[cfg(unix)]
fn neighbours() -> Vec<(Ipv4Addr, wake::Mac)> {
    std::fs::read_to_string("/proc/net/arp").map(|text| read_neighbours(&text)).unwrap_or_default()
}

#[cfg(unix)]
fn read_neighbours(text: &str) -> Vec<(Ipv4Addr, wake::Mac)> {
    let line = |line: &str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // 2 is that it answered.
        let flags = u32::from_str_radix(fields.get(2)?.strip_prefix("0x")?, 16).ok()?;
        if flags & 2 == 0 {
            return None;
        }
        Some((fields[0].parse().ok()?, wake::parse_mac(fields.get(3)?).ok()?))
    };
    text.lines().skip(1).filter_map(line).collect()
}

#[cfg(windows)]
fn neighbours() -> Vec<(Ipv4Addr, wake::Mac)> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetIpNetTable, MIB_IPNETROW_LH};

    const DYNAMIC: i32 = 3;
    let mut size: u32 = 64 * 1024;
    let mut buffer = vec![0u32; size as usize / 4];
    // SAFETY: the buffer has `size` bytes, aligned for the table.
    if unsafe { GetIpNetTable(buffer.as_mut_ptr().cast(), &mut size, 0) } != 0 {
        return Vec::new();
    }
    // The count, and then the rows.
    let room = (buffer.len() - 1) * 4 / size_of::<MIB_IPNETROW_LH>();
    let rows = buffer[1..].as_ptr().cast::<MIB_IPNETROW_LH>();
    // SAFETY: rows of numbers, at most as many as fit in the buffer.
    let rows = unsafe { std::slice::from_raw_parts(rows, (buffer[0] as usize).min(room)) };
    rows.iter()
        // SAFETY: both ways to read the type are the same number.
        .filter(|row| row.dwPhysAddrLen == 6 && unsafe { row.Anonymous.dwType } as i32 == DYNAMIC)
        .map(|row| (Ipv4Addr::from(row.dwAddr.to_ne_bytes()), std::array::from_fn(|at| row.bPhysAddr[at])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_leaves_the_local_network() {
        let near = addresses(Ipv4Addr::new(192, 168, 1, 7), 24);
        assert_eq!((near.len(), near[0], near[252]), (253, Ipv4Addr::new(192, 168, 1, 1), Ipv4Addr::new(192, 168, 1, 254)));
        // Only a part of a large one, where .0 and .255 can be devices.
        let large = addresses(Ipv4Addr::new(10, 20, 30, 40), 8);
        assert_eq!(large.len(), 255);
        assert!(large.iter().all(|ip| ip.octets()[..3] == [10, 20, 30]));
        assert_eq!(addresses(Ipv4Addr::new(10, 0, 0, 1), 30), [Ipv4Addr::new(10, 0, 0, 2)]);
        assert_eq!(addresses(Ipv4Addr::new(10, 0, 0, 1), 31), [Ipv4Addr::new(10, 0, 0, 0)]);
        for ip in [[8, 8, 8, 8], [100, 64, 0, 1], [172, 32, 0, 1], [127, 0, 0, 1], [169, 254, 1, 1]] {
            assert!(addresses(ip.into(), 24).is_empty());
        }
        let network = Interface { name: "x".into(), ip: "8.8.8.8".parse().unwrap(), prefix: 24 };
        assert!(search(&network, &[], &Stop::default(), &|_| {}).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn reads_the_tables_of_the_system() {
        let table = "IP address HW type Flags HW address Mask Device\n10.0.0.2 0x1 0x2 02:00:00:00:00:02 * eth0\n10.0.0.3 0x1 0x0 00:00:00:00:00:00 * eth0\nx\n";
        assert_eq!(read_neighbours(table), [(Ipv4Addr::new(10, 0, 0, 2), [2, 0, 0, 0, 0, 2])]);
        let routes = "Iface Destination Gateway Flags\neth0 0000000A 00000000 0001\neth0 00000000 0100000A 0003\n";
        assert_eq!(read_routes(routes), Some(Ipv4Addr::new(10, 0, 0, 1)));
    }

    #[test]
    fn cleans_what_others_announce() {
        let mut names = Vec::new();
        for name in ["Sala\u{1b}[31m\n", "sala[31m", " ", &"a".repeat(500)] {
            add(&mut names, name);
        }
        assert_eq!(names, ["Sala[31m".to_owned(), "a".repeat(80)]);
        assert_eq!([describe("_ipp._tcp.local."), describe("_raro._udp.local.")], ["Impresora o escáner", "raro"]);
    }
}
