use crate::encoding::to_hex;
use crate::tools::hex_text::parse_hex;
use crate::ui::Ui;
use crate::{Error, Result, js};

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const BASE58: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Base58 is quadratic, and is meant for short identifiers.
pub const BASE58_MAX: usize = 8192;

pub fn encode_base32(bytes: &[u8], padding: bool) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer = 0u32;
    let mut bits = 0;
    for &byte in bytes {
        buffer = buffer << 8 | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[(buffer >> bits & 31) as usize] as char);
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(BASE32[(buffer << (5 - bits) & 31) as usize] as char);
    }
    while padding && !out.len().is_multiple_of(8) {
        out.push('=');
    }
    out
}

/// Case-insensitive; ignores spaces and hyphens; padding is optional.
pub fn decode_base32(input: &str) -> Result<Vec<u8>> {
    let compact: String = input.chars().filter(|&c| !js::is_space(c) && c != '-').flat_map(char::to_uppercase).collect();
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for c in compact.trim_end_matches('=').chars() {
        let value = BASE32.iter().position(|&digit| digit as char == c);
        let value = value.ok_or_else(|| Error::new(format!("«{c}» no pertenece al alfabeto Base32 (A-Z y 2-7)")))?;
        buffer = buffer << 5 | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits & 255) as u8);
        }
        buffer &= (1 << bits) - 1;
    }
    // Five or more leftover bits mean a character that encodes nothing.
    if bits >= 5 {
        return Err(Error::new("Longitud de Base32 no válida: el texto está incompleto"));
    }
    Ok(out)
}

/// Digits in base `to` of a number in base `from`, keeping the leading zeros.
fn change_base(digits: &[u8], from: u32, to: u32) -> Result<Vec<u8>> {
    if digits.len() > BASE58_MAX {
        return Err(Error::new(format!("Base58 está pensado para datos cortos: el máximo aquí es {BASE58_MAX} bytes")));
    }
    let mut out: Vec<u8> = Vec::new();
    for &digit in digits {
        let mut carry = u32::from(digit);
        for place in &mut out {
            carry += u32::from(*place) * from;
            *place = (carry % to) as u8;
            carry /= to;
        }
        while carry > 0 {
            out.push((carry % to) as u8);
            carry /= to;
        }
    }
    out.extend(digits.iter().take_while(|&&digit| digit == 0));
    out.reverse();
    Ok(out)
}

pub fn encode_base58(bytes: &[u8]) -> Result<String> {
    Ok(change_base(bytes, 256, 58)?.into_iter().map(|digit| BASE58[usize::from(digit)] as char).collect())
}

pub fn decode_base58(input: &str) -> Result<Vec<u8>> {
    let digit = |c: char| {
        let value = BASE58.iter().position(|&digit| digit as char == c).map(|value| value as u8);
        value.ok_or_else(|| Error::new(format!("«{c}» no pertenece al alfabeto Base58 (no se usan 0, O, I ni l)")))
    };
    let digits: Vec<u8> = input.chars().filter(|&c| !js::is_space(c)).map(digit).collect::<Result<_>>()?;
    change_base(&digits, 58, 256)
}

pub fn show(ui: &mut Ui) {
    let (base58, decoding, hex, padding) = ui.flow(|ui| {
        let base58 = ui.segmented("base", "Base", &["Base32", "Base58"]) == 1;
        let decoding = ui.segmented("action", "Acción", &["Codificar", "Decodificar"]) == 1;
        let hex = ui.labelled("plain", if decoding { "Resultado como" } else { "Entrada como" }, &["Texto", "Hex"]) == 1;
        let padding = base58 || decoding || ui.check("padding", "Relleno (=)", true);
        (base58, decoding, hex, padding)
    });
    let source = ui.text("source");
    let mut binary = false;
    let result = if decoding {
        let bytes = if base58 { decode_base58(&source) } else { decode_base32(&source) };
        bytes.map(|bytes| match std::str::from_utf8(&bytes) {
            Ok(text) if !hex => text.to_owned(),
            _ => {
                binary = !hex;
                to_hex(&bytes)
            }
        })
    } else {
        let bytes = if hex { parse_hex(&source) } else { Ok(source.as_bytes().to_vec()) };
        bytes.and_then(|bytes| if base58 { encode_base58(&bytes) } else { Ok(encode_base32(&bytes, padding)) })
    };
    if let Err(error) = &result {
        ui.error(error, "");
    }
    if binary {
        ui.note("Los bytes no son texto UTF-8, así que se muestran en hexadecimal.");
    }
    ui.split(|ui| {
        ui.panel("source", "Entrada").invalid(result.is_err());
        ui.output("Resultado", result.unwrap_or_default());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn sample(length: usize) -> Vec<u8> {
        (0..length).map(|i| ((i * 197 + length * 13) % 256) as u8).collect()
    }

    #[test]
    fn matches_the_rfc_4648_vectors() {
        for (plain, encoded) in [("", ""), ("f", "MY======"), ("fo", "MZXQ===="), ("foo", "MZXW6==="), ("foob", "MZXW6YQ="), ("fooba", "MZXW6YTB"), ("foobar", "MZXW6YTBOI======")] {
            assert_eq!(encode_base32(plain.as_bytes(), true), encoded);
            assert_eq!(decode_base32(encoded).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn base32_is_lenient_but_rejects_errors() {
        assert_eq!(decode_base32("mzxw 6ytb-oi").unwrap(), b"foobar");
        assert_eq!(encode_base32(b"f", false), "MY");
        assert!(decode_base32("MZ1W").unwrap_err().message.contains("«1»"));
        assert!(decode_base32("MY=A").unwrap_err().message.contains("«=»"));
        for input in ["A", "AAA", "AAAAAA"] {
            assert!(decode_base32(input).unwrap_err().message.contains("Longitud"), "{input}");
        }
    }

    #[test]
    fn matches_the_bitcoin_core_vectors() {
        for (hex, encoded) in [
            ("", ""),
            ("61", "2g"),
            ("626262", "a3gV"),
            ("73696d706c792061206c6f6e6720737472696e67", "2cFupjhnEsSn59qHXstmK2ffpLv2"),
            ("00eb15231dfceb60925886b67d065299925915aeb172c06647", "1NS17iag9jJgTHD1VXjvLCEnZuQ3rJDE9L"),
            ("00000000000000000000", "1111111111"),
        ] {
            assert_eq!(encode_base58(&parse_hex(hex).unwrap()).unwrap(), encoded);
            assert_eq!(decode_base58(encoded).unwrap(), parse_hex(hex).unwrap());
        }
    }

    #[test]
    fn base58_rejects_ambiguous_characters_and_long_input() {
        for c in ["0", "O", "I", "l", "ñ"] {
            assert!(decode_base58(&format!("2g{c}")).unwrap_err().message.contains(&format!("«{c}»")));
        }
        assert!(encode_base58(&vec![0; BASE58_MAX + 1]).unwrap_err().message.contains("máximo"));
    }

    #[test]
    fn round_trips_every_length() {
        for length in 0..40 {
            assert_eq!(decode_base32(&encode_base32(&sample(length), true)).unwrap(), sample(length));
            assert_eq!(decode_base58(&encode_base58(&sample(length)).unwrap()).unwrap(), sample(length));
        }
        assert_eq!(decode_base58(&encode_base58(&[0, 0, 5]).unwrap()).unwrap(), [0, 0, 5]);
    }

    #[test]
    fn shows_binary_results_in_hex() {
        let mut tool = Driver::new(show);
        tool.choose("action", 1).type_in("source", "74======");
        assert_eq!(tool.output("Resultado"), "ff");
        assert!(tool.view.find("note").is_some());
    }
}
