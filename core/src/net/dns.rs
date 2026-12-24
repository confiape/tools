//! Questions to DNS servers. What comes back is not trusted: any length,
//! pointer or count in it can be a lie.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use super::{Stop, address};
use crate::error::{Error, Result};

const TRIES: u32 = 2;
/// What an answer over UDP can have, as recommended to avoid fragments.
const UDP_SIZE: u16 = 1232;
/// More than any real answer that a person wants to read.
const MAX_RECORDS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    A = 1,
    Ns = 2,
    Cname = 5,
    Soa = 6,
    Ptr = 12,
    Mx = 15,
    Txt = 16,
    Aaaa = 28,
}

impl Kind {
    pub const ALL: [Self; 8] = [Self::A, Self::Aaaa, Self::Cname, Self::Mx, Self::Txt, Self::Ns, Self::Soa, Self::Ptr];

    pub fn name(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Ns => "NS",
            Self::Cname => "CNAME",
            Self::Soa => "SOA",
            Self::Ptr => "PTR",
            Self::Mx => "MX",
            Self::Txt => "TXT",
            Self::Aaaa => "AAAA",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub kind: Kind,
    pub ttl: u32,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// 0 is good, 3 is that the name does not exist.
    pub code: u8,
    /// It did not fit in one packet.
    pub is_cut: bool,
    pub records: Vec<Record>,
}

/// Name with which the owner of an address is asked for.
pub fn reverse_name(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, d] = ip.octets();
            format!("{d}.{c}.{b}.{a}.in-addr.arpa")
        }
        IpAddr::V6(ip) => {
            let digits: String = ip.octets().iter().rev().flat_map(|byte| [byte & 15, byte >> 4]).map(|digit| format!("{digit:x}.")).collect();
            digits + "ip6.arpa"
        }
    }
}

fn encode_name(name: &str, out: &mut Vec<u8>) -> Option<()> {
    let start = out.len();
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    (out.len() - start <= 255).then_some(())
}

fn encode_query(id: u16, name: &str, kind: Kind) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&id.to_be_bytes());
    // Wants recursion. One question, and one record at the end with the size that fits.
    out.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 1]);
    encode_name(name, &mut out)?;
    out.extend_from_slice(&[0, kind as u8, 0, 1]);
    out.extend_from_slice(&[0, 0, 41]);
    out.extend_from_slice(&UDP_SIZE.to_be_bytes());
    out.extend_from_slice(&[0; 6]);
    Some(out)
}

struct Reader<'a> {
    message: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let bytes = self.message.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(bytes)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|bytes| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Names can point to an earlier part of the message. Only going back means that it always ends.
    fn name(&mut self) -> Option<String> {
        let mut text = String::new();
        let mut length = 0;
        let mut after = None;
        let mut limit = self.at;
        loop {
            let size = self.u8()?;
            match size >> 6 {
                0 if size == 0 => break,
                0 => {
                    length += usize::from(size) + 1;
                    if length > 255 {
                        return None;
                    }
                    for &byte in self.take(usize::from(size))? {
                        match byte {
                            b'.' | b'\\' => text.extend(['\\', byte as char]),
                            0x21..=0x7e => text.push(byte as char),
                            _ => text.push_str(&format!("\\{byte:03}")),
                        }
                    }
                    text.push('.');
                }
                3 => {
                    let target = usize::from(size & 0x3f) << 8 | usize::from(self.u8()?);
                    if target >= limit {
                        return None;
                    }
                    after.get_or_insert(self.at);
                    limit = target;
                    self.at = target;
                }
                _ => return None,
            }
        }
        if let Some(after) = after {
            self.at = after;
        }
        if text.len() > 1 {
            text.pop();
        }
        Some(if text.is_empty() { ".".into() } else { text })
    }
}

fn read_data(reader: &mut Reader, kind: Kind, length: usize) -> Option<String> {
    let end = reader.at.checked_add(length).filter(|&end| end <= reader.message.len())?;
    let data = match kind {
        Kind::A => Ipv4Addr::from(<[u8; 4]>::try_from(reader.take(length)?).ok()?).to_string(),
        Kind::Aaaa => Ipv6Addr::from(<[u8; 16]>::try_from(reader.take(length)?).ok()?).to_string(),
        Kind::Ns | Kind::Cname | Kind::Ptr => reader.name()?,
        Kind::Mx => format!("{} {}", reader.u16()?, reader.name()?),
        Kind::Soa => {
            let (server, mail) = (reader.name()?, reader.name()?);
            let numbers: Option<Vec<String>> = (0..5).map(|_| reader.u32().map(|number| number.to_string())).collect();
            format!("{server} {mail} {}", numbers?.join(" "))
        }
        Kind::Txt => {
            let mut bytes = Vec::with_capacity(length);
            while reader.at < end {
                let size = reader.u8()?;
                bytes.extend_from_slice(reader.take(usize::from(size))?);
            }
            // Pieces of one text. It must not be able to alter the screen.
            String::from_utf8_lossy(&bytes).chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).collect()
        }
    };
    (reader.at == end).then_some(data)
}

/// Reads an answer to that question. None is that it is not one, or that it is broken.
fn decode(message: &[u8], id: u16, question: &str, kind: Kind) -> Option<Answer> {
    let mut reader = Reader { message, at: 0 };
    let (their_id, flags) = (reader.u16()?, reader.u16()?);
    let counts = [reader.u16()?, reader.u16()?];
    reader.take(4)?;
    if their_id != id || flags & 0x8000 == 0 || counts[0] > 1 {
        return None;
    }
    if counts[0] == 1 {
        let name = reader.name()?;
        let same = name.eq_ignore_ascii_case(question.trim_end_matches('.')) && reader.u16()? == kind as u16 && reader.u16()? == 1;
        if !same {
            return None;
        }
    }
    let is_cut = flags & 0x0200 != 0;
    let mut records = Vec::new();
    for _ in 0..usize::from(counts[1]).min(MAX_RECORDS) {
        let record = read_record(&mut reader);
        match record {
            Some(Some(record)) => records.push(record),
            Some(None) => {}
            // Some servers cut in the middle of one.
            None if is_cut => break,
            None => return None,
        }
    }
    Some(Answer { code: (flags & 15) as u8, is_cut, records })
}

/// The inner None is a type that is not shown.
fn read_record(reader: &mut Reader) -> Option<Option<Record>> {
    let name = reader.name()?;
    let (code, class, ttl, length) = (reader.u16()?, reader.u16()?, reader.u32()?, usize::from(reader.u16()?));
    match Kind::ALL.into_iter().find(|&kind| kind as u16 == code).filter(|_| class == 1) {
        Some(kind) => read_data(reader, kind, length).map(|data| Some(Record { name, kind, ttl, data })),
        None => reader.take(length).map(|_| None),
    }
}

fn random_id() -> u16 {
    let mut bytes = [0; 2];
    // If the system cannot give random numbers, there are bigger problems than this.
    let _ = aws_lc_rs::rand::fill(&mut bytes);
    u16::from_be_bytes(bytes)
}

/// Asks one server. `timeout` is for each try.
pub fn ask(server: SocketAddr, name: &str, kind: Kind, timeout: Duration, stop: &Stop) -> Result<Answer> {
    let id = random_id();
    let query = encode_query(id, name, kind).ok_or_else(|| Error::new(format!("«{name}» es demasiado largo para un nombre")))?;
    let mut last = Error::new(format!("El servidor {} no responde", server.ip()));
    for _ in 0..TRIES {
        match ask_udp(server, &query, id, name, kind, timeout, stop) {
            Ok(Some(answer)) if !answer.is_cut => return Ok(answer),
            // The cut one is better than none.
            Ok(Some(answer)) => return Ok(ask_tcp(server, &query, id, name, kind, timeout).unwrap_or(answer)),
            Ok(None) => {}
            Err(error) => last = Error::new(format!("No se pudo preguntar a {}. {}", server.ip(), address::explain(&error))),
        }
        if stop.is_set() {
            return Err(Error::new("Cancelado"));
        }
    }
    Err(last)
}

fn ask_udp(server: SocketAddr, query: &[u8], id: u16, name: &str, kind: Kind, timeout: Duration, stop: &Stop) -> std::io::Result<Option<Answer>> {
    let any: IpAddr = if server.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
    let socket = UdpSocket::bind((any, 0))?;
    // Only what this server sends arrives, and also its refusals.
    socket.connect(server)?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    socket.send(query)?;
    let end = Instant::now() + timeout;
    let mut buffer = [0; 4096];
    while Instant::now() < end && !stop.is_set() {
        match socket.recv(&mut buffer) {
            Ok(size) => {
                // Anything else could be from someone else trying to answer first.
                if let Some(answer) = decode(&buffer[..size], id, name, kind) {
                    return Ok(Some(answer));
                }
            }
            Err(error) if is_wait(&error) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

pub(crate) fn is_wait(error: &std::io::Error) -> bool {
    matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted)
}

fn ask_tcp(server: SocketAddr, query: &[u8], id: u16, name: &str, kind: Kind, timeout: Duration) -> Option<Answer> {
    let mut stream = TcpStream::connect_timeout(&server, timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    let mut packet = (query.len() as u16).to_be_bytes().to_vec();
    packet.extend_from_slice(query);
    stream.write_all(&packet).ok()?;
    let mut size = [0; 2];
    stream.read_exact(&mut size).ok()?;
    let mut message = Vec::new();
    // At most 64 KB, and only what really comes.
    stream.take(u64::from(u16::from_be_bytes(size))).read_to_end(&mut message).ok()?;
    decode(&message, id, name, kind)
}

/// "nameserver 1.1.1.1" in the configuration of Unix.
#[cfg_attr(any(windows, target_os = "android"), allow(dead_code))]
fn read_resolv_conf(text: &str) -> Vec<IpAddr> {
    let value = |line: &str| line.trim().strip_prefix("nameserver")?.split_whitespace().next()?.split('%').next()?.parse().ok();
    text.lines().filter_map(value).collect()
}

/// Servers that the system uses. On Android only the platform knows them.
#[cfg(all(unix, not(target_os = "android")))]
pub fn system_servers() -> Vec<IpAddr> {
    std::fs::read_to_string("/etc/resolv.conf").map(|text| read_resolv_conf(&text)).unwrap_or_default()
}

#[cfg(target_os = "android")]
pub fn system_servers() -> Vec<IpAddr> {
    Vec::new()
}

#[cfg(windows)]
pub fn system_servers() -> Vec<IpAddr> {
    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::IpHelper::{GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

    let mut size: u32 = 32 * 1024;
    let mut buffer: Vec<u64> = Vec::new();
    for _ in 0..4 {
        buffer = vec![0; size as usize / 8 + 1];
        // SAFETY: the buffer has at least `size` bytes, aligned for these structures.
        let result = unsafe { GetAdaptersAddresses(AF_UNSPEC as u32, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, std::ptr::null(), buffer.as_mut_ptr().cast(), &mut size) };
        match result {
            0 => break,
            ERROR_BUFFER_OVERFLOW => buffer.clear(),
            _ => return Vec::new(),
        }
    }
    if buffer.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u32, IpAddr)> = Vec::new();
    let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: Windows filled the lists, which end in null and live inside the buffer.
    unsafe {
        while !adapter.is_null() {
            let here = &*adapter;
            let mut server = if here.OperStatus == IfOperStatusUp { here.FirstDnsServerAddress } else { std::ptr::null_mut() };
            while !server.is_null() {
                let socket = (*server).Address.lpSockaddr;
                let ip = match (*socket).sa_family {
                    AF_INET => Some(IpAddr::V4(u32::from_be((*socket.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr).into())),
                    AF_INET6 => Some(IpAddr::V6((*socket.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte.into())),
                    _ => None,
                };
                // Windows fills in these when there is none.
                let is_filler = |ip: &IpAddr| matches!(ip, IpAddr::V6(ip) if ip.segments()[..3] == [0xfec0, 0, 0]);
                found.extend(ip.filter(|ip| !is_filler(ip)).map(|ip| (here.Ipv4Metric, ip)));
                server = (*server).Next;
            }
            adapter = here.Next;
        }
    }
    found.sort_by_key(|(metric, _)| *metric);
    let mut servers: Vec<IpAddr> = Vec::new();
    for (_, ip) in found {
        if !servers.contains(&ip) {
            servers.push(ip);
        }
    }
    servers
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Server on loopback, for UDP and TCP, that answers with what `answer` makes of each question.
    pub fn serve(answer: impl Fn(&[u8], bool) -> Vec<u8> + Send + Sync + 'static) -> SocketAddr {
        // The number that is free for TCP can be taken for UDP.
        let (tcp, udp, address) = std::iter::repeat_with(|| {
            let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = tcp.local_addr().unwrap();
            UdpSocket::bind(address).ok().map(|udp| (tcp, udp, address))
        })
        .flatten()
        .next()
        .unwrap();
        let answer = std::sync::Arc::new(answer);
        let other = answer.clone();
        std::thread::spawn(move || {
            let mut buffer = [0; 1500];
            while let Ok((size, from)) = udp.recv_from(&mut buffer) {
                udp.send_to(&answer(&buffer[..size], false), from).unwrap();
            }
        });
        std::thread::spawn(move || {
            for stream in tcp.incoming() {
                let mut stream = stream.unwrap();
                let mut size = [0; 2];
                stream.read_exact(&mut size).unwrap();
                let mut query = vec![0; u16::from_be_bytes(size).into()];
                stream.read_exact(&mut query).unwrap();
                let message = other(&query, true);
                stream.write_all(&(message.len() as u16).to_be_bytes()).unwrap();
                let _ = stream.write_all(&message);
            }
        });
        address
    }

    /// Answer to `query` with records of (type, data), whose name points to the question.
    pub fn reply(query: &[u8], flags: u16, records: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let end = 12 + query[12..].iter().position(|&byte| byte == 0).unwrap() + 5;
        let mut out = query[..2].to_vec();
        out.extend_from_slice(&(0x8180 | flags).to_be_bytes());
        out.extend_from_slice(&[0, 1, 0, records.len() as u8, 0, 0, 0, 0]);
        out.extend_from_slice(&query[12..end]);
        for (kind, data) in records {
            out.extend_from_slice(&[0xc0, 12]);
            out.extend_from_slice(&kind.to_be_bytes());
            out.extend_from_slice(&[0, 1, 0, 0, 1, 44]);
            out.extend_from_slice(&(data.len() as u16).to_be_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    const WAIT: Duration = Duration::from_millis(400);

    fn answer_of(kind: Kind, records: Vec<(u16, Vec<u8>)>) -> Result<Answer> {
        let server = serve(move |query, _| reply(query, 0, &records));
        ask(server, "Example.com", kind, WAIT, &Stop::default())
    }

    #[test]
    fn reads_every_kind() {
        let mail = b"\x00\x0a\x04mail\xc0\x0c".to_vec();
        let mut soa = b"\x02ns\xc0\x0c\x05admin\xc0\x0c".to_vec();
        for number in [2024u32, 7200, 900, 1_209_600, 86400] {
            soa.extend_from_slice(&number.to_be_bytes());
        }
        for (kind, data, text) in [
            (Kind::A, vec![1, 2, 3, 4], "1.2.3.4"),
            (Kind::Aaaa, Ipv6Addr::LOCALHOST.octets().to_vec(), "::1"),
            (Kind::Cname, b"\x01a\x01b\x00".to_vec(), "a.b"),
            (Kind::Ns, b"\x00".to_vec(), "."),
            (Kind::Mx, mail, "10 mail.Example.com"),
            (Kind::Txt, b"\x03v=1\x05 \xc3\xb1\n;".to_vec(), "v=1 ñ\u{fffd};"),
            (Kind::Soa, soa, "ns.Example.com admin.Example.com 2024 7200 900 1209600 86400"),
        ] {
            let answer = answer_of(kind, vec![(kind as u16, data), (99, vec![1; 9])]).unwrap();
            let record = Record { name: "Example.com".into(), kind, ttl: 300, data: text.into() };
            assert_eq!(answer.records, [record]);
        }
    }

    #[test]
    fn rejects_malformed_answers() {
        for (kind, data) in [
            (Kind::A, vec![1, 2, 3]),
            (Kind::Aaaa, vec![0; 17]),
            (Kind::Txt, vec![200, b'a']),
            (Kind::Mx, vec![0]),
            // Points to itself, to what comes after, and beyond the end.
            (Kind::Cname, vec![0xc0, 41]),
            (Kind::Cname, vec![0xc0, 42]),
            (Kind::Cname, vec![0xff, 0xff]),
            (Kind::Cname, vec![0x80, 0]),
            // The data has more than the name.
            (Kind::Cname, vec![1, b'a', 0, 7]),
            (Kind::Soa, b"\x00\x00\x00\x00".to_vec()),
        ] {
            assert!(answer_of(kind, vec![(kind as u16, data.clone())]).is_err(), "{kind:?} {data:?}");
        }
    }

    #[test]
    fn never_fails_with_random_bytes() {
        let mut query = encode_query(7, "a.example.com", Kind::Txt).unwrap();
        query[2] = 0x81;
        let good = reply(&query, 0, &[(16, b"\x03abc".to_vec()), (5, b"\x01x\xc0\x0c".to_vec()), (6, vec![0; 22])]);
        assert_eq!(decode(&good, 7, "a.example.com", Kind::Txt).unwrap().records.len(), 3);
        let mut state = 12345u32;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as usize
        };
        for _ in 0..200_000 {
            let mut bad = good.clone();
            for _ in 0..random() % 4 + 1 {
                let at = random() % bad.len();
                bad[at] = random() as u8;
            }
            bad.truncate(random() % (bad.len() + 1));
            let _ = decode(&bad, 7, "a.example.com", Kind::Txt);
        }
    }

    #[test]
    fn ignores_answers_to_other_questions() {
        for spoil in [|m: &mut Vec<u8>| m[0] ^= 1, |m: &mut Vec<u8>| m[13] = b'x', |m: &mut Vec<u8>| m[2] = 1] {
            let server = serve(move |query, _| {
                let mut message = reply(query, 0, &[(1, vec![6, 6, 6, 6])]);
                spoil(&mut message);
                message
            });
            assert!(ask(server, "example.com", Kind::A, Duration::from_millis(150), &Stop::default()).is_err());
        }
    }

    #[test]
    fn asks_over_tcp_what_does_not_fit() {
        let server = serve(|query, is_tcp| if is_tcp { reply(query, 0, &[(16, vec![1, b'a']), (16, vec![1, b'b'])]) } else { reply(query, 0x0200, &[]) });
        let answer = ask(server, "example.com", Kind::Txt, WAIT, &Stop::default()).unwrap();
        assert_eq!((answer.is_cut, answer.records.len()), (false, 2));
        assert_eq!(answer_of(Kind::A, vec![]).unwrap().records, []);
        let server = serve(|query, _| reply(query, 3, &[]));
        assert_eq!(ask(server, "example.com", Kind::A, WAIT, &Stop::default()).unwrap().code, 3);
    }

    #[test]
    fn makes_names() {
        assert_eq!(reverse_name("8.8.4.1".parse().unwrap()), "1.4.8.8.in-addr.arpa");
        assert!(reverse_name("2001:db8::1".parse().unwrap()).starts_with("1.0.0.0.") && reverse_name("2001:db8::1".parse().unwrap()).ends_with(".8.b.d.0.1.0.0.2.ip6.arpa"));
        assert!(encode_query(1, &"a.".repeat(130), Kind::A).is_none() && encode_query(1, "a..b", Kind::A).is_none());
        assert_eq!(read_resolv_conf("# x\nnameserver 127.0.0.53\n nameserver fe80::1%eth0 \noptions edns0\nnameserver x"), ["127.0.0.53".parse::<IpAddr>().unwrap(), "fe80::1".parse().unwrap()]);
    }
}
