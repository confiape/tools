use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::ui::Ui;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Writes \u{XXXXX}. Otherwise \uXXXX, with surrogate pairs when needed.
    pub codepoint: bool,
    /// Also escapes single and double quotes.
    pub quotes: bool,
    /// Escapes every character, including printable ASCII.
    pub all: bool,
}

pub fn escape(text: &str, options: Options) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        let short = match c {
            '\n' => "\\n",
            '\r' => "\\r",
            '\t' => "\\t",
            '\u{8}' => "\\b",
            '\u{c}' => "\\f",
            '\u{b}' => "\\v",
            '\\' => "\\\\",
            '"' if options.quotes => "\\\"",
            '\'' if options.quotes => "\\'",
            _ => "",
        };
        if !options.all && !short.is_empty() {
            out.push_str(short);
        } else if !options.all && (' '..='~').contains(&c) {
            out.push(c);
        } else if options.codepoint {
            out.push_str(&format!("\\u{{{:X}}}", c as u32));
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04X}"));
            }
        }
    }
    out
}

/// Unknown escapes such as \q are kept as written; malformed \u, \x and \U are errors.
pub fn unescape(text: &str) -> Result<String> {
    static ESCAPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)\\(?:u\{([^}]*)\}|u([0-9a-fA-F]{4})|x([0-9a-fA-F]{2})|U([0-9a-fA-F]{8})|(.))").unwrap());
    let mut out = String::with_capacity(text.len());
    let mut units: Vec<u16> = Vec::new();
    let flush = |units: &mut Vec<u16>, out: &mut String| out.extend(char::decode_utf16(units.drain(..)).map(|c| c.unwrap_or('\u{fffd}')));
    let mut last = 0;
    for found in ESCAPE.captures_iter(text) {
        let whole = found.get(0).expect("the whole match");
        if whole.start() > last {
            flush(&mut units, &mut out);
            out.push_str(&text[last..whole.start()]);
        }
        last = whole.end();
        // Two units in a row can be one character.
        if let Some(unit) = found.get(2) {
            units.push(u16::from_str_radix(unit.as_str(), 16).unwrap_or(0));
            continue;
        }
        flush(&mut units, &mut out);
        let position = || text[..whole.start()].encode_utf16().count() + 1;
        out.push_str(&unescape_one(&found, &position)?);
    }
    flush(&mut units, &mut out);
    out.push_str(&text[last..]);
    Ok(out)
}

fn unescape_one(found: &Captures, position: &dyn Fn() -> usize) -> Result<String> {
    if let Some(byte) = found.get(3) {
        return Ok(char::from(u8::from_str_radix(byte.as_str(), 16).unwrap_or(0)).to_string());
    }
    if let Some(digits) = found.get(1).or(found.get(4)) {
        // Lone surrogates are not text.
        let code = u32::from_str_radix(digits.as_str(), 16).ok().filter(|&code| code <= 0x10ffff && !digits.as_str().starts_with('+'));
        let code = code.ok_or_else(|| Error::new(format!("{} no es un punto de código válido (posición {})", &found[0], position())))?;
        return Ok(char::from_u32(code).unwrap_or('\u{fffd}').to_string());
    }
    let need = match &found[5] {
        "u" => "4 dígitos hexadecimales o llaves",
        "x" => "2 dígitos hexadecimales",
        "U" => "8 dígitos hexadecimales",
        "n" => return Ok("\n".into()),
        "r" => return Ok("\r".into()),
        "t" => return Ok("\t".into()),
        "b" => return Ok("\u{8}".into()),
        "f" => return Ok("\u{c}".into()),
        "v" => return Ok("\u{b}".into()),
        "0" => return Ok("\0".into()),
        same @ ("\\" | "\"" | "'" | "`" | "/") => return Ok(same.into()),
        _ => return Ok(found[0].to_owned()),
    };
    Err(Error::new(format!("Escape \\{} incompleto en la posición {}: necesita {need}", &found[5], position())))
}

pub fn show(ui: &mut Ui) {
    let options = ui.flow(|ui| {
        if ui.segmented("action", "Acción", &["Escapar", "Interpretar"]) == 1 {
            return None;
        }
        let codepoint = ui.segmented("style", "Formato", &["\\uXXXX", "\\u{XXXXX}"]) == 1;
        let quotes = ui.check_if("quotes", "Escapar comillas", false, !ui.is_checked("all"));
        let all = ui.check("all", "Escapar todo", false);
        Some(Options { codepoint, quotes, all })
    });
    let source = ui.text("source");
    let result = match options {
        Some(options) => Ok(escape(&source, options)),
        None => unescape(&source),
    };
    if let Err(error) = &result {
        ui.error(error, "");
    }
    ui.split(|ui| {
        ui.panel("source", "Entrada").invalid(result.is_err()).placeholder(if options.is_some() { "Año 🚀" } else { "A\\u00F1o \\u{1F680}" });
        ui.output("Resultado", result.unwrap_or_default());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTF16: Options = Options { codepoint: false, quotes: false, all: false };

    #[test]
    fn escapes_controls_and_non_ascii() {
        assert_eq!(escape("a ñ\n\t\\\0", UTF16), "a \\u00F1\\n\\t\\\\\\u0000");
        assert_eq!(escape("🚀", UTF16), "\\uD83D\\uDE80");
        assert_eq!(escape("🚀", Options { codepoint: true, ..UTF16 }), "\\u{1F680}");
        assert_eq!(escape("\"it's\"", Options { quotes: true, ..UTF16 }), "\\\"it\\'s\\\"");
        assert_eq!(escape("Aé", Options { all: true, ..UTF16 }), "\\u0041\\u00E9");
    }

    #[test]
    fn decodes_every_supported_form() {
        let source = "\\u00f1 \\u{1F680} \\uD83D\\uDE80 \\x41 \\U0001F680 \\n\\t\\r\\0\\\\ \\\" \\/";
        assert_eq!(unescape(source).unwrap(), "ñ 🚀 🚀 A 🚀 \n\t\r\0\\ \" /");
        assert_eq!(unescape("\\\\u0041").unwrap(), "\\u0041");
        assert_eq!(unescape("\\q C:\\").unwrap(), "\\q C:\\");
    }

    #[test]
    fn explains_malformed_escapes() {
        for input in ["ab\\u12", "ab\\xZ1", "ab\\u{}", "ab\\u{110000}", "ab\\u{zz}", "ab\\UFFFFFFFF", "ab\\u{41"] {
            assert!(unescape(input).unwrap_err().message.contains("posición 3"), "{input}");
        }
    }

    #[test]
    fn round_trips() {
        let text = "Ñ \u{1} 'x' \"y\" \\n 🚀\r\n日本";
        for bits in 0..8 {
            let options = Options { codepoint: bits & 1 > 0, quotes: bits & 2 > 0, all: bits & 4 > 0 };
            assert_eq!(unescape(&escape(text, options)).unwrap(), text, "{options:?}");
        }
    }
}
