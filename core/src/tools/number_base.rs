use num_bigint::{BigInt, Sign};

use crate::ui::Ui;
use crate::{Error, Result, js};

/// Radix, label, prefix and name of each base.
const BASES: [(u32, &str, &str, &str); 4] =
    [(10, "Decimal", "", "decimal"), (16, "Hexadecimal", "0x", "hexadecimal"), (2, "Binario", "0b", "binario"), (8, "Octal", "0o", "octal")];

/// Parses an integer of any size. Accepts a sign, the base prefix, spaces and underscores.
pub fn parse(input: &str, radix: u32) -> Result<BigInt> {
    let (_, _, prefix, name) = BASES.into_iter().find(|base| base.0 == radix).expect("a known base");
    let compact: String = input.chars().filter(|&c| !js::is_space(c) && c != '_').flat_map(char::to_lowercase).collect();
    let body = compact.strip_prefix(['-', '−', '+']).unwrap_or(&compact);
    let body = body.strip_prefix(prefix).unwrap_or(body);
    if body.is_empty() {
        return Err(Error::new("Falta el número"));
    }
    if let Some(c) = body.chars().find(|c| !c.is_digit(radix)) {
        return Err(Error::new(match c {
            '.' | ',' => "Solo se admiten números enteros, sin separador de miles".into(),
            _ => format!("«{c}» no es un dígito {name}"),
        }));
    }
    let value = BigInt::parse_bytes(body.as_bytes(), radix).ok_or_else(|| Error::new("Falta el número"))?;
    Ok(if compact.starts_with(['-', '−']) { -value } else { value })
}

pub fn format(value: &BigInt, radix: u32) -> String {
    let text = value.to_str_radix(radix);
    if radix == 16 { text.to_uppercase() } else { text }
}

pub fn show(ui: &mut Ui) {
    // The field being edited keeps what the user typed; the others follow it.
    let mut editing: usize = ui.state();
    ui.default_text("Decimal", "255");
    if let Some(base) = BASES.iter().position(|base| ui.typed(base.1).is_some()) {
        editing = base;
    }
    let source = ui.text(BASES[editing].1);
    let value = (!js::is_blank(&source)).then(|| parse(&source, BASES[editing].0));
    let known = value.as_ref().and_then(|value| value.as_ref().ok());
    for (base, (radix, label, ..)) in BASES.into_iter().enumerate() {
        let mut error = None;
        if base == editing {
            error = value.as_ref().and_then(|value| value.as_ref().err());
        } else {
            let text = known.map(|value| format(value, radix)).unwrap_or_default();
            if *text != *ui.text(label) {
                ui.set_text(label, &text);
            }
        }
        ui.field(label, label, error);
    }
    match known {
        Some(value) => ui.note(&format!("{} bits", bits(value))),
        None => ui.note("Enteros de cualquier tamaño, con o sin prefijo 0x, 0b o 0o."),
    }
    ui.keep(editing);
}

/// Bits needed for the magnitude, without counting a sign bit.
fn bits(value: &BigInt) -> u64 {
    if value.sign() == Sign::NoSign { 0 } else { value.bits() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    #[test]
    fn parses_each_base_with_or_without_prefix() {
        for (input, radix) in [("255", 10), ("FF", 16), ("0xff", 16), ("1111 1111", 2), ("0b11111111", 2), ("377", 8), ("0o377", 8), ("+2_55", 10)] {
            assert_eq!(parse(input, radix).unwrap(), BigInt::from(255), "{input}");
        }
        // Not a prefix here.
        assert_eq!(parse("0b1", 16).unwrap(), BigInt::from(0xb1));
    }

    #[test]
    fn formats() {
        assert_eq!(format(&BigInt::from(255), 16), "FF");
        assert_eq!(format(&BigInt::from(-255), 2), "-11111111");
        assert_eq!(format(&BigInt::from(0), 8), "0");
    }

    #[test]
    fn is_exact_with_any_size_and_sign() {
        let big: BigInt = BigInt::from(2).pow(200) + 1;
        for (radix, ..) in BASES {
            for value in [big.clone(), -big.clone()] {
                assert_eq!(parse(&format(&value, radix), radix).unwrap(), value);
            }
        }
    }

    #[test]
    fn rejects_invalid_input() {
        for (input, radix, message) in [
            ("", 10, "Falta"),
            ("-", 10, "Falta"),
            ("0x", 16, "Falta"),
            ("12", 2, "«2»"),
            ("8", 8, "«8»"),
            ("0xff", 10, "«x»"),
            ("1.5", 10, "enteros"),
            ("1-2", 10, "«-»"),
        ] {
            assert!(parse(input, radix).unwrap_err().message.contains(message), "{input}");
        }
    }

    #[test]
    fn counts_bits() {
        assert_eq!([0, 1, 255, 256, -8].map(|value| bits(&value.into())), [0, 1, 8, 9, 4]);
    }

    #[test]
    fn the_other_fields_follow_the_edited_one() {
        let mut tool = Driver::new(show);
        assert_eq!(&*tool.view.find("Hexadecimal").unwrap().text, "FF");
        tool.type_in("Binario", "0b101");
        assert_eq!(&*tool.view.find("Decimal").unwrap().text, "5");
        assert_eq!(&*tool.view.find("note").unwrap().text, "3 bits");
    }
}
