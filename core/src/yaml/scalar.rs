//! Which value a text without quotes stands for, in YAML 1.2 and 1.1.

use num_bigint::BigInt;
use regex::Regex;

use std::sync::LazyLock;

use super::Value;

pub fn plain(text: &str, version_1_1: bool) -> Value {
    let found = if version_1_1 { old(text) } else { core(text) };
    found.unwrap_or_else(|| Value::Text(text.to_owned()))
}

/// Value of a text with one of the tags of the schema, if it has that form.
pub fn tagged(text: &str, tag: &str, version_1_1: bool) -> Option<Value> {
    let value = plain(text, version_1_1);
    let fits = matches!(
        (&value, tag),
        (Value::Null, "null") | (Value::Bool(_), "bool") | (Value::Int(_), "int") | (Value::Float(_), "float") | (Value::Other(_), "timestamp")
    );
    fits.then_some(value)
}

fn integer(digits: &str, radix: u32) -> Option<Value> {
    Some(Value::Int(BigInt::parse_bytes(digits.as_bytes(), radix)?.to_string()))
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn unsigned(text: &str) -> &str {
    text.strip_prefix(['+', '-']).unwrap_or(text)
}

fn special(text: &str) -> Option<Value> {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Some(Value::Null),
        ".nan" | ".NaN" | ".NAN" => return Some(Value::Float(f64::NAN)),
        _ => {}
    }
    let infinite = matches!(unsigned(text), ".inf" | ".Inf" | ".INF");
    infinite.then(|| Value::Float(if text.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY }))
}

fn core(text: &str) -> Option<Value> {
    if let Some(value) = special(text) {
        return Some(value);
    }
    match text {
        "true" | "True" | "TRUE" => return Some(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Some(Value::Bool(false)),
        _ => {}
    }
    for (prefix, radix) in [("0o", 8), ("0x", 16)] {
        if let Some(digits) = text.strip_prefix(prefix).filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit())) {
            return integer(digits, radix);
        }
    }
    if is_digits(unsigned(text)) {
        return integer(text, 10);
    }
    float(text)
}

/// `1.5`, `.5`, `5.` or any of them, or an integer, with an exponent.
fn float(text: &str) -> Option<Value> {
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let (whole, decimals) = unsigned(mantissa).split_once('.').unwrap_or((unsigned(mantissa), ""));
    let optional = |text: &str| text.is_empty() || is_digits(text);
    let valid = optional(whole) && optional(decimals) && !(whole.is_empty() && decimals.is_empty()) && (exponent.is_some() || mantissa.contains('.'));
    let valid = valid && exponent.is_none_or(|exponent| is_digits(unsigned(exponent)));
    valid.then(|| text.parse().ok().map(Value::Float)).flatten()
}

fn old(text: &str) -> Option<Value> {
    if let Some(value) = special(text) {
        return Some(value);
    }
    match text {
        "Y" | "y" | "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => return Some(Value::Bool(true)),
        "N" | "n" | "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => return Some(Value::Bool(false)),
        _ => {}
    }
    let first = unsigned(text).as_bytes().first()?;
    if !first.is_ascii_digit() && *first != b'.' {
        return None;
    }
    let sign = if text.starts_with('-') { "-" } else { "" };
    let digits = unsigned(text).replace('_', "");
    let whole = |digits: &str, radix| integer(&format!("{sign}{digits}"), radix);
    for (prefix, radix) in [("0b", 2), ("0x", 16), ("0", 8)] {
        if let Some(rest) = digits.strip_prefix(prefix).filter(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_digit(radix))) {
            return whole(rest, radix);
        }
    }
    if is_digits(&digits) {
        return whole(&digits, 10);
    }
    if digits.contains(':') && !text.contains(['-', ' ']) || sign == "-" && digits.contains(':') {
        return sexagesimal(&digits, sign);
    }
    static TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\d{4}-\d{1,2}-\d{1,2}(?:(?:t|T|[ \t]+)\d{1,2}:\d{1,2}:\d{1,2}(?:\.\d+)?(?:[ \t]*(?:Z|[-+][012]?\d(?::?\d{2})?))?)?$").unwrap()
    });
    if TIMESTAMP.is_match(text) {
        return Some(Value::Other(text.to_owned()));
    }
    float(&format!("{sign}{digits}"))
}

/// Numbers in base 60, such as `190:20:30` or `1:20.5`.
fn sexagesimal(digits: &str, sign: &str) -> Option<Value> {
    let (whole, decimals) = digits.split_once('.').map_or((digits, None), |(whole, decimals)| (whole, Some(decimals)));
    let mut total = BigInt::ZERO;
    for (i, part) in whole.split(':').enumerate() {
        let valid = is_digits(part) && (i == 0 || (part.len() <= 2 && part.parse::<u8>().is_ok_and(|part| part < 60)));
        total = total * 60 + if valid { part.parse::<BigInt>().ok()? } else { return None };
    }
    match decimals {
        None => integer(&format!("{sign}{total}"), 10),
        Some(decimals) if decimals.is_empty() || is_digits(decimals) => format!("{sign}{total}.{decimals}").parse().ok().map(Value::Float),
        Some(_) => None,
    }
}
