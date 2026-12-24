//! How the numbers are written: short, since the window is small.

use std::time::Duration;

use super::{Amount, Battery, Traffic};

fn comma(text: String) -> String {
    text.replace('.', ",")
}

pub fn percent(part: f32) -> String {
    format!("{} %", (part * 100.0).round() as u32)
}

/// Memory is sold in powers of two.
pub fn memory(memory: Amount) -> String {
    let giga = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    comma(format!("{:.1} de {:.0} GB", giga(memory.used), giga(memory.total)))
}

/// As the file manager of each system counts it.
pub fn disk(disk: Amount) -> String {
    let unit: u64 = if cfg!(windows) { 1 << 30 } else { 1_000_000_000 };
    let free = disk.total.saturating_sub(disk.used) as f64 / unit as f64;
    if free < 10.0 { comma(format!("{free:.1} GB libres")) } else { format!("{free:.0} GB libres") }
}

fn bytes(count: u64) -> String {
    match count {
        0..1000 => "0 KB".into(),
        1000..1_000_000 => format!("{} KB", count / 1000),
        1_000_000..100_000_000 => comma(format!("{:.1} MB", count as f64 / 1e6)),
        _ => format!("{} MB", count / 1_000_000),
    }
}

pub fn speed(speed: Traffic) -> String {
    format!("↓ {}/s  ↑ {}/s", bytes(speed.down), bytes(speed.up))
}

pub fn battery(battery: Battery) -> String {
    format!("{} %{}", battery.percent, if battery.is_charging { ", cargando" } else { "" })
}

pub fn uptime(uptime: Duration) -> String {
    let minutes = uptime.as_secs() / 60;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, minutes) => format!("{minutes} min"),
        (0, hours, minutes) => format!("{hours} h {minutes} min"),
        (days, hours, _) => format!("{days} d {hours} h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_short_numbers() {
        assert_eq!([percent(0.0), percent(0.126), percent(1.0)], ["0 %", "13 %", "100 %"]);
        assert_eq!(memory(Amount { used: 8_700_000_000, total: 33_500_000_000 }), "8,1 de 31 GB");
        let traffic = |down, up| speed(Traffic { down, up });
        assert_eq!(traffic(999, 1000), "↓ 0 KB/s  ↑ 1 KB/s");
        assert_eq!(traffic(1_250_000, 340_000_000), "↓ 1,2 MB/s  ↑ 340 MB/s");
        assert_eq!(battery(Battery { percent: 80, is_charging: true }), "80 %, cargando");
        assert_eq!(battery(Battery { percent: 9, is_charging: false }), "9 %");
        assert_eq!([59, 3600, 7260, 90_061].map(|seconds| uptime(Duration::from_secs(seconds))), ["0 min", "1 h 0 min", "2 h 1 min", "1 d 1 h"]);
    }

    #[test]
    #[cfg(not(windows))]
    fn tells_the_free_space() {
        assert_eq!(disk(Amount { used: 465_000_000_000, total: 523_000_000_000 }), "58 GB libres");
        assert_eq!(disk(Amount { used: 6_500_000_000, total: 10_000_000_000 }), "3,5 GB libres");
        assert_eq!(disk(Amount { used: 12, total: 10 }), "0,0 GB libres");
    }
}
