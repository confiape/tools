use std::sync::LazyLock;

use regex::Regex;

use crate::encoding::{format_size, to_hex};
use crate::ui::Ui;
use crate::{Error, Result, js};

/// Accepts "48 65", "4865", "0x48,0x65", "48:65" and "\x48\x65".
pub fn parse_hex(input: &str) -> Result<Vec<u8>> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\s\x{feff},;:_\-]+|0x|\\x").unwrap());
    parse_digits(input, &SPLIT, 16, "hexadecimal")
}

/// Accepts "01001000 01100101", the same without spaces, and 0b prefixes.
pub fn parse_binary(input: &str) -> Result<Vec<u8>> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\s\x{feff},;:_\-]+|0b").unwrap());
    parse_digits(input, &SPLIT, 2, "binario")
}

fn parse_digits(input: &str, split: &Regex, radix: u32, name: &str) -> Result<Vec<u8>> {
    let width = if radix == 16 { 2 } else { 8 };
    let mut bytes = Vec::new();
    for group in split.split(input).filter(|group| !group.is_empty()) {
        if let Some(c) = group.chars().find(|c| !c.is_digit(radix)) {
            return Err(Error::new(format!("«{c}» no es un dígito {name}")));
        }
        // A group shorter than a byte is a value with its leading zeros omitted.
        if group.len() > width && group.len() % width != 0 {
            let shown = if group.len() > 24 { format!("{}…", js::head(group, 24)) } else { group.to_owned() };
            return Err(Error::new(format!("«{shown}» tiene {} dígitos; deben ser múltiplo de {width} para formar bytes", group.len())));
        }
        let digits = group.as_bytes().chunks(width);
        bytes.extend(digits.map(|digits| digits.iter().fold(0u32, |value, &digit| value * radix + (digit as char).to_digit(radix).unwrap_or(0)) as u8));
    }
    Ok(bytes)
}

pub fn to_binary(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 9);
    for (i, byte) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{byte:08b}"));
    }
    out
}

const VIEWS: [&str; 3] = ["text", "hex", "binary"];

pub fn show(ui: &mut Ui) {
    // The view being edited keeps exactly what the user typed; the others follow it.
    let mut editing: usize = ui.state();
    if let Some(view) = VIEWS.iter().position(|view| ui.typed(view).is_some()) {
        editing = view;
    }
    let source = ui.text(VIEWS[editing]);
    let bytes = match editing {
        0 => Ok(source.as_bytes().to_vec()),
        1 => parse_hex(&source),
        _ => parse_binary(&source),
    };
    let shown = bytes.as_deref().unwrap_or_default();
    for (view, id) in VIEWS.iter().enumerate().filter(|&(view, _)| view != editing) {
        let text = match view {
            0 => String::from_utf8_lossy(shown).into_owned(),
            1 => to_hex(shown),
            _ => to_binary(shown),
        };
        if *text != *ui.text(id) {
            ui.set_text(id, &text);
        }
    }
    match &bytes {
        Err(error) => {
            ui.error(error, "");
        }
        Ok(bytes) if std::str::from_utf8(bytes).is_err() => {
            ui.error(&Error::new("Los bytes no son UTF-8 válido: las partes ilegibles del texto aparecen como \u{fffd}"), "");
        }
        Ok(bytes) => ui.note(&format_size(bytes.len())),
    }
    ui.panel("text", "Texto").lines(5);
    ui.panel("hex", "Hexadecimal").lines(5).invalid(bytes.is_err() && editing == 1).placeholder("48 6f 6c 61 o 0x48,0x6f");
    ui.panel("binary", "Binario").lines(6).invalid(bytes.is_err() && editing == 2).placeholder("01001000 01101111");
    ui.keep(editing);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    const HELLO: &[u8] = "Hé".as_bytes();

    #[test]
    fn accepts_every_way_to_write_hex() {
        for input in ["48 c3 a9", "48C3A9", "0x48 0xC3 0xa9", "0x48,0xc3,0xa9", "0x480xc30xa9", "48:c3:a9", "\\x48\\xC3\\xA9", "0x48c3a9", "48\nc3\ta9 "] {
            assert_eq!(parse_hex(input).unwrap(), HELLO, "{input}");
        }
        assert_eq!(parse_hex("0x1 0xf a").unwrap(), [1, 15, 10]);
        assert!(parse_hex("").unwrap().is_empty());
    }

    #[test]
    fn accepts_every_way_to_write_binary() {
        for input in ["01001000 11000011 10101001", "010010001100001110101001", "0b1001000 0b11000011 0b10101001", "0b1001000,0b11000011,0b10101001"] {
            assert_eq!(parse_binary(input).unwrap(), HELLO, "{input}");
        }
    }

    #[test]
    fn rejects_invalid_digits_and_partial_bytes() {
        assert!(parse_hex("4g").unwrap_err().message.contains("«g»"));
        assert!(parse_hex("486").unwrap_err().message.contains("múltiplo de 2"));
        assert!(parse_binary("0102").unwrap_err().message.contains("«2»"));
        assert!(parse_binary("010010001").unwrap_err().message.contains("múltiplo de 8"));
    }

    #[test]
    fn round_trips_every_byte() {
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(parse_hex(&to_hex(&all)).unwrap(), all);
        assert_eq!(parse_binary(&to_binary(&all)).unwrap(), all);
    }

    #[test]
    fn the_other_views_follow_the_edited_one() {
        let mut tool = Driver::new(show);
        tool.type_in("text", "Hé");
        assert_eq!(&*tool.view.find("hex").unwrap().text, "48 c3 a9");
        tool.type_in("hex", "41 42");
        assert_eq!(&*tool.view.find("text").unwrap().text, "AB");
        assert_eq!(&*tool.view.find("binary").unwrap().text, "01000001 01000010");
        tool.type_in("binary", "11111111");
        assert_eq!(&*tool.view.find("text").unwrap().text, "\u{fffd}");
        assert!(tool.error().unwrap().contains("UTF-8"));
    }
}
