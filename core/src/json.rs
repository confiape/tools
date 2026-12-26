//! Strict JSON parser that keeps the source text of numbers and strings.
//!
//! A tree of plain values is not enough: it rounds large numbers, drops
//! duplicate keys and loses how each value was written.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::{Error, Result, js};

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// Source text of a string (with its quotes), number, boolean or null.
    Literal(String),
    Array(Vec<Node>),
    Object(Vec<Entry>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Key as written, including the quotes.
    pub raw_key: String,
    pub key: String,
    pub value: Node,
}

impl Entry {
    pub fn new(key: impl Into<String>, value: Node) -> Self {
        let key = key.into();
        Self { raw_key: quote(&key), key, value }
    }
}

impl Node {
    pub fn null() -> Self {
        Self::Literal("null".into())
    }

    pub fn string(text: &str) -> Self {
        Self::Literal(quote(text))
    }

    pub fn bool(value: bool) -> Self {
        Self::Literal(value.to_string())
    }

    pub fn is_literal(&self) -> bool {
        matches!(self, Self::Literal(_))
    }
}

/// Keeps recursion well below the stack limit.
pub const MAX_DEPTH: usize = 1000;

/// Text with quotes and escapes, as `JSON.stringify` writes it.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Decodes a valid JSON string, quotes included. Lone surrogates become U+FFFD.
pub fn unquote(raw: &str) -> String {
    let body = &raw[1..raw.len() - 1];
    if !body.contains('\\') {
        return body.to_owned();
    }
    let mut out = String::with_capacity(body.len());
    let mut units: Vec<u16> = Vec::new();
    let mut chars = body.chars();
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        out.extend(char::decode_utf16(units.drain(..)).map(|c| c.unwrap_or('\u{fffd}')));
    };
    while let Some(c) = chars.next() {
        if c != '\\' {
            flush(&mut units, &mut out);
            out.push(c);
            continue;
        }
        let escape = chars.next().unwrap_or('\\');
        if escape == 'u' {
            let unit = chars.by_ref().take(4).fold(0, |unit, c| unit * 16 + c.to_digit(16).unwrap_or(0));
            units.push(unit as u16);
            continue;
        }
        flush(&mut units, &mut out);
        out.push(match escape {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'b' => '\u{8}',
            'f' => '\u{c}',
            other => other,
        });
    }
    flush(&mut units, &mut out);
    out
}

/// Length of the JSON number that `text` starts with.
fn number_len(text: &[u8]) -> Option<usize> {
    let digits = |from: usize| text[from.min(text.len())..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut at = usize::from(text.first() == Some(&b'-'));
    at += match text.get(at) {
        Some(b'0') => 1,
        Some(b'1'..=b'9') => digits(at),
        _ => return None,
    };
    if text.get(at) == Some(&b'.') && digits(at + 1) > 0 {
        at += 1 + digits(at + 1);
    }
    if matches!(text.get(at), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(text.get(at + 1), Some(b'+' | b'-')));
        let exponent = digits(at + 1 + sign);
        if exponent > 0 {
            at += 1 + sign + exponent;
        }
    }
    Some(at)
}

/// True when the text is exactly one JSON number.
pub fn is_number(text: &str) -> bool {
    number_len(text.as_bytes()) == Some(text.len())
}

struct Parser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

pub fn parse(source: &str) -> Result<Node> {
    let pos = if source.starts_with('\u{feff}') { 3 } else { 0 };
    let mut parser = Parser { source, bytes: source.as_bytes(), pos };
    let root = parser.value(0)?;
    parser.skip_space();
    if parser.pos < source.len() {
        return Err(parser.error(format!("contenido inesperado después del JSON: {}", parser.found())));
    }
    Ok(root)
}

impl Parser<'_> {
    fn error(&self, reason: impl Into<String>) -> Error {
        self.error_at(reason, self.pos)
    }

    fn error_at(&self, reason: impl Into<String>, at: usize) -> Error {
        Error::at(reason, self.source, at)
    }

    fn found(&self) -> String {
        match self.source[self.pos..].chars().next() {
            Some(c) => format!("«{c}»"),
            None => "el final del texto".into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn string(&mut self) -> Result<&str> {
        let start = self.pos;
        self.pos += 1;
        loop {
            match self.peek() {
                None => return Err(self.error_at("cadena sin cerrar", start)),
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(&self.source[start..self.pos]);
                }
                Some(b'\n' | b'\r') => return Err(self.error("salto de línea dentro de una cadena; usa \\n")),
                Some(0..=0x1f) => return Err(self.error("carácter de control sin escapar en una cadena")),
                Some(b'\\') => match self.bytes.get(self.pos + 1) {
                    Some(b'u') => {
                        let digits = self.bytes.get(self.pos + 2..self.pos + 6);
                        if !digits.is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit)) {
                            return Err(self.error("escape \\u incompleto: necesita 4 dígitos hexadecimales"));
                        }
                        self.pos += 6;
                    }
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => self.pos += 2,
                    _ => return Err(self.error("secuencia de escape no válida")),
                },
                Some(_) => self.pos += 1,
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Node> {
        if depth > MAX_DEPTH {
            return Err(self.error(format!("más de {MAX_DEPTH} niveles de anidamiento")));
        }
        self.skip_space();
        let start = self.pos;
        match self.peek() {
            Some(b'{') => return self.object(depth),
            Some(b'[') => return self.array(depth),
            Some(b'"') => return Ok(Node::Literal(self.string()?.to_owned())),
            _ => {}
        }
        if let Some(len) = number_len(&self.bytes[start..]) {
            let after = self.bytes.get(start + len);
            if after.is_some_and(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(b)) {
                return Err(self.error("número no válido"));
            }
            self.pos += len;
            return Ok(Node::Literal(self.source[start..self.pos].to_owned()));
        }
        let is_word = |b: &&u8| b.is_ascii_alphanumeric() || b"_$".contains(b);
        let word_len = self.bytes[start..].iter().take_while(is_word).count();
        let word = &self.source[start..start + word_len];
        if matches!(word, "true" | "false" | "null") {
            self.pos += word_len;
            return Ok(Node::Literal(word.to_owned()));
        }
        Err(self.error(match self.peek() {
            Some(b) if word_len > 0 && !b.is_ascii_digit() => format!("valor no válido «{word}»"),
            Some(b'\'') => "las cadenas usan comillas dobles, no simples".into(),
            Some(b'/') => "JSON no admite comentarios".into(),
            _ => format!("se esperaba un valor y se encontró {}", self.found()),
        }))
    }

    fn array(&mut self, depth: usize) -> Result<Node> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Node::Array(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.skip_space();
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Node::Array(items));
                }
                Some(b',') => {}
                _ => return Err(self.error(format!("se esperaba «,» o «]» y se encontró {}", self.found()))),
            }
            let comma = self.pos;
            self.pos += 1;
            self.skip_space();
            if self.peek() == Some(b']') {
                return Err(self.error_at("coma sobrante antes de «]»", comma));
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Node> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Node::Object(entries));
        }
        loop {
            self.skip_space();
            if self.peek() != Some(b'"') {
                return Err(self.error(format!("se esperaba una clave entre comillas dobles y se encontró {}", self.found())));
            }
            let raw_key = self.string()?.to_owned();
            self.skip_space();
            if self.peek() != Some(b':') {
                return Err(self.error(format!("se esperaba «:» después de la clave y se encontró {}", self.found())));
            }
            self.pos += 1;
            let value = self.value(depth + 1)?;
            entries.push(Entry { key: unquote(&raw_key), raw_key, value });
            self.skip_space();
            match self.peek() {
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Node::Object(entries));
                }
                Some(b',') => {}
                _ => return Err(self.error(format!("se esperaba «,» o «}}» y se encontró {}", self.found()))),
            }
            let comma = self.pos;
            self.pos += 1;
            self.skip_space();
            if self.peek() == Some(b'}') {
                return Err(self.error_at("coma sobrante antes de «}»", comma));
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    Spaces(usize),
    Tab,
}

impl Indent {
    /// Choices offered by every tool that indents.
    pub const LABELS: [&'static str; 3] = ["2", "4", "Tab"];

    pub fn from_choice(choice: usize) -> Self {
        [Self::Spaces(2), Self::Spaces(4), Self::Tab][choice]
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::Spaces(4) => "    ",
            Self::Spaces(_) => "  ",
            Self::Tab => "\t",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Format {
    pub indent: Indent,
    pub minify: bool,
    pub sort_keys: bool,
}

pub const PRETTY: Format = Format { indent: Indent::Spaces(2), minify: false, sort_keys: false };
pub const MINIFIED: Format = Format { indent: Indent::Spaces(2), minify: true, sort_keys: false };

pub fn stringify(root: &Node, format: Format) -> String {
    let mut out = String::new();
    write(root, 0, format, &mut out);
    out
}

fn write(node: &Node, depth: usize, format: Format, out: &mut String) {
    let newline = |depth: usize, out: &mut String| {
        if !format.minify {
            out.push('\n');
            (0..depth).for_each(|_| out.push_str(format.indent.unit()));
        }
    };
    match node {
        Node::Literal(raw) => out.push_str(raw),
        Node::Array(items) if items.is_empty() => out.push_str("[]"),
        Node::Object(entries) if entries.is_empty() => out.push_str("{}"),
        Node::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(depth + 1, out);
                write(item, depth + 1, format, out);
            }
            newline(depth, out);
            out.push(']');
        }
        Node::Object(entries) => {
            let mut order: Vec<&Entry> = entries.iter().collect();
            if format.sort_keys {
                order.sort_by(|a, b| js::compare(&a.key, &b.key));
            }
            out.push('{');
            for (i, entry) in order.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(depth + 1, out);
                out.push_str(&entry.raw_key);
                out.push_str(if format.minify { ":" } else { ": " });
                write(&entry.value, depth + 1, format, out);
            }
            newline(depth, out);
            out.push('}');
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scalar {
    /// Decoded text.
    String(String),
    /// Digits as written.
    Number(String),
    Bool(bool),
    Null,
}

pub fn scalar(raw: &str) -> Scalar {
    match raw {
        "null" => Scalar::Null,
        "true" => Scalar::Bool(true),
        "false" => Scalar::Bool(false),
        _ if raw.starts_with('"') => Scalar::String(unquote(raw)),
        _ => Scalar::Number(raw.to_owned()),
    }
}

/// Significant digits and exponent, so that 1.0, 1 and 10e-1 compare equal.
fn canonical_number(raw: &str) -> (bool, String, i128) {
    let (negative, raw) = raw.strip_prefix('-').map_or((false, raw), |rest| (true, rest));
    let (mantissa, exponent) = raw.split_once(['e', 'E']).unwrap_or((raw, "0"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    let significant = digits.trim_end_matches('0');
    if significant.is_empty() {
        return (false, String::new(), 0);
    }
    let exponent: i128 = exponent.parse().unwrap_or(i128::from(i64::MAX));
    (negative, significant.to_owned(), exponent - fraction.len() as i128 + (digits.len() - significant.len()) as i128)
}

/// Whether a JSON number survives being read as a double, which is what most programs do.
pub fn fits_double(raw: &str) -> bool {
    let value: f64 = raw.parse().unwrap_or(f64::NAN);
    value.is_finite() && canonical_number(raw) == canonical_number(&format!("{value:e}"))
}

/// Numbers that most programs would round.
pub fn imprecise_numbers(node: &Node) -> Vec<&str> {
    fn visit<'a>(node: &'a Node, out: &mut Vec<&'a str>) {
        match node {
            Node::Array(items) => items.iter().for_each(|item| visit(item, out)),
            Node::Object(entries) => entries.iter().for_each(|entry| visit(&entry.value, out)),
            Node::Literal(raw) => {
                if raw.starts_with(|c: char| c == '-' || c.is_ascii_digit()) && !fits_double(raw) {
                    out.push(raw);
                }
            }
        }
    }
    let mut out = Vec::new();
    visit(node, &mut out);
    out
}

/// Tree where the last value of a repeated key wins, in the place of the
/// first one. Calls `on_duplicate` with the path of each one.
pub fn without_duplicates(node: Node, on_duplicate: &mut dyn FnMut(String)) -> Node {
    dedupe(node, on_duplicate, &mut "$".to_owned())
}

fn dedupe(node: Node, on_duplicate: &mut dyn FnMut(String), path: &mut String) -> Node {
    let parent = path.len();
    match node {
        Node::Literal(_) => node,
        Node::Array(items) => {
            let items = items.into_iter().enumerate().map(|(i, item)| {
                path.push_str(&format!("[{i}]"));
                let item = dedupe(item, on_duplicate, path);
                path.truncate(parent);
                item
            });
            Node::Array(items.collect())
        }
        Node::Object(entries) => {
            let mut places: HashMap<String, usize> = HashMap::with_capacity(entries.len());
            let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
            for mut entry in entries {
                push_child_path(path, &entry.key);
                let known = places.get(&entry.key).copied();
                if known.is_some() {
                    on_duplicate(path.clone());
                }
                entry.value = dedupe(entry.value, on_duplicate, path);
                path.truncate(parent);
                match known {
                    Some(at) => out[at] = entry,
                    None => {
                        places.insert(entry.key.clone(), out.len());
                        out.push(entry);
                    }
                }
            }
            Node::Object(out)
        }
    }
}

/// Path for messages: `$.a.b`, `$["odd key"]`.
pub fn push_child_path(path: &mut String, key: &str) {
    static SIMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}_$][\p{L}\p{N}_$-]*$").unwrap());
    if SIMPLE.is_match(key) {
        path.push('.');
        path.push_str(key);
    } else {
        path.push_str(&format!("[{}]", quote(key)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"b":[1,2,{"c":null}],"a":{"z":true,"y":"x"},"e":[],"o":{}}"#;

    fn format(source: &str, format: Format) -> String {
        stringify(&parse(source).unwrap(), format)
    }

    #[test]
    fn indents_like_json_stringify() {
        let two = "{\n  \"b\": [\n    1,\n    2,\n    {\n      \"c\": null\n    }\n  ],\n  \"a\": {\n    \"z\": true,\n    \"y\": \"x\"\n  },\n  \"e\": [],\n  \"o\": {}\n}";
        assert_eq!(format(SAMPLE, PRETTY), two);
        assert_eq!(format(SAMPLE, Format { indent: Indent::Spaces(4), ..PRETTY }), two.replace("  ", "    "));
        assert_eq!(format(SAMPLE, Format { indent: Indent::Tab, ..PRETTY }), two.replace("  ", "\t"));
    }

    #[test]
    fn minifies_and_sorts_keys_at_every_level() {
        assert_eq!(format(&format(SAMPLE, PRETTY), MINIFIED), SAMPLE);
        assert_eq!(format(r#"{"b":{"d":1,"c":2},"a":[3,1]}"#, Format { sort_keys: true, ..MINIFIED }), r#"{"a":[3,1],"b":{"c":2,"d":1}}"#);
    }

    #[test]
    fn preserves_what_plain_values_would_lose() {
        for source in [r#"{"n":12345678901234567890,"f":1.0,"e":1E400}"#, r#"{"b":1,"2":0,"1":0}"#, r#"{"a":1,"a":2}"#, r#""\u00e9\/""#] {
            assert_eq!(format(source, MINIFIED), source);
        }
    }

    #[test]
    fn accepts_any_top_level_value_and_a_bom() {
        for source in ["null", "-0.5e+3", r#""x""#, " [ ] ", "\u{feff}{}"] {
            assert!(parse(source).is_ok(), "{source}");
        }
    }

    #[test]
    fn reports_line_and_column() {
        let error = parse("{\n  \"a\": 1,\n  \"b\": oops\n}").unwrap_err();
        assert_eq!(error.message, "Línea 3, columna 8: valor no válido «oops»");
        // Counts characters, with any line ending.
        let error = parse("[\"a\",\r\n\"🚀\" x]").unwrap_err();
        assert!(error.message.starts_with("Línea 2, columna 5:"), "{error}");
    }

    #[test]
    fn explains_each_syntax_error() {
        for (source, reason) in [
            ("", "final del texto"),
            ("[1,]", "coma sobrante"),
            (r#"{"a":1,}"#, "coma sobrante"),
            ("{a:1}", "clave entre comillas"),
            ("{'a':1}", "clave entre comillas"),
            ("['a']", "comillas dobles"),
            (r#"{"a" 1}"#, "«:»"),
            ("[1 2]", "«,» o «]»"),
            (r#""abc"#, "sin cerrar"),
            ("\"a\nb\"", "salto de línea"),
            (r#""\x""#, "escape no válida"),
            (r#""\u12G4""#, "\\u incompleto"),
            ("01", "número no válido"),
            ("1.", "número no válido"),
            ("1 2", "después del JSON"),
            ("// x\n1", "comentarios"),
            ("undefined", "undefined"),
            ("NaN", "NaN"),
        ] {
            let error = parse(source).unwrap_err();
            assert!(error.reason.contains(reason), "{source}: {error}");
        }
    }

    #[test]
    fn fails_cleanly_on_extreme_nesting() {
        // With the stack that the app gives to each tool. The one of a test is too small for this on Windows.
        let work = || assert!(parse(&"[".repeat(100_000)).unwrap_err().reason.contains("anidamiento"));
        std::thread::Builder::new().stack_size(64 << 20).spawn(work).unwrap().join().unwrap();
    }

    #[test]
    fn rejects_what_json_rejects() {
        for source in ["-", "+1", ".5", "[,1]", "{}{}", "tru", "[1,,2]", r#"{"a"}"#, "\u{a0}1", "-01", "1e", "\"\t\""] {
            assert!(parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn knows_which_numbers_a_double_cannot_hold() {
        for raw in ["0", "-0", "1.0", "1e3", "0.1", "9007199254740992", "1.50E-7", "100000000000000000000000"] {
            assert!(fits_double(raw), "{raw}");
        }
        for raw in ["9007199254740993", "12345678901234567890", "1e400", "0.12345678901234567891", "1e-400"] {
            assert!(!fits_double(raw), "{raw}");
        }
    }

    #[test]
    fn recognizes_numbers() {
        for text in ["0", "-1.5e+3"] {
            assert!(is_number(text), "{text}");
        }
        for text in ["", "01", "+1", ".5", "1.", "0x10", "1 "] {
            assert!(!is_number(text), "{text}");
        }
    }

    #[test]
    fn decodes_strings() {
        assert_eq!(unquote(r#""\u00f1 \ud83d\ude80 \n\/ \ud800""#), "ñ 🚀 \n/ \u{fffd}");
        assert_eq!(quote("\u{1}\"\\\n"), r#""\u0001\"\\\n""#);
    }

    #[test]
    fn reports_duplicate_keys_and_keeps_the_last_value() {
        let mut paths = Vec::new();
        let node = without_duplicates(parse(r#"{"a":1,"b":[{"x y":1,"x y":2}],"a":3}"#).unwrap(), &mut |path| paths.push(path));
        assert_eq!(stringify(&node, MINIFIED), r#"{"a":3,"b":[{"x y":2}]}"#);
        assert_eq!(paths, [r#"$.b[0]["x y"]"#, "$.a"]);
    }
}
