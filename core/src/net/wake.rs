//! Wake-on-LAN: the packet that turns a computer on, and the computers that the user has woken.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use serde::{Deserialize, Serialize};

use super::address::{self, Interface};
use crate::error::{Error, Result};

/// How many are remembered.
const KEPT: usize = 12;

pub type Mac = [u8; 6];

/// "aa:bb:cc:dd:ee:ff", "AA-BB-…", "aabb.ccdd.eeff" or without separators.
pub fn parse_mac(text: &str) -> Result<Mac> {
    let text = text.trim();
    let wrong = || Error::new(format!("«{text}» no es una dirección MAC. Tiene seis pares, como 00:1A:2B:3C:4D:5E"));
    let separators: Vec<char> = text.chars().filter(|c| !c.is_ascii_hexdigit()).collect();
    let digits: Vec<u8> = text.chars().filter_map(|c| c.to_digit(16)).map(|digit| digit as u8).collect();
    let size = match separators[..] {
        [] => 12,
        [':', ..] | ['-', ..] if separators.len() == 5 => 2,
        ['.', '.'] => 4,
        _ => return Err(wrong()),
    };
    let is_even = separators.iter().all(|separator| *separator == separators[0]) && text.split(|c: char| !c.is_ascii_hexdigit()).all(|part| part.len() == size);
    if digits.len() != 12 || !is_even {
        return Err(wrong());
    }
    let mac: Mac = std::array::from_fn(|at| digits[at * 2] << 4 | digits[at * 2 + 1]);
    if mac[0] & 1 == 1 || mac == [0; 6] {
        return Err(Error::new("Esa dirección MAC no es de un equipo"));
    }
    Ok(mac)
}

pub fn format_mac(mac: Mac) -> String {
    mac.map(|byte| format!("{byte:02X}")).join(":")
}

/// Six bytes of ones, and the address sixteen times.
pub fn packet(mac: Mac) -> [u8; 102] {
    std::array::from_fn(|at| if at < 6 { 0xff } else { mac[at % 6] })
}

/// Last address of the network, where all of its devices listen.
pub fn broadcast_of(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    (8..=30).contains(&prefix).then(|| Ipv4Addr::from(u32::from(ip) | (u32::MAX >> prefix)))
}

/// Where to send when the user does not say.
fn targets(interfaces: &[Interface]) -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let local = interfaces.iter().filter(|interface| address::is_local(interface.ip));
    local
        .filter_map(|interface| match interface.ip {
            IpAddr::V4(ip) => Some((ip, broadcast_of(ip, interface.prefix)?)),
            IpAddr::V6(_) => None,
        })
        .collect()
}

/// Sends it to `to`, or to every local network. Returns where it went.
pub fn send(mac: Mac, to: Option<Ipv4Addr>, port: u16) -> Result<Vec<Ipv4Addr>> {
    let packet = packet(mac);
    let send_from = |from: Ipv4Addr, to: &[Ipv4Addr]| -> io::Result<()> {
        let socket = UdpSocket::bind((from, 0))?;
        socket.set_broadcast(true)?;
        // Nothing tells whether it arrives, so it goes more than once.
        for _ in 0..3 {
            for &to in to {
                socket.send_to(&packet, SocketAddr::from((to, port)))?;
            }
        }
        Ok(())
    };
    if let Some(to) = to {
        if !address::is_local(to.into()) && !to.is_broadcast() {
            return Err(Error::new("La dirección debe ser de una red local"));
        }
        send_from(Ipv4Addr::UNSPECIFIED, &[to]).map_err(|error| Error::new(address::explain(&error)))?;
        return Ok(vec![to]);
    }
    let targets = address::interfaces().map(|interfaces| targets(&interfaces)).unwrap_or_default();
    let mut sent = Vec::new();
    let mut last = Error::new("Este equipo no está en ninguna red local");
    for (from, broadcast) in targets {
        // The general one goes out by the network of the address it is sent from.
        match send_from(from, &[broadcast, Ipv4Addr::BROADCAST]) {
            // Wi-Fi and cable can be in the same network.
            Ok(()) if sent.contains(&broadcast) => {}
            Ok(()) => sent.push(broadcast),
            Err(error) => last = Error::new(address::explain(&error)),
        }
    }
    if sent.is_empty() { Err(last) } else { Ok(sent) }
}

/// Computer that the user has woken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    #[serde(default)]
    pub name: String,
    pub mac: String,
    #[serde(default)]
    pub broadcast: String,
    pub port: u16,
}

pub fn read_devices(setting: Option<&str>) -> Vec<Device> {
    let devices: Vec<Device> = setting.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
    devices.into_iter().filter(|device| parse_mac(&device.mac).is_ok()).take(KEPT).collect()
}

/// Puts it first, once.
pub fn remember(devices: &mut Vec<Device>, device: Device) {
    devices.retain(|known| known.mac != device.mac);
    devices.insert(0, device);
    devices.truncate(KEPT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reads_every_way_to_write_a_mac() {
        for text in ["00:1a:2B:3c:4d:5e", "00-1A-2B-3C-4D-5E", "001a.2b3c.4d5e", " 001A2B3C4D5E "] {
            assert_eq!(format_mac(parse_mac(text).unwrap()), "00:1A:2B:3C:4D:5E", "{text}");
        }
        for text in ["", "00:1a:2b:3c:4d", "00:1a:2b:3c:4d:5g", "00:1a-2b:3c:4d:5e", "001:a:2b:3c:4d:5e", "ff:ff:ff:ff:ff:ff", "00:00:00:00:00:00", "001a2b3c4d5", "001a.2b3c4d5e", "ñ"] {
            assert!(parse_mac(text).is_err(), "{text}");
        }
    }

    #[test]
    fn sends_the_packet() {
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        receiver.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mac = [2, 1, 2, 3, 4, 5];
        send(mac, Some(Ipv4Addr::LOCALHOST), receiver.local_addr().unwrap().port()).unwrap();
        let mut buffer = [0; 200];
        assert_eq!(receiver.recv(&mut buffer).unwrap(), 102);
        assert!(buffer[..6] == [255; 6] && buffer[6..102].chunks(6).all(|part| part == mac));
        assert!(send(mac, Some("8.8.8.8".parse().unwrap()), 9).is_err());
    }

    #[test]
    fn finds_the_end_of_the_network() {
        let interface = |ip: &str, prefix| Interface { name: "x".into(), ip: ip.parse().unwrap(), prefix };
        let found = targets(&[interface("192.168.1.7", 24), interface("10.0.5.1", 16), interface("8.8.8.8", 24), interface("10.8.0.2", 32), interface("fd00::1", 64)]);
        assert_eq!(found.iter().map(|(_, to)| to.to_string()).collect::<Vec<_>>(), ["192.168.1.255", "10.0.255.255"]);
    }

    #[test]
    fn remembers_the_last_ones() {
        let device = |at: usize| Device { name: "x=\ny".into(), mac: format!("02:00:00:00:00:{at:02X}"), broadcast: String::new(), port: 9 };
        let mut devices = Vec::new();
        (0..20).for_each(|at| remember(&mut devices, device(at)));
        remember(&mut devices, device(15));
        assert_eq!((devices.len(), &*devices[0].mac, &*devices[1].mac), (12, "02:00:00:00:00:0F", "02:00:00:00:00:13"));
        let text = serde_json::to_string(&devices).unwrap();
        assert!(!text.contains('\n'));
        assert_eq!(read_devices(Some(&text)), devices);
        assert!(read_devices(Some("{")).is_empty() && read_devices(Some(r#"[{"mac":"x","port":1}]"#)).is_empty());
    }
}
