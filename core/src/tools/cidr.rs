use std::sync::LazyLock;

use num_bigint::BigUint;
use regex::Regex;

use crate::text::{group, group_digits};
use crate::ui::{Cell, Tone, Ui};
use crate::{Error, Result, js};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V4,
    V6,
}

impl Version {
    pub fn bits(self) -> u32 {
        if self == Self::V4 { 32 } else { 128 }
    }

    fn number(self) -> u32 {
        if self == Self::V4 { 4 } else { 6 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    pub version: Version,
    pub value: u128,
}

#[derive(Debug, Clone, Copy)]
pub struct Network {
    pub version: Version,
    pub address: u128,
    pub prefix: u32,
    /// First and last address of the block.
    pub first: u128,
    pub last: u128,
}

fn parse_ipv4(text: &str) -> Option<u128> {
    let mut value = 0;
    let mut count = 0;
    for part in text.split('.') {
        // "010" is 8 for some programs and 10 for others.
        let plain = part == "0" || (part.len() <= 3 && !part.starts_with('0') && part.bytes().all(|b| b.is_ascii_digit()));
        let number = part.parse::<u8>().ok().filter(|_| plain)?;
        value = value << 8 | u128::from(number);
        count += 1;
    }
    (count == 4).then_some(value)
}

fn parse_ipv6(text: &str) -> Option<u128> {
    // The last 32 bits can be written as IPv4: ::ffff:10.0.0.1
    let mut source = text.to_owned();
    if text.contains('.') {
        let at = text.rfind(':')? + 1;
        let low = parse_ipv4(&text[at..])?;
        source = format!("{}{:x}:{:x}", &text[..at], low >> 16, low & 0xffff);
    }
    let groups = |half: &str| -> Option<Vec<u16>> {
        if half.is_empty() {
            return Some(Vec::new());
        }
        let valid = |group: &str| (1..=4).contains(&group.len()) && group.bytes().all(|b| b.is_ascii_hexdigit());
        half.split(':').map(|group| u16::from_str_radix(group, 16).ok().filter(|_| valid(group))).collect()
    };
    let mut halves = source.split("::");
    let (start, end) = (groups(halves.next()?)?, halves.next().map(groups));
    if halves.next().is_some() {
        return None;
    }
    let all = match end {
        None => start,
        Some(end) => {
            let end = end?;
            let missing = 8usize.checked_sub(start.len() + end.len()).filter(|&missing| missing > 0)?;
            [start, vec![0; missing], end].concat()
        }
    };
    (all.len() == 8).then(|| all.iter().fold(0, |value, &group| value << 16 | u128::from(group)))
}

pub fn parse_address(text: &str) -> Result<Address> {
    static LEADING_ZERO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\.)0[0-9]").unwrap());
    let clean = js::trim(text);
    let clean = clean.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).unwrap_or(clean);
    let clean = clean.split('%').next().unwrap_or(clean);
    let version = if clean.contains(':') { Version::V6 } else { Version::V4 };
    let value = if version == Version::V6 { parse_ipv6(clean) } else { parse_ipv4(clean) };
    if let Some(value) = value {
        return Ok(Address { version, value });
    }
    Err(Error::new(if version == Version::V4 && LEADING_ZERO.is_match(clean) {
        format!("«{clean}» tiene números con ceros a la izquierda, que cada programa lee de una forma distinta")
    } else if clean.is_empty() {
        "Escribe una dirección IP".into()
    } else {
        format!("«{}» no es una dirección IPv4 ni IPv6", js::head(clean, 60))
    }))
}

/// Prefix length of a netmask or a wildcard mask, or None when its bits are not contiguous.
fn prefix_of_mask(mask: u128) -> Option<u32> {
    let mask = mask as u32;
    [mask, !mask].into_iter().find(|value| value.leading_ones() + value.trailing_zeros() >= 32).map(u32::leading_ones)
}

/// Accepts "10.0.0.5/24", "10.0.0.5/255.255.255.0", "10.0.0.5 255.255.255.0" and an address alone.
pub fn parse_network(text: &str) -> Result<Network> {
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x{feff}]*/[\s\x{feff}]*|[\s\x{feff}]+").unwrap());
    let mut parts = SEPARATOR.split(js::trim(text));
    let (address, mask) = (parts.next().unwrap_or_default(), parts.next());
    if parts.next().is_some() {
        return Err(Error::new("Escribe una sola red, por ejemplo 192.168.1.10/24"));
    }
    let Address { version, value } = parse_address(address)?;
    let bits = version.bits();
    let mut prefix = bits;
    if let Some(mask) = mask {
        if (1..=3).contains(&mask.len()) && mask.bytes().all(|b| b.is_ascii_digit()) {
            prefix = mask.parse().unwrap_or(u32::MAX);
        } else {
            let length = if version == Version::V4 { parse_ipv4(mask).and_then(prefix_of_mask) } else { None };
            prefix = length.ok_or_else(|| {
                let expected = if version == Version::V4 { "un prefijo ni una máscara válida" } else { "un prefijo válido; IPv6 no usa máscaras" };
                Error::new(format!("«{mask}» no es {expected}"))
            })?;
        }
        if prefix > bits {
            return Err(Error::new(format!("El prefijo de IPv{} va de 0 a {bits}", version.number())));
        }
    }
    Ok(network_of(version, value, prefix))
}

/// Ones where the address belongs to the host.
fn host_mask(version: Version, prefix: u32) -> u128 {
    match version.bits() - prefix {
        128 => u128::MAX,
        bits => (1 << bits) - 1,
    }
}

fn network_of(version: Version, address: u128, prefix: u32) -> Network {
    let host = host_mask(version, prefix);
    Network { version, address, prefix, first: address & !host, last: address | host }
}

fn groups_of(value: u128) -> [u16; 8] {
    std::array::from_fn(|i| (value >> (112 - 16 * i)) as u16)
}

pub fn format_address(version: Version, value: u128) -> String {
    if version == Version::V4 {
        return (value as u32).to_be_bytes().map(|byte| byte.to_string()).join(".");
    }
    if value >> 32 == 0xffff {
        return format!("::ffff:{}", format_address(Version::V4, value & 0xffff_ffff));
    }
    // RFC 5952: lower case, no leading zeros, and "::" for the longest run of two or more zeros.
    let groups = groups_of(value);
    let mut best = (0, 1);
    for start in 0..8 {
        let length = groups[start..].iter().take_while(|&&group| group == 0).count();
        if length > best.1 {
            best = (start, length);
        }
    }
    let join = |groups: &[u16]| groups.iter().map(|group| format!("{group:x}")).collect::<Vec<_>>().join(":");
    match best {
        (_, 1) => join(&groups),
        (start, length) => format!("{}::{}", join(&groups[..start]), join(&groups[start + length..])),
    }
}

pub fn expand_ipv6(value: u128) -> String {
    groups_of(value).map(|group| format!("{group:04x}")).join(":")
}

/// Name of the zone for PTR records of the address.
pub fn reverse_name(version: Version, value: u128) -> String {
    if version == Version::V4 {
        let mut bytes = (value as u32).to_be_bytes();
        bytes.reverse();
        return format!("{}.in-addr.arpa", bytes.map(|byte| byte.to_string()).join("."));
    }
    let digits: Vec<String> = (0..32).map(|at| format!("{:x}", value >> (at * 4) & 15)).collect();
    format!("{}.ip6.arpa", digits.join("."))
}

/// Blocks with a special use, from the IANA registries. The first match wins.
const SPECIAL: &[(&str, &str)] = &[
    ("10.0.0.0/8", "Privada"),
    ("172.16.0.0/12", "Privada"),
    ("192.168.0.0/16", "Privada"),
    ("127.0.0.0/8", "Este mismo equipo (loopback)"),
    ("169.254.0.0/16", "Local de enlace: suele indicar que falló DHCP"),
    ("100.64.0.0/10", "Compartida por el proveedor (CGNAT)"),
    ("192.0.2.0/24", "Para documentación"),
    ("198.51.100.0/24", "Para documentación"),
    ("203.0.113.0/24", "Para documentación"),
    ("198.18.0.0/15", "Para pruebas de rendimiento"),
    ("192.0.0.0/24", "Reservada para protocolos"),
    ("224.0.0.0/4", "Multicast"),
    ("255.255.255.255/32", "Difusión limitada"),
    ("240.0.0.0/4", "Reservada"),
    ("0.0.0.0/8", "Esta red (0.0.0.0 significa «cualquiera»)"),
    ("::1/128", "Este mismo equipo (loopback)"),
    ("::/128", "Sin especificar («cualquiera»)"),
    ("::ffff:0:0/96", "IPv4 escrita como IPv6"),
    ("64:ff9b::/96", "Traducción a IPv4 (NAT64)"),
    ("fc00::/7", "Privada (ULA)"),
    ("fe80::/10", "Local de enlace"),
    ("ff00::/8", "Multicast"),
    ("2001:db8::/32", "Para documentación"),
    ("3fff::/20", "Para documentación"),
    ("2002::/16", "Túnel 6to4"),
    ("2001::/32", "Túnel Teredo"),
    ("100::/64", "Se descarta"),
    ("2000::/3", "Pública"),
];

pub fn describe_address(address: Address) -> &'static str {
    let found = SPECIAL.iter().find(|(block, _)| parse_network(block).is_ok_and(|network| contains(&network, address)));
    found.map_or(if address.version == Version::V4 { "Pública" } else { "Reservada" }, |(_, name)| name)
}

pub fn contains(network: &Network, address: Address) -> bool {
    network.version == address.version && (network.first..=network.last).contains(&address.value)
}

pub fn cidr(network: &Network) -> String {
    format!("{}/{}", format_address(network.version, network.first), network.prefix)
}

fn power_of_two(exponent: u32) -> String {
    (BigUint::from(1u32) << exponent).to_string()
}

/// Label and value of each fact, in display order, and some notes.
pub fn describe_network(network: &Network) -> (Vec<(&'static str, String)>, Vec<&'static str>) {
    let Network { version, address, prefix, first, last } = *network;
    let bits = version.bits();
    let format = |value| format_address(version, value);
    let host_bits = bits - prefix;
    let host = host_mask(version, prefix);
    let mut notes = Vec::new();
    let mut rows = vec![("Red", cidr(network))];

    if version == Version::V4 {
        // Networks of one or two addresses have no network or broadcast address (RFC 3021).
        let has_ends = host_bits >= 2;
        let end = u128::from(has_ends);
        let total = host as u64 + 1;
        rows.push(("Máscara", format(!host & 0xffff_ffff)));
        rows.push(("Máscara inversa", format(host)));
        if has_ends {
            rows.push(("Difusión", format(last)));
        }
        if host_bits > 0 {
            rows.push(("Primer equipo", format(first + end)));
            rows.push(("Último equipo", format(last - end)));
        }
        rows.push(("Equipos posibles", group(if has_ends { total - 2 } else { total })));
        rows.push(("Direcciones", group(total)));
        match host_bits {
            1 => notes.push("Un /31 une dos equipos: las dos direcciones se usan y no hay difusión (RFC 3021)."),
            0 => notes.push("Un /32 es una sola dirección."),
            _ => {}
        }
    } else {
        if prefix < bits {
            rows.push(("Primera dirección", format(first)));
            rows.push(("Última dirección", format(last)));
        }
        let total = group_digits(&power_of_two(host_bits));
        rows.push(("Direcciones", if host_bits >= 40 { format!("2^{host_bits} ({total})") } else { total }));
        if prefix < 64 {
            let networks = 64 - prefix;
            rows.push(("Redes /64", if networks > 40 { format!("2^{networks}") } else { group(1 << networks) }));
        }
        match prefix {
            127 => notes.push("Un /127 une dos equipos y las dos direcciones se usan (RFC 6164)."),
            128 => notes.push("Un /128 es una sola dirección."),
            65..127 => notes.push("La configuración automática (SLAAC) necesita un /64."),
            _ => {}
        }
        if prefix <= 126 {
            notes.push("IPv6 no tiene dirección de difusión.");
        }
    }

    rows.push(("Dirección", format(address)));
    if version == Version::V6 {
        rows.push(("Completa", expand_ipv6(address)));
    }
    rows.push(("Tipo", describe_address(Address { version, value: address }).to_owned()));
    if version == Version::V4 {
        rows.push(("Binario", (address as u32).to_be_bytes().map(|byte| format!("{byte:08b}")).join(".")));
        rows.push(("Hexadecimal", format!("0x{address:08X}")));
    }
    rows.push(("Entero", address.to_string()));
    rows.push(("DNS inverso", reverse_name(version, address)));
    (rows, notes)
}

/// The first `limit` subnets with the given prefix, and the exponent of two of how many there are.
pub fn subnets(network: &Network, prefix: Option<u32>, limit: u32) -> Result<(Vec<Network>, u32)> {
    let bits = network.version.bits();
    let prefix = prefix.filter(|prefix| (network.prefix..=bits).contains(prefix));
    let prefix = prefix.ok_or_else(|| Error::new(format!("El prefijo nuevo debe estar entre {} y {bits}", network.prefix)))?;
    let exponent = prefix - network.prefix;
    let shown = if exponent < 32 { limit.min(1 << exponent) } else { limit };
    let size = host_mask(network.version, prefix).wrapping_add(1);
    let items = (0..shown).map(|i| network_of(network.version, network.first + u128::from(i).wrapping_mul(size), prefix));
    Ok((items.collect(), exponent))
}

const LIMIT: u32 = 256;

pub fn show(ui: &mut Ui) {
    ui.default_text("source", "192.168.1.10/24");
    let source = ui.text("source");
    let network = (!js::is_blank(&source)).then(|| parse_network(&source));
    ui.query("source", "Dirección o red").invalid(matches!(network, Some(Err(_)))).placeholder("10.0.0.5/24, 2001:db8::/48 o 10.0.0.5 255.255.255.0");
    let network = match network {
        None => return,
        Some(Err(error)) => {
            ui.error(&error, "");
            return;
        }
        Some(Ok(network)) => network,
    };
    let (rows, notes) = describe_network(&network);
    let rows = rows.into_iter().map(|(name, value)| vec![Cell::new(name).tone(Tone::Muted), Cell { copy: true, ..Cell::mono(value) }].into());
    ui.table("facts", &[], &[125.0, 1.0], rows.collect());
    notes.into_iter().for_each(|note| ui.note(note));

    let (candidate, split) = (ui.text("candidate"), ui.text("split"));
    let inside = (!js::is_blank(&candidate)).then(|| parse_address(&candidate).map(|address| contains(&network, address)));
    let split = js::trim(&split);
    let parts = (!split.is_empty()).then(|| subnets(&network, split.strip_prefix('/').unwrap_or(split).parse().ok(), LIMIT));
    ui.split(|ui| {
        let (message, tone) = match &inside {
            Some(Ok(true)) => ("Sí, está dentro", Tone::Accent),
            Some(Ok(false)) => ("No, está fuera", Tone::Danger),
            Some(Err(error)) => (error.message.as_str(), Tone::Normal),
            None => ("", Tone::Normal),
        };
        ui.query("candidate", &format!("¿Está dentro de {}?", cidr(&network))).placeholder("Otra dirección").invalid(matches!(inside, Some(Err(_)))).message(message, tone);
        let suggested = (network.prefix + 2).min(network.version.bits());
        let message = parts.as_ref().and_then(|parts| parts.as_ref().err()).map_or("", |error| error.message.as_str());
        ui.query("split", "Dividir en subredes").placeholder(&format!("Prefijo nuevo, por ejemplo {suggested}")).invalid(!message.is_empty()).message(message, Tone::Normal);
    });
    if let Some(Ok((items, exponent))) = parts {
        let total = group_digits(&power_of_two(exponent));
        let more = if exponent > LIMIT.ilog2() { format!("; se ven las primeras {LIMIT}") } else { String::new() };
        let list: Vec<String> = items.iter().map(cidr).collect();
        ui.output(&format!("{total} {}{more}", if exponent == 0 { "subred" } else { "subredes" }), list.join("\n")).id = "out:subnets".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn info(text: &str) -> Vec<(&'static str, String)> {
        describe_network(&parse_network(text).unwrap()).0
    }

    fn check(text: &str, expected: &[(&str, &str)]) {
        let rows = info(text);
        for (name, value) in expected {
            let found = rows.iter().find(|(known, _)| known == name).unwrap_or_else(|| panic!("{text}: no {name}"));
            assert_eq!(found.1, *value, "{text}: {name}");
        }
    }

    fn lacks(text: &str, name: &str) -> bool {
        info(text).iter().all(|(known, _)| *known != name)
    }

    #[test]
    fn writes_addresses_in_their_short_form() {
        for (text, expected) in [
            ("2001:0DB8:0000:0000:0000:0000:0000:0001", "2001:db8::1"),
            ("::", "::"),
            ("::1", "::1"),
            ("1::", "1::"),
            ("1:0:0:2:0:0:0:3", "1:0:0:2::3"),
            ("1:0:0:2:3:0:0:4", "1::2:3:0:0:4"),
            ("1:2:3:4:5:6:0:8", "1:2:3:4:5:6:0:8"),
            ("1:2:3:4:5:6:7::", "1:2:3:4:5:6:7:0"),
            ("::ffff:c0a8:0101", "::ffff:192.168.1.1"),
            ("64:ff9b::10.0.0.1", "64:ff9b::a00:1"),
            ("[fe80::1%eth0]", "fe80::1"),
            ("255.255.255.255", "255.255.255.255"),
        ] {
            let address = parse_address(text).unwrap();
            assert_eq!(format_address(address.version, address.value), expected);
        }
    }

    #[test]
    fn rejects_what_is_not_an_address() {
        for text in [
            "", "1.2.3", "1.2.3.256", "1.2.3.4.5", "01.2.3.4", "a.b.c.d", "1:2", ":::", "1::2::3", "12345::", "1:2:3:4:5:6:7:8:9", "1:2:3:4:5:6:7:8::", "::1.2.3", "1.2.3.-4", "1.2.3.+4", "+1::",
        ] {
            let message = parse_address(text).unwrap_err().message;
            assert!(message.contains("dirección IP") || message.contains("ceros a la izquierda"), "{text}: {message}");
        }
    }

    #[test]
    fn expands_and_reverses() {
        let value = |text| parse_address(text).unwrap().value;
        assert_eq!(expand_ipv6(value("2001:db8::1")), "2001:0db8:0000:0000:0000:0000:0000:0001");
        assert_eq!(reverse_name(Version::V4, value("192.0.2.5")), "5.2.0.192.in-addr.arpa");
        assert_eq!(
            reverse_name(Version::V6, value("2001:db8::567:89ab")),
            "b.a.9.8.7.6.5.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
        );
    }

    #[test]
    fn knows_the_special_blocks() {
        for (text, kind) in [
            ("172.31.0.1", "Privada"),
            ("172.32.0.1", "Pública"),
            ("100.127.0.1", "Compartida por el proveedor (CGNAT)"),
            ("8.8.8.8", "Pública"),
            ("fd00::1", "Privada (ULA)"),
            ("2a00::1", "Pública"),
            ("::1", "Este mismo equipo (loopback)"),
            ("::2", "Reservada"),
        ] {
            assert_eq!(describe_address(parse_address(text).unwrap()), kind, "{text}");
        }
        assert!(SPECIAL.iter().all(|(block, _)| parse_network(block).is_ok()));
    }

    #[test]
    fn describes_an_ordinary_ipv4_network() {
        check(
            "192.168.1.130/26",
            &[
                ("Red", "192.168.1.128/26"),
                ("Máscara", "255.255.255.192"),
                ("Máscara inversa", "0.0.0.63"),
                ("Difusión", "192.168.1.191"),
                ("Primer equipo", "192.168.1.129"),
                ("Último equipo", "192.168.1.190"),
                ("Equipos posibles", "62"),
                ("Direcciones", "64"),
                ("Binario", "11000000.10101000.00000001.10000010"),
                ("Hexadecimal", "0xC0A80182"),
                ("Entero", "3232235906"),
            ],
        );
    }

    #[test]
    fn handles_the_limits_of_ipv4() {
        check("10.0.0.1/31", &[("Red", "10.0.0.0/31"), ("Primer equipo", "10.0.0.0"), ("Último equipo", "10.0.0.1"), ("Equipos posibles", "2")]);
        assert!(lacks("10.0.0.1/31", "Difusión"));
        check("10.0.0.1/32", &[("Máscara", "255.255.255.255"), ("Equipos posibles", "1"), ("Direcciones", "1")]);
        assert!(lacks("10.0.0.1/32", "Primer equipo"));
        check("10.0.0.1/30", &[("Equipos posibles", "2"), ("Difusión", "10.0.0.3")]);
        check("1.2.3.4/0", &[("Red", "0.0.0.0/0"), ("Máscara", "0.0.0.0"), ("Difusión", "255.255.255.255"), ("Direcciones", "4.294.967.296")]);
        check("10.0.0.1", &[("Red", "10.0.0.1/32")]);
    }

    #[test]
    fn handles_ipv6() {
        check(
            "2001:db8:1:2::5/48",
            &[("Red", "2001:db8:1::/48"), ("Primera dirección", "2001:db8:1::"), ("Última dirección", "2001:db8:1:ffff:ffff:ffff:ffff:ffff"), ("Redes /64", "65.536")],
        );
        check("2001:db8::1/127", &[("Red", "2001:db8::/127"), ("Última dirección", "2001:db8::1"), ("Direcciones", "2")]);
        check("2001:db8::1/128", &[("Direcciones", "1")]);
        check("::/0", &[("Direcciones", "2^128 (340.282.366.920.938.463.463.374.607.431.768.211.456)")]);
        check("fe80::/10", &[("Redes /64", "2^54")]);
    }

    #[test]
    fn accepts_masks() {
        for text in ["10.1.2.3 255.255.0.0", "10.1.2.3/255.255.0.0", "10.1.2.3 / 16", "10.1.2.3 0.0.255.255"] {
            check(text, &[("Red", "10.1.0.0/16")]);
        }
        check("10.1.2.3/255.255.255.255", &[("Red", "10.1.2.3/32")]);
        check("10.1.2.3/0.0.0.0", &[("Red", "0.0.0.0/0")]);
    }

    #[test]
    fn rejects_what_is_not_a_network() {
        for text in ["10.0.0.0/33", "::/129", "10.0.0.0/255.0.255.0", "10.0.0.0/", "10.0.0.0/x", "::/ffff::", "10.0.0.0/8 x", "10.0.0.0/-1"] {
            assert!(parse_network(text).is_err(), "{text}");
        }
    }

    #[test]
    fn checks_whether_an_address_is_inside() {
        let network = parse_network("10.0.0.0/8").unwrap();
        for (text, inside) in [("10.255.255.255", true), ("11.0.0.0", false), ("::a00:1", false)] {
            assert_eq!(contains(&network, parse_address(text).unwrap()), inside);
        }
    }

    #[test]
    fn splits_into_subnets() {
        let (items, total) = subnets(&parse_network("192.168.0.0/24").unwrap(), Some(26), 3).unwrap();
        assert_eq!(items.iter().map(cidr).collect::<Vec<_>>(), ["192.168.0.0/26", "192.168.0.64/26", "192.168.0.128/26"]);
        assert_eq!(total, 2);
        assert_eq!(subnets(&parse_network("::/0").unwrap(), Some(128), 2).unwrap().1, 128);
        assert_eq!(subnets(&parse_network("::/0").unwrap(), Some(0), 2).unwrap().0.len(), 1);
        assert!(subnets(&parse_network("10.0.0.0/24").unwrap(), Some(23), 3).unwrap_err().message.contains("entre 24 y 32"));
    }

    #[test]
    fn shows_subnets_and_whether_an_address_is_inside() {
        let mut tool = Driver::new(show);
        tool.type_in("candidate", "192.168.1.77").type_in("split", "/26");
        assert_eq!(tool.view.find("candidate").unwrap().message, "Sí, está dentro");
        assert_eq!(tool.view.find("out:subnets").unwrap().label, "4 subredes");
        tool.type_in("split", "8");
        assert!(tool.view.find("split").unwrap().message.contains("entre 24 y 32"));
        tool.type_in("source", "x");
        assert!(tool.error().is_some());
    }
}
