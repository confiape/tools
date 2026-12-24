use num_bigint::BigUint;

use crate::ui::Ui;
use crate::{Error, Result, js};

/// Name, base and power of each unit.
const UNITS: [(&str, u32, u32); 9] =
    [("B", 1000, 0), ("KB", 1000, 1), ("MB", 1000, 2), ("GB", 1000, 3), ("TB", 1000, 4), ("KiB", 1024, 1), ("MiB", 1024, 2), ("GiB", 1024, 3), ("TiB", 1024, 4)];
const GROUPS: [(&str, std::ops::Range<usize>); 3] = [("Bytes", 0..1), ("Decimales (×1000)", 1..5), ("Binarias (×1024)", 5..9)];

/// Exact number of bytes as a fraction, so conversions never accumulate rounding errors.
#[derive(Debug)]
pub struct Amount {
    numerator: BigUint,
    denominator: BigUint,
}

const SIGNIFICANT_DIGITS: usize = 12;

fn power(base: u32, exponent: usize) -> BigUint {
    BigUint::from(base).pow(exponent as u32)
}

fn factor(unit: usize) -> BigUint {
    let (_, base, exponent) = UNITS[unit];
    power(base, exponent as usize)
}

/// Accepts "1536", "1.5" and "1,5".
pub fn parse(input: &str, unit: usize) -> Result<Amount> {
    let text: String = input.chars().filter(|&c| !js::is_space(c) && c != '_').collect();
    if text.is_empty() {
        return Err(Error::new("Falta la cantidad"));
    }
    if text.starts_with(['-', '−']) {
        return Err(Error::new("La cantidad no puede ser negativa"));
    }
    let (whole, decimals) = text.split_once(['.', ',']).unwrap_or((&text, ""));
    let digits = format!("{whole}{decimals}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::new("Escribe un número, con punto o coma solo para los decimales"));
    }
    let number: BigUint = digits.parse().map_err(|_| Error::new("Escribe un número"))?;
    Ok(Amount { numerator: number * factor(unit), denominator: power(10, decimals.len()) })
}

/// Exact for whole results; otherwise rounded to 12 significant digits.
pub fn format(amount: &Amount, unit: usize) -> String {
    let zero = BigUint::ZERO;
    let divisor = &amount.denominator * factor(unit);
    let whole = &amount.numerator / &divisor;
    let remainder = &amount.numerator % &divisor;
    if remainder == zero {
        return whole.to_string();
    }
    let decimals = if whole > zero {
        SIGNIFICANT_DIGITS.saturating_sub(whole.to_string().len()).max(2)
    } else {
        let mut leading_zeros = 0;
        let mut rest = remainder * 10u32;
        while rest < divisor {
            rest *= 10u32;
            leading_zeros += 1;
        }
        leading_zeros + SIGNIFICANT_DIGITS
    };
    let scale = power(10, decimals);
    let rounded = (&amount.numerator * &scale * 2u32 + &divisor) / (divisor * 2u32);
    let fraction = format!("{:0>decimals$}", (&rounded % &scale).to_string());
    let fraction = fraction.trim_end_matches('0');
    let whole = rounded / scale;
    if fraction.is_empty() { whole.to_string() } else { format!("{whole}.{fraction}") }
}

pub fn show(ui: &mut Ui) {
    // The field being edited keeps what the user typed; the others follow it.
    let mut editing = ui.state::<Option<usize>>().unwrap_or(3);
    ui.default_text("GB", "1");
    if let Some(unit) = UNITS.iter().position(|(name, ..)| ui.typed(name).is_some()) {
        editing = unit;
    }
    let source = ui.text(UNITS[editing].0);
    let amount = (!js::is_blank(&source)).then(|| parse(&source, editing));
    for (title, units) in GROUPS {
        ui.heading(title);
        for unit in units {
            let name = UNITS[unit].0;
            let mut error = None;
            if unit == editing {
                error = amount.as_ref().and_then(|amount| amount.as_ref().err());
            } else {
                let text = amount.as_ref().and_then(|amount| amount.as_ref().ok()).map(|amount| format(amount, unit)).unwrap_or_default();
                if *text != *ui.text(name) {
                    ui.set_text(name, &text);
                }
            }
            ui.field(name, name, error).width(44);
        }
    }
    ui.keep(Some(editing));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn unit(name: &str) -> usize {
        UNITS.iter().position(|(known, ..)| *known == name).unwrap()
    }

    fn convert(value: &str, from: &str, to: &str) -> String {
        format(&parse(value, unit(from)).unwrap(), unit(to))
    }

    #[test]
    fn uses_1000_for_kb_and_1024_for_kib() {
        for (value, from, to, expected) in [
            ("1", "KB", "B", "1000"),
            ("1", "KiB", "B", "1024"),
            ("1", "TB", "B", "1000000000000"),
            ("1", "TiB", "B", "1099511627776"),
            ("1536", "B", "KiB", "1.5"),
            ("500", "GB", "GiB", "465.661287308"),
            ("1,5", "KiB", "B", "1536"),
            (".5", "KB", "B", "500"),
            ("1.", "KB", "B", "1000"),
            ("1 000", "B", "KB", "1"),
            ("1", "B", "TiB", "0.000000000000909494701773"),
            ("0", "TB", "B", "0"),
            ("123456789012345678901234567890", "B", "B", "123456789012345678901234567890"),
            ("0.1", "B", "B", "0.1"),
            ("999999999999999", "B", "TB", "1000"),
        ] {
            assert_eq!(convert(value, from, to), expected, "{value} {from}");
        }
        for (name, ..) in UNITS {
            assert_eq!(convert("12.25", name, name), "12.25");
        }
    }

    #[test]
    fn rejects_invalid_input() {
        assert!(parse("", 0).unwrap_err().message.contains("Falta"));
        assert!(parse("-1", 0).unwrap_err().message.contains("negativa"));
        for input in [".", "abc", "1.2.3", "1,000.5", "1e3"] {
            assert!(parse(input, 0).unwrap_err().message.contains("Escribe un número"), "{input}");
        }
    }

    #[test]
    fn the_other_fields_follow_the_edited_one() {
        let mut tool = Driver::new(show);
        assert_eq!(&*tool.view.find("MB").unwrap().text, "1000");
        tool.type_in("KiB", "1,5");
        assert_eq!(&*tool.view.find("B").unwrap().text, "1536");
        assert_eq!(&*tool.view.find("KiB").unwrap().text, "1,5");
        tool.type_in("KiB", "x");
        assert!(tool.view.find("KiB").unwrap().invalid);
        assert_eq!(&*tool.view.find("B").unwrap().text, "");
    }
}
