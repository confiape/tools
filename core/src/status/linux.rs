//! What Linux tells in its files.

use std::path::Path;

use super::{Amount, Kind, Link, Ticks};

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
}
