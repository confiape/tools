//! Byte and text primitives shared by several tools.

use base64::Engine;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD, URL_SAFE_NO_PAD};
use base64::engine::DecodePaddingMode;

use crate::{Error, Result, js};

/// Returns the text only if it is valid UTF-8 without unprintable control characters.
pub fn printable_text(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let unprintable = |b: u8| matches!(b, 0..=8 | 0x0b | 0x0c | 0x0e..=0x1a | 0x1c..=0x1f | 0x7f);
    (!text.bytes().any(unprintable)).then_some(text)
}

pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 3);
    for (i, byte) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 15)] as char);
    }
    out
}

pub fn to_base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn to_base64_url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Accepts both alphabets, whitespace anywhere and missing padding.
pub fn from_base64(input: &str) -> Result<Vec<u8>> {
    let mut compact = String::with_capacity(input.len());
    compact.extend(input.chars().filter(|&c| !js::is_space(c)).map(|c| match c {
        '-' => '+',
        '_' => '/',
        other => other,
    }));
    let body = compact.trim_end_matches('=');
    let invalid = |&(_, c): &(usize, char)| !(c.is_ascii_alphanumeric() || c == '+' || c == '/');
    if let Some((at, c)) = body.chars().enumerate().find(invalid) {
        return Err(Error::new(format!("Carácter no válido en Base64: «{c}» (posición {}, sin contar espacios)", at + 1)));
    }
    let padding = compact.len() - body.len();
    if body.len() % 4 == 1 || padding > 2 || (padding > 0 && !compact.len().is_multiple_of(4)) {
        return Err(Error::new("Longitud de Base64 no válida: el texto está incompleto o le sobra relleno"));
    }
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true),
    );
    LENIENT.decode(body).map_err(|_| Error::new("Base64 no válido"))
}

pub fn format_size(bytes: usize) -> String {
    let units = ["B", "KiB", "MiB", "GiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    // One decimal, rounded half away from zero as Intl does.
    let tenths = (value * 10.0).round() as u64;
    let whole = crate::text::group(tenths / 10);
    match tenths % 10 {
        0 => format!("{whole} {}", units[unit]),
        tenth => format!("{whole},{tenth} {}", units[unit]),
    }
}

/// Text of percent-encoded UTF-8. `None` if a sequence is incomplete or is not UTF-8.
pub fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let digit = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16));
        out.push((digit(rest.next())? * 16 + digit(rest.next())?) as u8);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_rfc_4648_vectors() {
        for (plain, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(to_base64(plain.as_bytes()), encoded);
            assert_eq!(from_base64(encoded).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn round_trips_a_large_input() {
        let bytes: Vec<u8> = (0..100_001u32).map(|i| (i * 31 % 256) as u8).collect();
        assert_eq!(from_base64(&to_base64(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn supports_the_url_safe_alphabet_without_padding() {
        let bytes = [0xfb, 0xff, 0xfe, 0xff];
        assert_eq!(to_base64_url(&bytes), "-__-_w");
        assert_eq!(from_base64("-__-_w").unwrap(), bytes);
    }

    #[test]
    fn ignores_whitespace_and_rejects_malformed_input() {
        assert_eq!(from_base64(" Zm9v\n YmFy\t").unwrap(), b"foobar");
        let error = |text| from_base64(text).unwrap_err().message;
        assert!(error("Zm9*").contains("«*» (posición 4"));
        for text in ["Zm9vY", "Zg=", "Zg==="] {
            assert!(error(text).contains("Longitud"), "{text}");
        }
        assert!(error("Zg==Zg==").contains("«=»"));
    }

    #[test]
    fn detects_unprintable_text() {
        assert_eq!(printable_text(&[0xff, 0xfe]), None);
        assert_eq!(printable_text(&[0, 1, 2]), None);
        assert_eq!(printable_text("línea 1\n\tlínea 2 🚀".as_bytes()), Some("línea 1\n\tlínea 2 🚀"));
    }

    #[test]
    fn formats_hex_and_sizes() {
        assert_eq!(to_hex(&[0, 15, 255]), "00 0f ff");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1536), "1,5 KiB");
        assert_eq!(format_size(50 * 1024 * 1024), "50 MiB");
    }
}
