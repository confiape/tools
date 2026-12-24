//! What Linux tells in its files.

use std::path::Path;
use std::time::Duration;

use super::{Amount, Battery, Kind, Link, Ticks, Traffic};

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

pub fn ticks() -> Option<Ticks> {
    parse_ticks(&read("/proc/stat")?)
}

fn parse_ticks(text: &str) -> Option<Ticks> {
    // User, nice, system, idle, waiting for a disk, interruptions (two) and stolen. The rest
    // are parts of the first ones.
    let numbers: Vec<u64> = text.lines().next()?.strip_prefix("cpu ")?.split_whitespace().take(8).map_while(|number| number.parse().ok()).collect();
    let total = numbers.iter().sum();
    let idle: u64 = numbers.get(3..5)?.iter().sum();
    Some(Ticks { busy: total - idle, total })
}

pub fn memory() -> Option<Amount> {
    parse_memory(&read("/proc/meminfo")?)
}

fn parse_memory(text: &str) -> Option<Amount> {
    let field = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')?.trim().strip_suffix(" kB")?.parse::<u64>().ok());
    let total = field("MemTotal")? * 1024;
    Some(Amount { used: total.saturating_sub(field("MemAvailable")? * 1024), total })
}

/// Of the interfaces with a device. What goes through a VPN goes through one of them too.
pub fn traffic() -> Option<Traffic> {
    let counts = parse_traffic(&read("/proc/net/dev")?);
    let is_real = |name: &str| Path::new("/sys/class/net").join(name).join("device").exists();
    let sum = |counts: &mut dyn Iterator<Item = &(String, Traffic)>| counts.fold(Traffic::default(), |sum, (_, one)| Traffic { down: sum.down + one.down, up: sum.up + one.up });
    if counts.iter().any(|(name, _)| is_real(name)) {
        return Some(sum(&mut counts.iter().filter(|(name, _)| is_real(name))));
    }
    // Some virtual machines and containers.
    Some(sum(&mut counts.iter().filter(|(name, _)| !is_internal(name))))
}

fn parse_traffic(text: &str) -> Vec<(String, Traffic)> {
    let line = |line: &str| {
        let (name, numbers) = line.split_once(':')?;
        let numbers: Vec<u64> = numbers.split_whitespace().map_while(|number| number.parse().ok()).collect();
        Some((name.trim().to_owned(), Traffic { down: *numbers.first()?, up: *numbers.get(8)? }))
    };
    text.lines().filter_map(line).collect()
}

/// Those that only join this computer with its containers and virtual machines.
fn is_internal(name: &str) -> bool {
    const STARTS: [&str; 17] = ["lo", "docker", "br-", "veth", "virbr", "vnet", "lxc", "lxdbr", "incus", "cni", "flannel", "cali", "podman", "vboxnet", "vmnet", "waydroid", "kube"];
    STARTS.iter().any(|start| name.strip_prefix(start).is_some_and(|rest| *start != "lo" || rest.is_empty()))
}

pub fn links() -> Vec<Link> {
    let names = std::fs::read_dir("/sys/class/net").into_iter().flatten().flatten();
    let link = |name: String| {
        let folder = Path::new("/sys/class/net").join(&name);
        let details = std::fs::read_to_string(folder.join("uevent")).unwrap_or_default();
        let type_ = std::fs::read_to_string(folder.join("type")).unwrap_or_default();
        let kind = classify(&name, &details, type_.trim(), folder.join("device").exists())?;
        Some(Link { name, kind })
    };
    names.filter_map(|entry| link(entry.file_name().into_string().ok()?)).collect()
}

fn classify(name: &str, details: &str, type_: &str, has_device: bool) -> Option<Kind> {
    /// `ARPHRD_NONE` and `ARPHRD_PPP`: they carry addresses without a card.
    const TUNNELS: [&str; 2] = ["65534", "512"];
    const VPNS: [&str; 6] = ["tun", "tap", "wg", "ppp", "tailscale", "zt"];
    if is_internal(name) {
        return None;
    }
    let what = details.lines().find_map(|line| line.strip_prefix("DEVTYPE="));
    Some(match what {
        Some("wlan") => Kind::WiFi,
        // The phone as a modem, or a card for it.
        Some("wwan") => Kind::Other,
        Some("wireguard") => Kind::Vpn,
        Some("bridge") => return None,
        _ if has_device => Kind::Cable,
        _ if TUNNELS.contains(&type_) || VPNS.iter().any(|start| name.starts_with(start)) => Kind::Vpn,
        _ => return None,
    })
}

/// Of the folder of the user, which is where their files go.
pub fn disk() -> Option<Amount> {
    let home = std::env::var("HOME").ok().filter(|home| Path::new(home).exists()).unwrap_or_else(|| "/".into());
    let path = std::ffi::CString::new(home).ok()?;
    // SAFETY: the path ends in zero, and the structure is of the size that the call writes.
    let info = unsafe {
        let mut info = std::mem::zeroed::<libc::statvfs>();
        (libc::statvfs(path.as_ptr(), &mut info) == 0).then_some(info)?
    };
    #[allow(clippy::unnecessary_cast)] // Their size depends on the processor.
    let (block, all, free) = (info.f_frsize as u64, info.f_blocks as u64, info.f_bavail as u64);
    Some(Amount { used: all.saturating_sub(free) * block, total: all * block })
}

pub fn battery() -> Option<Battery> {
    find_battery(Path::new("/sys/class/power_supply"))
}

fn find_battery(folder: &Path) -> Option<Battery> {
    let mut entries: Vec<_> = std::fs::read_dir(folder).ok()?.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    entries.into_iter().find_map(|entry| {
        let field = |name: &str| std::fs::read_to_string(entry.join(name)).ok().map(|text| text.trim().to_owned());
        // The mouse and the headphones have one too.
        if field("type")? != "Battery" || field("scope").as_deref() == Some("Device") {
            return None;
        }
        Some(Battery { percent: field("capacity")?.parse::<u8>().ok()?.min(100), is_charging: field("status").as_deref() == Some("Charging") })
    })
}

pub fn uptime() -> Option<Duration> {
    parse_uptime(&read("/proc/uptime")?)
}

fn parse_uptime(text: &str) -> Option<Duration> {
    text.split_whitespace().next()?.parse().ok().and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_processor() {
        let text = "cpu  100 5 50 800 20 3 2 20 40 0\ncpu0 1 2 3 4\n";
        assert_eq!(parse_ticks(text), Some(Ticks { busy: 180, total: 1000 }));
        assert_eq!(parse_ticks("cpu  100 5"), None);
        assert_eq!(parse_ticks(""), None);
    }

    #[test]
    fn reads_the_memory() {
        let text = "MemTotal:       32000000 kB\nMemFree:         1000000 kB\nMemAvailable:   20000000 kB\n";
        assert_eq!(parse_memory(text), Some(Amount { used: 12_000_000 * 1024, total: 32_000_000 * 1024 }));
        assert_eq!(parse_memory("MemTotal: 5 kB\n"), None);
    }

    #[test]
    fn reads_the_traffic() {
        let text = "Inter-|   Receive    |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets\n    lo: 500 1 0 0 0 0 0 0 500 1 0 0 0 0 0 0\nwlp3s0:123456 9 0 0 0 0 0 0 789 4 0 0 0 0 0 0\n";
        let found = parse_traffic(text);
        assert_eq!(found, [("lo".into(), Traffic { down: 500, up: 500 }), ("wlp3s0".into(), Traffic { down: 123_456, up: 789 })]);
    }

    #[test]
    fn tells_the_interfaces_apart() {
        assert_eq!(classify("wlp3s0", "DEVTYPE=wlan\nINTERFACE=wlp3s0\n", "1", true), Some(Kind::WiFi));
        assert_eq!(classify("enp2s0", "INTERFACE=enp2s0\n", "1", true), Some(Kind::Cable));
        assert_eq!(classify("wg0", "DEVTYPE=wireguard\n", "65534", false), Some(Kind::Vpn));
        assert_eq!(classify("tun0", "", "65534", false), Some(Kind::Vpn));
        assert_eq!(classify("tailscale0", "", "65534", false), Some(Kind::Vpn));
        for name in ["lo", "docker0", "br-1a2b3c", "veth12ab", "virbr0", "vboxnet0", "lxcbr0"] {
            assert_eq!(classify(name, "", "1", false), None, "{name}");
        }
        assert_eq!(classify("br0", "DEVTYPE=bridge\n", "1", false), None);
        assert_eq!(classify("dummy0", "", "1", false), None);
        assert!(classify("lowpan0", "", "1", true).is_some());
    }

    #[test]
    fn finds_the_battery_of_the_computer() {
        let folder = std::env::temp_dir().join(format!("tools-core-battery-{}", std::process::id()));
        let add = |name: &str, fields: &[(&str, &str)]| {
            std::fs::create_dir_all(folder.join(name)).unwrap();
            fields.iter().for_each(|(field, value)| std::fs::write(folder.join(name).join(field), format!("{value}\n")).unwrap());
        };
        add("AC", &[("type", "Mains"), ("online", "1")]);
        add("A-mouse", &[("type", "Battery"), ("scope", "Device"), ("capacity", "50"), ("status", "Discharging")]);
        assert_eq!(find_battery(&folder), None);
        add("BAT0", &[("type", "Battery"), ("capacity", "81"), ("status", "Charging")]);
        assert_eq!(find_battery(&folder), Some(Battery { percent: 81, is_charging: true }));
        add("BAT0", &[("status", "Full"), ("capacity", "103")]);
        assert_eq!(find_battery(&folder), Some(Battery { percent: 100, is_charging: false }));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reads_how_long_it_has_been_on() {
        assert_eq!(parse_uptime("3605.27 100.00\n"), Some(Duration::from_secs_f64(3605.27)));
        assert_eq!(parse_uptime("x"), None);
        assert_eq!(parse_uptime("-5 1"), None);
    }
}
