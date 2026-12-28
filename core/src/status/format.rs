//! How the numbers are written: short, since the window is small.

use super::Amount;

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

/// In bits, as those who sell connections count it.
pub fn speed(bits: u64) -> String {
    let mega = bits as f64 / 1e6;
    if mega < 9.95 { comma(format!("↓ {mega:.1} Mb/s")) } else { format!("↓ {mega:.0} Mb/s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_short_numbers() {
        assert_eq!([percent(0.0), percent(0.126), percent(1.0)], ["0 %", "13 %", "100 %"]);
        assert_eq!(memory(Amount { used: 8_700_000_000, total: 33_500_000_000 }), "8,1 de 31 GB");
        assert_eq!([340_000, 9_940_000, 9_960_000, 94_300_000, 1_200_000_000].map(speed), ["↓ 0,3 Mb/s", "↓ 9,9 Mb/s", "↓ 10 Mb/s", "↓ 94 Mb/s", "↓ 1200 Mb/s"]);
    }

    #[test]
    #[cfg(not(windows))]
    fn tells_the_free_space() {
        assert_eq!(disk(Amount { used: 465_000_000_000, total: 523_000_000_000 }), "58 GB libres");
        assert_eq!(disk(Amount { used: 6_500_000_000, total: 10_000_000_000 }), "3,5 GB libres");
        assert_eq!(disk(Amount { used: 12, total: 10 }), "0,0 GB libres");
    }
}
