//! What Windows tells through its functions. None of them waits for a device nor starts one.

use std::time::Duration;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, IF_TYPE_WWANPP, IF_TYPE_WWANPP2, MIB_IF_ROW2, MIB_IF_TABLE2};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

use super::{Amount, Battery, Kind, Link, Ticks, Traffic};

pub fn ticks() -> Option<Ticks> {
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    // SAFETY: the three places live until the call returns.
    let is_known = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 };
    let number = |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    // The time of the kernel has the idle one inside.
    let total = number(kernel) + number(user);
    is_known.then(|| Ticks { busy: total.saturating_sub(number(idle)), total })
}

pub fn memory() -> Option<Amount> {
    // SAFETY: zeros are valid, and the structure tells its size.
    let info = unsafe {
        let mut info: MEMORYSTATUSEX = std::mem::zeroed();
        info.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut info) != 0).then_some(info)?
    };
    Some(Amount { used: info.ullTotalPhys.saturating_sub(info.ullAvailPhys), total: info.ullTotalPhys })
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(&units[..units.iter().position(|&unit| unit == 0).unwrap_or(units.len())])
}

/// An interface as Windows describes it.
struct Card {
    name: String,
    description: String,
    type_: u32,
    is_hardware: bool,
    /// A layer of a program over another interface, with the same traffic.
    is_filter: bool,
    is_up: bool,
    traffic: Traffic,
}

fn cards() -> Vec<Card> {
    let card = |row: &MIB_IF_ROW2| {
        let flags = row.InterfaceAndOperStatusFlags._bitfield;
        Card {
            name: text(&row.Alias),
            description: text(&row.Description),
            type_: row.Type,
            is_hardware: flags & 1 != 0,
            is_filter: flags & 2 != 0,
            is_up: row.OperStatus == IfOperStatusUp,
            traffic: Traffic { down: row.InOctets, up: row.OutOctets },
        }
    };
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: on success the table has as many rows as it says, and it is freed once.
    unsafe {
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return Vec::new();
        }
        let rows = std::slice::from_raw_parts((&raw const (*table).Table).cast::<MIB_IF_ROW2>(), (*table).NumEntries as usize);
        let cards = rows.iter().map(card).collect();
        FreeMibTable(table.cast());
        cards
    }
}

/// Of the interfaces with a device. What goes through a VPN goes through one of them too.
pub fn traffic() -> Option<Traffic> {
    let cards = cards();
    let real = cards.iter().filter(|card| card.is_hardware && !card.is_filter);
    (!cards.is_empty()).then(|| real.fold(Traffic::default(), |sum, card| Traffic { down: sum.down + card.traffic.down, up: sum.up + card.traffic.up }))
}

pub fn links() -> Vec<Link> {
    cards().into_iter().filter(|card| card.is_up && !card.is_filter).filter_map(|card| Some(Link { kind: classify(&card)?, name: card.name })).collect()
}

fn classify(card: &Card) -> Option<Kind> {
    /// They join this computer with its virtual machines.
    const INTERNAL: [&str; 4] = ["Hyper-V Virtual Ethernet", "VirtualBox", "VMware Virtual", "Loopback"];
    const VPNS: [&str; 7] = ["TAP-", "Wintun", "WireGuard", "VPN", "Tailscale", "ZeroTier", "Tunnel"];
    if card.name.starts_with("vEthernet") || INTERNAL.iter().any(|part| card.description.contains(part)) {
        return None;
    }
    Some(match card.type_ {
        IF_TYPE_IEEE80211 => Kind::WiFi,
        IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => Kind::Other,
        IF_TYPE_PPP | IF_TYPE_TUNNEL | IF_TYPE_PROP_VIRTUAL => Kind::Vpn,
        _ if VPNS.iter().any(|part| card.description.contains(part)) => Kind::Vpn,
        IF_TYPE_ETHERNET_CSMACD if card.is_hardware => Kind::Cable,
        _ => return None,
    })
}

/// Of the disk of the system.
pub fn disk() -> Option<Amount> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let path: Vec<u16> = format!("{drive}\\").encode_utf16().chain([0]).collect();
    let (mut free, mut total) = (0, 0);
    // SAFETY: the path ends in zero, and the numbers live until the call returns.
    let is_known = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) != 0 };
    is_known.then(|| Amount { used: total.saturating_sub(free), total })
}

pub fn battery() -> Option<Battery> {
    const CHARGING: u8 = 8;
    const NONE: u8 = 128;
    const UNKNOWN: u8 = 255;
    // SAFETY: zeros are valid, and the structure lives until the call returns.
    let status = unsafe {
        let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
        (GetSystemPowerStatus(&mut status) != 0).then_some(status)?
    };
    let has_battery = status.BatteryFlag != UNKNOWN && status.BatteryFlag & NONE == 0 && status.BatteryLifePercent != UNKNOWN;
    has_battery.then(|| Battery { percent: status.BatteryLifePercent.min(100), is_charging: status.BatteryFlag & CHARGING != 0 })
}

pub fn uptime() -> Option<Duration> {
    // SAFETY: it takes nothing.
    Some(Duration::from_millis(unsafe { GetTickCount64() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_the_interfaces_apart() {
        let of = |name: &str, description: &str, type_, is_hardware| classify(&Card { name: name.into(), description: description.into(), type_, is_hardware, is_filter: false, is_up: true, traffic: Traffic::default() });
        assert_eq!(of("Wi-Fi", "Intel(R) Wi-Fi 6 AX200", IF_TYPE_IEEE80211, true), Some(Kind::WiFi));
        assert_eq!(of("Ethernet", "Realtek PCIe GbE", IF_TYPE_ETHERNET_CSMACD, true), Some(Kind::Cable));
        assert_eq!(of("casa", "WireGuard Tunnel", IF_TYPE_PROP_VIRTUAL, false), Some(Kind::Vpn));
        assert_eq!(of("Ethernet 3", "TAP-Windows Adapter V9", IF_TYPE_ETHERNET_CSMACD, false), Some(Kind::Vpn));
        assert_eq!(of("vEthernet (WSL)", "Hyper-V Virtual Ethernet Adapter", IF_TYPE_ETHERNET_CSMACD, false), None);
        assert_eq!(of("Ethernet 2", "VirtualBox Host-Only Ethernet Adapter", IF_TYPE_ETHERNET_CSMACD, true), None);
    }
}
