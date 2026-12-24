//! Ping and traceroute, without administrator rights: Linux and Android have
//! sockets for it, and Windows has functions. If Linux has them turned off,
//! the command of the system does it.

use std::io;
use std::net::IpAddr;
use std::time::Duration;

use super::Stop;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reply {
    /// It answered. The number is how many more jumps the answer could have made.
    Echo { time: Duration, left: Option<u8> },
    /// This router dropped it, since it ran out of jumps.
    Expired { from: IpAddr, time: Duration },
    /// This router, or this device, says that there is no way.
    Unreachable { from: Option<IpAddr> },
    Silent,
}

/// Whether there is something for the way with each jump.
pub const HAS_TRACE: bool = !cfg!(target_os = "android");
pub const MAX_JUMPS: u8 = 30;

#[cfg(unix)]
pub use unix::{Pinger, sweep};
#[cfg(windows)]
pub use windows::{Pinger, sweep};

/// Summary of a series.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub sent: u32,
    pub times: Vec<Duration>,
}

impl Totals {
    pub fn add(&mut self, reply: &Reply) {
        self.sent += 1;
        if let Reply::Echo { time, .. } = reply {
            self.times.push(*time);
        }
    }

    /// Percentage without an answer.
    pub fn lost(&self) -> u32 {
        (self.times.len() as u32 * 100).checked_div(self.sent).map_or(0, |got| 100 - got)
    }

    /// Shortest, average and longest.
    pub fn range(&self) -> Option<[Duration; 3]> {
        let count = u32::try_from(self.times.len()).ok().filter(|&count| count > 0)?;
        Some([*self.times.iter().min()?, self.times.iter().sum::<Duration>() / count, *self.times.iter().max()?])
    }
}

#[cfg(unix)]
mod unix {
    use std::collections::HashSet;
    use std::io::Read;
    use std::mem::{size_of, zeroed};
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::os::fd::AsRawFd;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use socket2::{Domain, Protocol, SockAddr, Socket, Type};

    use super::*;

    // Both Linux and Android have these.
    const EE_ICMP: u8 = 2;
    const EE_ICMP6: u8 = 3;
    const TIME_EXCEEDED: u8 = 11;
    const TIME_EXCEEDED_6: u8 = 3;

    const NOT_ALLOWED: &str = "Este sistema no deja que las aplicaciones hagan ping";

    pub struct Pinger {
        ip: IpAddr,
        /// Without it, the command of the system is used.
        socket: Option<Socket>,
        number: u16,
    }

    fn open(is_v6: bool) -> io::Result<Socket> {
        let (domain, protocol) = if is_v6 { (Domain::IPV6, Protocol::ICMPV6) } else { (Domain::IPV4, Protocol::ICMPV4) };
        let socket = Socket::new(domain, Type::DGRAM, Some(protocol))?;
        socket.set_nonblocking(true)?;
        Ok(socket)
    }

    fn set(socket: &Socket, level: i32, name: i32) -> io::Result<()> {
        let on: libc::c_int = 1;
        // SAFETY: the value is an int, and its size is given.
        let result = unsafe { libc::setsockopt(socket.as_raw_fd(), level, name, (&raw const on).cast(), size_of::<libc::c_int>() as u32) };
        if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    /// The system fills in the identifier and the checksum.
    fn echo(is_v6: bool, number: u16) -> Vec<u8> {
        let mut packet = vec![if is_v6 { 128 } else { 8 }, 0, 0, 0, 0, 0];
        packet.extend_from_slice(&number.to_be_bytes());
        packet.extend_from_slice(b"tools-slint ping 0123456789abcdef0123456789abcdef");
        if !is_v6 {
            let sum = packet.chunks(2).map(|pair| u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0))).sum::<u32>();
            let sum = (sum & 0xffff) + (sum >> 16);
            let sum = !((sum & 0xffff) + (sum >> 16)) as u16;
            packet[2..4].copy_from_slice(&sum.to_be_bytes());
        }
        packet
    }

    /// Waits for something to read, or for an error.
    fn wait(socket: &Socket, time: Duration) -> bool {
        let mut poll = libc::pollfd { fd: socket.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one structure, which lives until the call returns.
        unsafe { libc::poll(&mut poll, 1, time.as_millis().max(1) as i32) > 0 }
    }

    struct Message {
        bytes: Vec<u8>,
        jumps: Option<u8>,
        error: Option<(libc::sock_extended_err, Option<IpAddr>)>,
    }

    fn receive(socket: &Socket, is_v6: bool, flags: libc::c_int) -> io::Result<Message> {
        let mut bytes = [0u8; 1500];
        // Aligned as the headers inside need.
        let mut control = [0u64; 64];
        // SAFETY: a structure of numbers and pointers, for which zero is valid.
        let mut header: libc::msghdr = unsafe { zeroed() };
        let mut part = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: bytes.len() };
        header.msg_iov = &mut part;
        header.msg_iovlen = 1;
        header.msg_control = control.as_mut_ptr().cast();
        header.msg_controllen = size_of::<[u64; 64]>() as _;
        // SAFETY: the buffers in the header outlive the call, with their sizes.
        let size = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut header, flags) };
        if size < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut message = Message { bytes: bytes[..size as usize].to_vec(), jumps: None, error: None };
        let (level, jumps, errors) = if is_v6 { (libc::IPPROTO_IPV6, libc::IPV6_HOPLIMIT, libc::IPV6_RECVERR) } else { (libc::IPPROTO_IP, libc::IP_TTL, libc::IP_RECVERR) };
        // SAFETY: the system wrote these headers in `control`, and the macros keep inside of it.
        // Each value is read, without needing alignment, only if there is room for it.
        unsafe {
            let mut at = libc::CMSG_FIRSTHDR(&header);
            while !at.is_null() {
                let (here, data) = (&*at, libc::CMSG_DATA(at));
                let length = here.cmsg_len - (data as usize - at as usize);
                if here.cmsg_level == level && here.cmsg_type == jumps && length >= size_of::<libc::c_int>() {
                    message.jumps = u8::try_from(data.cast::<libc::c_int>().read_unaligned()).ok();
                } else if here.cmsg_level == level && here.cmsg_type == errors && length >= size_of::<libc::sock_extended_err>() {
                    let error = data.cast::<libc::sock_extended_err>().read_unaligned();
                    let address = data.add(size_of::<libc::sock_extended_err>());
                    let left = length - size_of::<libc::sock_extended_err>();
                    let family = if left >= 2 { i32::from(address.cast::<libc::sa_family_t>().read_unaligned()) } else { 0 };
                    let from = match family {
                        libc::AF_INET if left >= size_of::<libc::sockaddr_in>() => {
                            let address = address.cast::<libc::sockaddr_in>().read_unaligned();
                            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr))))
                        }
                        libc::AF_INET6 if left >= size_of::<libc::sockaddr_in6>() => {
                            let address = address.cast::<libc::sockaddr_in6>().read_unaligned();
                            Some(IpAddr::V6(Ipv6Addr::from(address.sin6_addr.s6_addr)))
                        }
                        _ => None,
                    };
                    message.error = Some((error, from));
                }
                at = libc::CMSG_NXTHDR(&header, at);
            }
        }
        Ok(message)
    }

    fn number_of(bytes: &[u8]) -> Option<u16> {
        bytes.get(6..8).map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
    }

    impl Pinger {
        pub fn new(ip: IpAddr) -> io::Result<Self> {
            let ip = ip.to_canonical();
            let socket = open(ip.is_ipv6()).and_then(|socket| {
                if ip.is_ipv6() {
                    set(&socket, libc::IPPROTO_IPV6, libc::IPV6_RECVERR)?;
                    set(&socket, libc::IPPROTO_IPV6, libc::IPV6_RECVHOPLIMIT)?;
                } else {
                    set(&socket, libc::IPPROTO_IP, libc::IP_RECVERR)?;
                    set(&socket, libc::IPPROTO_IP, libc::IP_RECVTTL)?;
                }
                Ok(socket)
            });
            Ok(Self { ip, socket: socket.ok(), number: 0 })
        }

        #[cfg(test)]
        pub fn with_command(ip: IpAddr) -> Self {
            Self { ip, socket: None, number: 0 }
        }

        /// Sends one and waits for what comes back. `jumps` limits how far it goes.
        pub fn ping(&mut self, jumps: Option<u8>, timeout: Duration, stop: &Stop) -> io::Result<Reply> {
            let Some(socket) = &self.socket else { return ping_command(self.ip, jumps, timeout, stop) };
            self.number = self.number.wrapping_add(1);
            let is_v6 = self.ip.is_ipv6();
            if let Some(jumps) = jumps {
                if is_v6 { socket.set_unicast_hops_v6(jumps.into())? } else { socket.set_ttl_v4(jumps.into())? };
            }
            let start = Instant::now();
            // An error of a previous one comes out here, and once. The next try sends.
            let target = SockAddr::from(SocketAddr::new(self.ip, 0));
            let packet = echo(is_v6, self.number);
            if socket.send_to(&packet, &target).is_err() {
                while receive(socket, is_v6, libc::MSG_ERRQUEUE).is_ok() {}
                match socket.send_to(&packet, &target) {
                    Ok(_) => {}
                    Err(error) if matches!(error.kind(), io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable) => return Ok(Reply::Unreachable { from: None }),
                    Err(error) => return Err(error),
                }
            }
            while !stop.is_set() {
                let left = timeout.saturating_sub(start.elapsed());
                if left.is_zero() {
                    break;
                }
                if !wait(socket, left.min(Duration::from_millis(100))) {
                    continue;
                }
                let time = start.elapsed();
                while let Ok(message) = receive(socket, is_v6, libc::MSG_ERRQUEUE) {
                    let Some((error, from)) = message.error else { continue };
                    if number_of(&message.bytes).is_some_and(|number| number != self.number) {
                        continue;
                    }
                    let is_expired = match error.ee_origin {
                        EE_ICMP => error.ee_type == TIME_EXCEEDED,
                        EE_ICMP6 => error.ee_type == TIME_EXCEEDED_6,
                        _ => false,
                    };
                    return Ok(match from {
                        Some(from) if is_expired => Reply::Expired { from, time },
                        from => Reply::Unreachable { from },
                    });
                }
                while let Ok(message) = receive(socket, is_v6, 0) {
                    if number_of(&message.bytes) == Some(self.number) && matches!(message.bytes[0], 0 | 129) {
                        return Ok(Reply::Echo { time, left: message.jumps });
                    }
                }
            }
            Ok(Reply::Silent)
        }
    }

    /// Asks many addresses with one packet each, slowly, and tells who answers. False
    /// is that it is not possible here.
    pub fn sweep(ips: &[Ipv4Addr], stop: &Stop, found: &mut dyn FnMut(Ipv4Addr, Duration)) -> bool {
        const PAUSE: Duration = Duration::from_millis(8);
        const LAST: Duration = Duration::from_millis(1200);
        let Ok(socket) = open(false) else { return false };
        let mut known = HashSet::new();
        let mut sent = Vec::with_capacity(ips.len());
        let mut listen = |time: Duration, sent: &[Instant]| {
            let end = Instant::now() + time;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() || stop.is_set() {
                    break;
                }
                if !wait(&socket, left.min(Duration::from_millis(100))) {
                    continue;
                }
                let mut buffer = [std::mem::MaybeUninit::uninit(); 1500];
                let Ok((size, from)) = socket.recv_from(&mut buffer) else { continue };
                // SAFETY: the system wrote the first `size` bytes.
                let bytes: Vec<u8> = buffer[..size].iter().map(|byte| unsafe { byte.assume_init() }).collect();
                let Some(from) = from.as_socket_ipv4().map(|from| *from.ip()) else { continue };
                let start = number_of(&bytes).and_then(|number| sent.get(usize::from(number)));
                if let Some(start) = start
                    && bytes[0] == 0
                    && ips.contains(&from)
                    && known.insert(from)
                {
                    found(from, start.elapsed());
                }
            }
        };
        for (at, ip) in ips.iter().enumerate() {
            if stop.is_set() {
                return true;
            }
            sent.push(Instant::now());
            let _ = socket.send_to(&echo(false, at as u16), &SockAddr::from(SocketAddr::from((*ip, 0))));
            listen(PAUSE, &sent);
        }
        listen(LAST, &sent);
        true
    }

    /// One packet with the command of the system.
    fn ping_command(ip: IpAddr, jumps: Option<u8>, timeout: Duration, stop: &Stop) -> io::Result<Reply> {
        let mut command = Command::new("ping");
        command.args(["-n", "-c", "1", "-W", &timeout.as_secs().max(1).to_string()]);
        if let Some(jumps) = jumps {
            command.args(["-t", &jumps.to_string()]);
        }
        command.arg(ip.to_string()).env_clear().envs(crate::child_env::clean(std::env::vars_os())).env("LC_ALL", "C");
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| io::Error::other(NOT_ALLOWED))?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if stop.is_set() || start.elapsed() > timeout + Duration::from_secs(2) {
                let _ = child.kill();
                child.wait()?;
                return Ok(Reply::Silent);
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let elapsed = start.elapsed();
        let (mut text, mut errors) = (String::new(), String::new());
        child.stdout.take().unwrap().take(64 * 1024).read_to_string(&mut text)?;
        child.stderr.take().unwrap().take(64 * 1024).read_to_string(&mut errors)?;
        match read_output(&text, elapsed) {
            // 1 is that nobody answered, and the others are that it could not ask.
            Reply::Silent if !matches!(status.code(), Some(0 | 1)) => {
                if errors.contains("nreachable") { Ok(Reply::Unreachable { from: None }) } else { Err(io::Error::other(NOT_ALLOWED)) }
            }
            reply => Ok(reply),
        }
    }

    pub(super) fn read_output(text: &str, elapsed: Duration) -> Reply {
        for line in text.lines() {
            let value = |name: &str| line.split(name).nth(1)?.split([' ', ':']).next();
            if line.contains("bytes from") {
                let time = value("time=").and_then(|time| time.parse::<f64>().ok()).filter(|time| time.is_finite() && *time >= 0.0);
                let time = time.map_or(elapsed, |time| Duration::from_secs_f64((time / 1000.0).min(3600.0)));
                return Reply::Echo { time, left: value("ttl=").and_then(|left| left.parse().ok()) };
            }
            let from = line.strip_prefix("From ").and_then(|rest| rest.split_whitespace().next()).and_then(|from| from.trim_end_matches(':').parse().ok());
            if line.contains("Time to live exceeded") || line.contains("Hop limit") {
                return from.map_or(Reply::Silent, |from| Reply::Expired { from, time: elapsed });
            }
            if line.contains("nreachable") || line.contains("prohibited") {
                return Reply::Unreachable { from };
            }
        }
        Reply::Silent
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::net::Ipv4Addr;
    use std::sync::Mutex;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IP_OPTION_INFORMATION, Icmp6CreateFile, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};

    use super::super::in_parallel;
    use super::*;

    const DATA: &[u8] = b"tools-slint ping 0123456789abcdef";
    const SUCCESS: u32 = 0;
    const UNREACHABLE: std::ops::RangeInclusive<u32> = 11002..=11005;
    const TIMED_OUT: u32 = 11010;
    const EXPIRED: u32 = 11013;

    pub struct Pinger {
        ip: IpAddr,
        handle: HANDLE,
    }

    impl Drop for Pinger {
        fn drop(&mut self) {
            // SAFETY: it is open, and only closed here.
            unsafe { IcmpCloseHandle(self.handle) };
        }
    }

    impl Pinger {
        pub fn new(ip: IpAddr) -> io::Result<Self> {
            let ip = ip.to_canonical();
            // SAFETY: they take nothing.
            let handle = unsafe { if ip.is_ipv6() { Icmp6CreateFile() } else { IcmpCreateFile() } };
            if handle == INVALID_HANDLE_VALUE { Err(io::Error::last_os_error()) } else { Ok(Self { ip, handle }) }
        }

        pub fn ping(&mut self, jumps: Option<u8>, timeout: Duration, _stop: &Stop) -> io::Result<Reply> {
            let options = IP_OPTION_INFORMATION { Ttl: jumps.unwrap_or(128), Tos: 0, Flags: 0, OptionsSize: 0, OptionsData: std::ptr::null_mut() };
            // Aligned, with room for the answer, the data, an error and the status of the system.
            let mut buffer = [0u64; 128];
            let (size, wait) = (size_of_val(&buffer) as u32, timeout.as_millis() as u32);
            let output: *mut c_void = buffer.as_mut_ptr().cast();
            let null = std::ptr::null_mut();
            let start = Instant::now();
            // SAFETY: the handle is open, and the pointers live until the call, which waits, returns.
            let count = unsafe {
                match self.ip {
                    IpAddr::V4(ip) => IcmpSendEcho2(self.handle, null, None, null, u32::from_ne_bytes(ip.octets()), DATA.as_ptr().cast(), DATA.len() as u16, &options, output, size, wait),
                    IpAddr::V6(ip) => {
                        let mut from: SOCKADDR_IN6 = std::mem::zeroed();
                        from.sin6_family = AF_INET6;
                        let mut to = from;
                        to.sin6_addr.u.Byte = ip.octets();
                        Icmp6SendEcho2(self.handle, null, None, null, &from, &to, DATA.as_ptr().cast(), DATA.len() as u16, &options, output, size, wait)
                    }
                }
            };
            let time = start.elapsed();
            if count == 0 {
                let error = io::Error::last_os_error();
                return match error.raw_os_error().unwrap_or_default() as u32 {
                    TIMED_OUT => Ok(Reply::Silent),
                    code if UNREACHABLE.contains(&code) || code == 1231 || code == 1232 => Ok(Reply::Unreachable { from: None }),
                    _ => Err(error),
                };
            }
            // SAFETY: there is at least one answer of this type at the start.
            let (status, from, left) = unsafe {
                if self.ip.is_ipv6() {
                    let reply = output.cast::<ICMPV6_ECHO_REPLY_LH>().read_unaligned();
                    let parts = reply.Address.sin6_addr;
                    let from = std::net::Ipv6Addr::from(parts.map(u16::from_be));
                    (reply.Status, IpAddr::V6(from), None)
                } else {
                    let reply = output.cast::<ICMP_ECHO_REPLY>().read_unaligned();
                    (reply.Status, IpAddr::V4(Ipv4Addr::from(reply.Address.to_ne_bytes())), Some(reply.Options.Ttl))
                }
            };
            Ok(match status {
                SUCCESS => Reply::Echo { time, left },
                EXPIRED => Reply::Expired { from, time },
                code if UNREACHABLE.contains(&code) => Reply::Unreachable { from: Some(from) },
                _ => Reply::Silent,
            })
        }
    }

    /// Asks many addresses with one packet each and tells who answers.
    pub fn sweep(ips: &[Ipv4Addr], stop: &Stop, found: &mut dyn FnMut(Ipv4Addr, Duration)) -> bool {
        let (send, receive) = std::sync::mpsc::channel();
        let send = Mutex::new(send);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                in_parallel(ips, 16, stop, |&ip| {
                    if let Ok(Reply::Echo { time, .. }) = Pinger::new(ip.into()).and_then(|mut pinger| pinger.ping(None, Duration::from_millis(800), stop)) {
                        let _ = super::super::lock(&send).send((ip, time));
                    }
                });
            });
            for (ip, time) in receive {
                found(ip, time);
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(1);

    #[test]
    fn this_device_answers() {
        for ip in ["127.0.0.1", "::1"] {
            let mut pinger = Pinger::new(ip.parse().unwrap()).unwrap();
            for _ in 0..3 {
                let reply = pinger.ping(None, WAIT, &Stop::default()).unwrap();
                assert!(matches!(reply, Reply::Echo { left: Some(64) | None, .. }) || ip == "::1", "{ip} {reply:?}");
            }
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_command_answers_too() {
        let reply = Pinger::with_command("127.0.0.1".parse().unwrap()).ping(None, WAIT, &Stop::default());
        // Some systems do not have it.
        assert!(matches!(reply, Ok(Reply::Echo { left: Some(64), .. }) | Err(_)), "{reply:?}");
    }

    #[test]
    #[cfg(unix)]
    fn reads_the_output_of_the_command() {
        let read = |text: &str| unix::read_output(text, WAIT);
        assert_eq!(read("PING x\n64 bytes from 1.1.1.1: icmp_seq=1 ttl=57 time=12.5 ms\n"), Reply::Echo { time: Duration::from_micros(12500), left: Some(57) });
        assert_eq!(read("From 10.0.0.1 icmp_seq=1 Time to live exceeded"), Reply::Expired { from: "10.0.0.1".parse().unwrap(), time: WAIT });
        assert_eq!(read("From fe80::1 icmp_seq=1 Time exceeded: Hop limit"), Reply::Expired { from: "fe80::1".parse().unwrap(), time: WAIT });
        assert_eq!(read("From 10.0.0.1 icmp_seq=1 Destination Host Unreachable"), Reply::Unreachable { from: "10.0.0.1".parse().ok() });
        assert_eq!(read("1 packets transmitted, 0 received"), Reply::Silent);
        assert!(matches!(read("64 bytes from x: time=nan"), Reply::Echo { time: WAIT, left: None }));
    }

    #[test]
    fn adds_up_a_series() {
        let mut totals = Totals::default();
        assert_eq!((totals.lost(), totals.range()), (0, None));
        for time in [10, 20, 60] {
            totals.add(&Reply::Echo { time: Duration::from_millis(time), left: None });
        }
        totals.add(&Reply::Silent);
        assert_eq!((totals.lost(), totals.range()), (25, Some([10, 30, 60].map(Duration::from_millis))));
    }
}
