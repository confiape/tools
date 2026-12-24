//! TOML 1.1 reader, with the rules and error positions of smol-toml, and writer.

use std::collections::HashMap;

use num_bigint::BigUint;

use super::xml::child_path;
use crate::json::{Entry, MAX_DEPTH, Node, Scalar, quote, scalar};
use crate::warnings::Warnings;
use crate::{Error, Result, js};

enum Value {
    Literal(Node),
    Date(String),
    Float(f64),
    Array(Vec<Value>),
    /// Inline table: nothing can be added to it later.
    Table(usize),
}

enum Slot {
    Value(Value),
    Table(usize),
    /// Table defined with `[[name]]`, once per element.
    Tables(Vec<usize>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// `a.b = 1`
    Dotted,
    /// `[a.b]`
    Header,
    /// Parent named by `[[a.b]]`.
    Implicit,
}

struct Table {
    entries: Vec<(String, Slot)>,
    places: HashMap<String, usize>,
    origin: Origin,
    defined: bool,
}

const REPEATED: &str = "clave o tabla repetida";

struct Reader<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
    tables: Vec<Table>,
}

pub fn read(source: &str, warnings: &mut Warnings) -> Result<Node> {
    let pos = if source.starts_with('\u{feff}') { 3 } else { 0 };
    let mut reader = Reader { source, bytes: source.as_bytes(), pos, depth: 0, tables: Vec::new() };
    let root = reader.new_table(Origin::Header);
    reader.document(root)?;
    let mut tables: Vec<_> = reader.tables.into_iter().map(|table| table.entries).collect();
    Ok(table_node(&mut tables, root, "$", warnings))
}

fn table_node(tables: &mut [Vec<(String, Slot)>], id: usize, path: &str, warnings: &mut Warnings) -> Node {
    let entries = std::mem::take(&mut tables[id]).into_iter().map(|(key, slot)| {
        let path = child_path(path, &key);
        let value = match slot {
            Slot::Table(id) => table_node(tables, id, &path, warnings),
            Slot::Tables(ids) => Node::Array(ids.into_iter().enumerate().map(|(i, id)| table_node(tables, id, &format!("{path}[{i}]"), warnings)).collect()),
            Slot::Value(value) => value_node(tables, value, &path, warnings),
        };
        Entry::new(key, value)
    });
    Node::Object(entries.collect())
}

fn value_node(tables: &mut [Vec<(String, Slot)>], value: Value, path: &str, warnings: &mut Warnings) -> Node {
    match value {
        Value::Literal(node) => node,
        Value::Table(id) => table_node(tables, id, path, warnings),
        Value::Array(items) => Node::Array(items.into_iter().enumerate().map(|(i, item)| value_node(tables, item, &format!("{path}[{i}]"), warnings)).collect()),
        Value::Date(text) => {
            warnings.add("dates", format!("{path}: JSON no tiene fechas, quedó como texto"));
            Node::string(&text)
        }
        Value::Float(value) if !value.is_finite() => {
            let name = if value.is_nan() { "nan" } else { "inf" };
            warnings.add("infinite", format!("{path}: {name} no existe en JSON, quedó como texto"));
            Node::string(&js::number(value))
        }
        Value::Float(value) => {
            let raw = if value == 0.0 && value.is_sign_negative() { "-0".into() } else { js::number(value) };
            Node::Literal(if raw.contains(['.', 'e']) { raw } else { format!("{raw}.0") })
        }
    }
}

impl<'a> Reader<'a> {
    fn fail<T>(&self, reason: &str, at: usize) -> Result<T> {
        Err(Error::at(reason, self.source, at))
    }

    fn at(&self, pos: usize) -> Option<u8> {
        self.bytes.get(pos).copied()
    }

    fn here(&self) -> Option<u8> {
        self.at(self.pos)
    }

    fn slice(&self, start: usize) -> &'a str {
        &self.source[start..self.pos]
    }

    fn is_newline(&self) -> bool {
        self.here() == Some(b'\n') || (self.here() == Some(b'\r') && self.at(self.pos + 1) == Some(b'\n'))
    }

    fn new_table(&mut self, origin: Origin) -> usize {
        self.tables.push(Table { entries: Vec::new(), places: HashMap::new(), origin, defined: false });
        self.tables.len() - 1
    }

    fn slot(&self, table: usize, key: &str) -> Option<&Slot> {
        let table = &self.tables[table];
        table.places.get(key).map(|&at| &table.entries[at].1)
    }

    fn insert(&mut self, table: usize, key: &str, slot: Slot) {
        let table = &mut self.tables[table];
        table.places.insert(key.to_owned(), table.entries.len());
        table.entries.push((key.to_owned(), slot));
    }

    fn skip_blanks(&mut self) {
        while matches!(self.here(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    /// Skips blanks and comments, and line breaks too if `lines`.
    fn skip(&mut self, lines: bool) -> Result<()> {
        loop {
            self.skip_blanks();
            if lines && self.is_newline() {
                self.pos += 1;
            } else if self.here() == Some(b'#') {
                while let Some(byte) = self.here()
                    && !self.is_newline()
                {
                    if (byte < 0x20 && byte != b'\t') || byte == 0x7f {
                        return self.fail("carácter de control no permitido", self.pos);
                    }
                    self.pos += 1;
                }
            } else if lines && self.here() == Some(b'\n') {
                self.pos += 1;
            } else {
                return Ok(());
            }
        }
    }

    fn document(&mut self, root: usize) -> Result<()> {
        let mut current = root;
        self.skip(true)?;
        while self.pos < self.bytes.len() {
            if self.here() == Some(b'[') {
                self.pos += 1;
                let is_array = self.here() == Some(b'[');
                self.pos += usize::from(is_array);
                let start = self.pos;
                let key = self.key(b']')?;
                if is_array {
                    if self.here() != Some(b']') {
                        return self.fail("falta «]]»", self.pos);
                    }
                    self.pos += 1;
                }
                current = match self.open_table(root, &key, is_array) {
                    Some(table) => table,
                    None => return self.fail(REPEATED, start),
                };
            } else {
                let start = self.pos;
                let key = self.key(b'=')?;
                let Some(table) = self.open_dotted(current, &key) else { return self.fail(REPEATED, start) };
                self.skip_blanks();
                let value = self.value(None)?;
                self.insert(table, &key[key.len() - 1], Slot::Value(value));
            }
            self.skip(false)?;
            if self.pos < self.bytes.len() && !self.is_newline() {
                return self.fail("sobra contenido después del valor; cada clave va en su línea", self.pos);
            }
            self.skip(true)?;
        }
        Ok(())
    }

    /// Table where a header leaves the keys that follow it.
    fn open_table(&mut self, root: usize, key: &[String], is_array: bool) -> Option<usize> {
        let (last, parents) = key.split_last()?;
        let mut table = root;
        for name in parents {
            table = match self.slot(table, name) {
                Some(Slot::Value(_)) => return None,
                Some(Slot::Table(id)) => *id,
                Some(Slot::Tables(ids)) => *ids.last()?,
                None => {
                    let id = self.new_table(if is_array { Origin::Implicit } else { Origin::Header });
                    self.insert(table, name, Slot::Table(id));
                    id
                }
            };
        }
        let known = self.tables[table].places.get(last).copied();
        if is_array {
            let id = self.new_table(Origin::Header);
            self.tables[id].defined = true;
            match known {
                None => self.insert(table, last, Slot::Tables(vec![id])),
                Some(at) => match &mut self.tables[table].entries[at].1 {
                    Slot::Tables(ids) => ids.push(id),
                    _ => return None,
                },
            }
            return Some(id);
        }
        let id = match known.map(|at| &self.tables[table].entries[at].1) {
            None => {
                let id = self.new_table(Origin::Header);
                self.insert(table, last, Slot::Table(id));
                id
            }
            Some(Slot::Table(id)) => *id,
            Some(_) => return None,
        };
        let found = &mut self.tables[id];
        if found.defined || found.origin == Origin::Dotted {
            return None;
        }
        found.defined = true;
        Some(id)
    }

    /// Table where a key with dots puts its value.
    fn open_dotted(&mut self, mut table: usize, key: &[String]) -> Option<usize> {
        let (last, parents) = key.split_last()?;
        for name in parents {
            table = match self.slot(table, name) {
                Some(Slot::Table(id)) if self.tables[*id].origin != Origin::Header => *id,
                Some(_) => return None,
                None => {
                    let id = self.new_table(Origin::Dotted);
                    self.insert(table, name, Slot::Table(id));
                    id
                }
            };
        }
        self.slot(table, last).is_none().then_some(table)
    }

    /// Reads a key and the character that ends it.
    fn key(&mut self, end: u8) -> Result<Vec<String>> {
        let start = self.pos;
        let mut parts: Vec<String> = Vec::new();
        // Whether a part was just read, so that only "." or the end can follow.
        let mut complete = false;
        loop {
            self.skip_blanks();
            match self.here() {
                None | Some(0) => return self.fail("la clave no tiene «=»", start),
                Some(byte) if byte == end => {
                    if !complete {
                        return self.fail("la clave está incompleta", self.pos);
                    }
                    self.pos += 1;
                    return Ok(parts);
                }
                Some(b'.') => {
                    if !complete {
                        return self.fail("falta la clave antes de «=» o «.»", self.pos);
                    }
                    complete = false;
                    self.pos += 1;
                    if parts.len() >= MAX_DEPTH {
                        return self.fail("demasiados niveles de anidamiento", self.pos);
                    }
                }
                Some(quote @ (b'"' | b'\'')) if !complete => {
                    if self.at(self.pos + 1) == Some(quote) && self.at(self.pos + 2) == Some(quote) {
                        return self.fail("una clave no puede ocupar varias líneas", self.pos);
                    }
                    parts.push(self.string()?);
                    complete = true;
                }
                Some(byte) if !complete && is_bare(byte) => {
                    let from = self.pos;
                    while self.here().is_some_and(is_bare) {
                        self.pos += 1;
                    }
                    parts.push(self.slice(from).to_owned());
                    complete = true;
                }
                Some(_) => return self.fail("carácter no válido en la clave; ponla entre comillas", self.pos),
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        const ESCAPE: &str = "secuencia de escape no válida";
        let start = self.pos;
        let quote = self.bytes[start];
        self.pos += 1;
        let is_literal = quote == b'\'';
        let is_multiline = self.here() == Some(quote) && self.at(self.pos + 1) == Some(quote);
        if is_multiline {
            self.pos += 2;
            if self.is_newline() {
                self.pos += if self.here() == Some(b'\r') { 2 } else { 1 };
            }
        }
        let mut out: Vec<u8> = Vec::new();
        while let Some(byte) = self.here() {
            if is_multiline && self.is_newline() {
                out.push(byte);
                self.pos += 1;
                if byte == b'\r' {
                    out.push(b'\n');
                    self.pos += 1;
                }
            } else if (byte < 0x20 && byte != b'\t') || byte == 0x7f {
                return self.fail("carácter de control no permitido", self.pos);
            } else if byte == quote && (!is_multiline || (self.at(self.pos + 1) == Some(quote) && self.at(self.pos + 2) == Some(quote))) {
                self.pos += 1;
                if is_multiline {
                    self.pos += 2;
                    // Up to two quotes can be part of the text.
                    for _ in 0..2 {
                        if self.here() == Some(quote) {
                            out.push(quote);
                            self.pos += 1;
                        }
                    }
                }
                return Ok(String::from_utf8(out).expect("whole characters were copied"));
            } else if byte != b'\\' || is_literal {
                out.push(byte);
                self.pos += 1;
            } else {
                let escape = self.pos;
                self.pos += 1;
                let next = self.here();
                if let Some(kind @ (b'x' | b'u' | b'U')) = next {
                    self.pos += 1;
                    let c = self.unicode(match kind {
                        b'x' => 2,
                        b'u' => 4,
                        _ => 8,
                    })?;
                    match c {
                        Some(c) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                        None => return self.fail("escape Unicode no válido", escape),
                    }
                    continue;
                }
                if is_multiline && (matches!(next, Some(b' ' | b'\t')) || self.is_newline()) {
                    // The line break and the blanks after it do not count.
                    self.skip_blanks();
                    if self.here().is_some() && !self.is_newline() {
                        return self.fail(ESCAPE, escape);
                    }
                    while matches!(self.here(), Some(b' ' | b'\t')) || self.is_newline() {
                        self.pos += if self.here() == Some(b'\r') { 2 } else { 1 };
                    }
                    continue;
                }
                out.push(match next {
                    Some(b'b') => 8,
                    Some(b't') => b'\t',
                    Some(b'n') => b'\n',
                    Some(b'f') => 12,
                    Some(b'r') => b'\r',
                    Some(b'e') => 27,
                    Some(byte @ (b'"' | b'\\')) => byte,
                    None => break,
                    Some(byte) if byte < 0x20 => return self.fail("carácter de control no permitido", self.pos),
                    Some(_) => return self.fail(ESCAPE, self.pos),
                });
                self.pos += 1;
            }
        }
        self.fail("texto sin cerrar", start)
    }

    fn unicode(&mut self, length: usize) -> Result<Option<char>> {
        let mut value: u32 = 0;
        for _ in 0..length {
            match self.here().and_then(|byte| (byte as char).to_digit(16)) {
                Some(digit) => value = (value << 4) | digit,
                None => return self.fail("escape Unicode no válido", self.pos),
            }
            self.pos += 1;
        }
        Ok(char::from_u32(value))
    }

    /// Reads a value. Inside a structure, `end` is the character that closes it.
    fn value(&mut self, end: Option<u8>) -> Result<Value> {
        let start = self.pos;
        let mut word = |text: &str| {
            let found = self.bytes[start..].starts_with(text.as_bytes());
            if found {
                self.pos += text.len();
            }
            found
        };
        match self.bytes.get(start) {
            Some(b't') if word("true") => return Ok(Value::Literal(Node::bool(true))),
            Some(b'f') if word("false") => return Ok(Value::Literal(Node::bool(false))),
            Some(b'"' | b'\'') => return Ok(Value::Literal(Node::string(&self.string()?))),
            Some(b'[' | b'{') => {
                if self.depth == MAX_DEPTH {
                    return self.fail("demasiados niveles de anidamiento", start);
                }
                self.depth += 1;
                let value = if self.here() == Some(b'[') { self.array() } else { self.inline_table() };
                self.depth -= 1;
                return value;
            }
            _ => {}
        }
        let digits = |range: std::ops::Range<usize>| range.clone().all(|i| self.at(start + i).is_some_and(|byte| byte.is_ascii_digit()));
        if self.at(start + 4) == Some(b'-') && self.at(start + 7) == Some(b'-') && digits(0..4) {
            return self.date();
        }
        if self.at(start + 2) == Some(b':') && digits(0..2) {
            let time = self.time()?;
            return Ok(Value::Date(time));
        }
        self.number(end)
    }

    fn array(&mut self) -> Result<Value> {
        let start = self.pos;
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip(true)?;
            match self.here() {
                None => return self.fail("lista [ ] sin cerrar", start),
                Some(b']') => break,
                Some(_) => items.push(self.value(Some(b']'))?),
            }
            self.skip(true)?;
            match self.here() {
                Some(b']') => break,
                Some(b',') => self.pos += 1,
                _ => return self.fail("se esperaba «,» o el cierre", self.pos),
            }
        }
        self.pos += 1;
        Ok(Value::Array(items))
    }

    fn inline_table(&mut self) -> Result<Value> {
        let start = self.pos;
        self.pos += 1;
        let table = self.new_table(Origin::Header);
        loop {
            self.skip(true)?;
            match self.here() {
                None => return self.fail("tabla { } sin cerrar", start),
                Some(b'}') => break,
                Some(_) => {}
            }
            let at = self.pos;
            let key = self.key(b'=')?;
            let Some(parent) = self.open_dotted(table, &key) else { return self.fail(REPEATED, at) };
            self.skip_blanks();
            let value = self.value(Some(b'}'))?;
            self.insert(parent, &key[key.len() - 1], Slot::Value(value));
            self.skip(true)?;
            match self.here() {
                Some(b'}') => break,
                Some(b',') => self.pos += 1,
                _ => return self.fail("se esperaba «,» o el cierre", self.pos),
            }
        }
        self.pos += 1;
        Ok(Value::Table(table))
    }

    fn date(&mut self) -> Result<Value> {
        const DATE: &str = "fecha u hora no válida";
        let start = self.pos;
        let part = |from: usize, length: usize| {
            let digits = self.source.get(start + from..start + from + length)?;
            digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| digits.parse::<u32>().ok())?
        };
        let (Some(year), Some(month @ 1..=12), Some(day)) = (part(0, 4), part(5, 2), part(8, 2)) else { return self.fail(DATE, start) };
        let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            2 if is_leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if day == 0 || day > days {
            return self.fail(DATE, start);
        }
        self.pos += 10;
        let date = self.slice(start);
        let has_time = match self.here() {
            Some(b'T' | b't') => true,
            Some(b' ') => self.at(self.pos + 1).is_some_and(|byte| byte.is_ascii_digit()),
            _ => false,
        };
        if !has_time {
            return Ok(Value::Date(date.into()));
        }
        self.pos += 1;
        let time = self.time().or_else(|_| self.fail(DATE, start))?;
        let offset_start = self.pos;
        let offset = match self.here() {
            Some(b'Z' | b'z') => {
                self.pos += 1;
                "Z"
            }
            Some(b'+' | b'-') => {
                let Some(text) = self.source.get(offset_start..offset_start + 6) else { return self.fail(DATE, start) };
                if clock(&text[1..]).is_none() {
                    return self.fail(DATE, start);
                }
                self.pos += 6;
                text
            }
            _ => "",
        };
        Ok(Value::Date(format!("{date}T{time}{offset}")))
    }

    /// Time as "hh:mm:ss.mmm".
    fn time(&mut self) -> Result<String> {
        let start = self.pos;
        let part = |reader: &Self, from: usize, to: usize| reader.source.get(from..to).filter(|text| text.len() == to - from).map(str::to_owned);
        let Some(minutes) = part(self, start, start + 5).filter(|text| clock(text).is_some()) else { return self.fail("fecha u hora no válida", start) };
        self.pos += 5;
        let mut seconds = "00".to_owned();
        let mut fraction = String::new();
        if self.here() == Some(b':') {
            seconds = match part(self, self.pos + 1, self.pos + 3).filter(|text| clock(&format!("00:{text}")).is_some()) {
                Some(seconds) => seconds,
                None => return self.fail("fecha u hora no válida", start),
            };
            self.pos += 3;
            if self.here() == Some(b'.') {
                self.pos += 1;
                let from = self.pos;
                while self.here().is_some_and(|byte| byte.is_ascii_digit()) {
                    self.pos += 1;
                }
                fraction = self.slice(from).to_owned();
                if fraction.is_empty() {
                    return self.fail("fecha u hora no válida", start);
                }
            }
        }
        fraction.push_str("000");
        Ok(format!("{minutes}:{seconds}.{}", &fraction[..3]))
    }

    fn is_end(&self, end: Option<u8>) -> bool {
        match self.here() {
            None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'#') => true,
            Some(b',') => end.is_some(),
            byte => byte == end,
        }
    }

    fn number(&mut self, end: Option<u8>) -> Result<Value> {
        const VALUE: &str = "valor no válido; el texto va entre comillas";
        const UNDERSCORE: &str = "guion bajo mal puesto en un número";
        const CHARACTER: &str = "carácter no válido en un número";
        const UNFINISHED: &str = "número incompleto";
        let start = self.pos;
        let sign = self.here().filter(|byte| matches!(byte, b'+' | b'-'));
        self.pos += usize::from(sign.is_some());
        let rest = &self.bytes[self.pos..];
        if rest.starts_with(b"inf") || rest.starts_with(b"nan") {
            self.pos += 3;
            let value = if rest[0] == b'n' { f64::NAN } else { f64::INFINITY };
            return Ok(Value::Float(if sign == Some(b'-') { -value } else { value }));
        }
        if !rest.first().is_some_and(u8::is_ascii_digit) {
            return self.fail(VALUE, start);
        }
        if sign.is_none() && rest[0] == b'0' {
            let radix = match rest.get(1) {
                Some(b'x') => 16,
                Some(b'o') => 8,
                Some(b'b') => 2,
                _ => 0,
            };
            if radix > 0 {
                self.pos += 2;
                let from = self.pos;
                let mut can_end = false;
                while !self.is_end(end) {
                    let byte = self.bytes[self.pos];
                    if byte == b'_' && !can_end {
                        return self.fail(UNDERSCORE, self.pos);
                    }
                    if byte != b'_' && !(byte as char).is_digit(radix) {
                        return self.fail(CHARACTER, self.pos);
                    }
                    can_end = byte != b'_';
                    self.pos += 1;
                }
                if !can_end {
                    return self.fail(UNFINISHED, self.pos);
                }
                return Ok(Value::Literal(Node::Literal(to_decimal(self.slice(from), radix))));
            }
        }
        // Digits, a fraction and an exponent, each with underscores only between digits.
        let mut is_float = false;
        let first = self.pos;
        self.digits(end, UNDERSCORE, UNFINISHED, start)?;
        if self.bytes[first] == b'0' && self.pos > first + 1 {
            return self.fail("un número no puede empezar con cero", start);
        }
        if self.here() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            self.digits(end, UNDERSCORE, UNFINISHED, start)?;
        }
        if matches!(self.here(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            self.pos += usize::from(matches!(self.here(), Some(b'+' | b'-')));
            self.digits(end, UNDERSCORE, UNFINISHED, start)?;
        }
        if !self.is_end(end) {
            return self.fail(CHARACTER, self.pos);
        }
        let text = self.slice(start).replace('_', "");
        if is_float {
            return Ok(Value::Float(text.parse().unwrap_or(f64::NAN)));
        }
        let text = text.trim_start_matches('+');
        Ok(Value::Literal(Node::Literal(if text == "-0" { "0" } else { text }.into())))
    }

    fn digits(&mut self, end: Option<u8>, underscore: &str, unfinished: &str, start: usize) -> Result<()> {
        let mut can_end = false;
        loop {
            match self.here() {
                Some(b'_') if can_end => can_end = false,
                Some(b'_') => return self.fail(underscore, self.pos),
                Some(byte) if byte.is_ascii_digit() => can_end = true,
                _ if can_end => return Ok(()),
                _ if self.is_end(end) => return self.fail(unfinished, start),
                _ => return self.fail("carácter no válido en un número", self.pos),
            }
            self.pos += 1;
        }
    }
}

fn is_bare(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

/// Checks "hh:mm".
fn clock(text: &str) -> Option<()> {
    let (hours, minutes) = text.split_once(':')?;
    let number = |text: &str| (text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse::<u32>().ok())?;
    (number(hours)? < 24 && number(minutes)? < 60).then_some(())
}

/// Digits in another base, as decimal digits of any length.
fn to_decimal(digits: &str, radix: u32) -> String {
    BigUint::parse_bytes(digits.as_bytes(), radix).unwrap_or_default().to_string()
}

fn write_key(key: &str) -> String {
    if !key.is_empty() && key.bytes().all(is_bare) { key.into() } else { write_string(key) }
}

fn write_string(text: &str) -> String {
    quote(text).replace('\u{7f}', "\\u007F")
}

pub fn write(root: &Node, warnings: &mut Warnings) -> Result<String> {
    let Node::Object(entries) = root else {
        return Err(Error::new("TOML necesita un objeto en la raíz, y aquí hay una lista o un valor suelto. Ponlo dentro de una clave."));
    };
    let mut writer = Writer { warnings, blocks: Vec::new() };
    writer.table(entries, "", "$", Header::None);
    Ok(if writer.blocks.is_empty() { String::new() } else { writer.blocks.join("\n\n") + "\n" })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Header {
    None,
    Table,
    Item,
}

struct Writer<'a> {
    warnings: &'a mut Warnings,
    blocks: Vec<String>,
}

fn is_null(node: &Node) -> bool {
    matches!(node, Node::Literal(raw) if raw == "null")
}

impl Writer<'_> {
    /// Entries that TOML can hold, with their paths.
    fn entries<'n>(&mut self, entries: &'n [Entry], path: &str) -> Vec<(&'n Entry, String)> {
        let mut out = Vec::with_capacity(entries.len());
        for entry in entries {
            let path = child_path(path, &entry.key);
            if is_null(&entry.value) {
                self.warnings.add("null", format!("{path}: TOML no tiene null, se quitó la clave"));
            } else {
                out.push((entry, path));
            }
        }
        out
    }

    fn inline(&mut self, node: &Node, path: &str) -> String {
        match node {
            Node::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    let path = format!("{path}[{i}]");
                    if is_null(item) {
                        self.warnings.add("null", format!("{path}: TOML no tiene null, se quitó de la lista y los siguientes cambian de posición"));
                    } else {
                        out.push(self.inline(item, &path));
                    }
                }
                format!("[{}]", out.join(", "))
            }
            Node::Object(entries) => {
                let live = self.entries(entries, path);
                let pairs: Vec<_> = live.into_iter().map(|(entry, path)| format!("{} = {}", write_key(&entry.key), self.inline(&entry.value, &path))).collect();
                if pairs.is_empty() { "{}".into() } else { format!("{{ {} }}", pairs.join(", ")) }
            }
            Node::Literal(raw) => match scalar(raw) {
                Scalar::String(text) => write_string(&text),
                Scalar::Number(raw) if !raw.contains(['.', 'e', 'E']) && raw.parse::<i64>().is_err() => {
                    self.warnings.add("range", format!("{path}: {raw} no cabe en un entero de 64 bits, quedó como texto"));
                    quote(&raw)
                }
                _ => raw.clone(),
            },
        }
    }

    fn table(&mut self, entries: &[Entry], keys: &str, path: &str, header: Header) {
        let is_block = |node: &Node| match node {
            Node::Object(_) => true,
            Node::Array(items) => !items.is_empty() && items.iter().all(|item| matches!(item, Node::Object(_))),
            Node::Literal(_) => false,
        };
        let live = self.entries(entries, path);
        let (children, simple): (Vec<_>, Vec<_>) = live.into_iter().partition(|(entry, _)| is_block(&entry.value));
        let mut lines: Vec<String> = simple.iter().map(|(entry, path)| format!("{} = {}", write_key(&entry.key), self.inline(&entry.value, path))).collect();
        // A table that only holds other tables needs no header of its own.
        if header == Header::Item {
            lines.insert(0, format!("[[{keys}]]"));
        } else if header == Header::Table && (!lines.is_empty() || children.is_empty()) {
            lines.insert(0, format!("[{keys}]"));
        }
        if !lines.is_empty() {
            self.blocks.push(lines.join("\n"));
        }
        for (entry, path) in children {
            let key = write_key(&entry.key);
            let keys = if keys.is_empty() { key } else { format!("{keys}.{key}") };
            match &entry.value {
                Node::Object(entries) => self.table(entries, &keys, &path, Header::Table),
                Node::Array(items) => {
                    for (i, item) in items.iter().enumerate() {
                        if let Node::Object(entries) = item {
                            self.table(entries, &keys, &format!("{path}[{i}]"), Header::Item);
                        }
                    }
                }
                Node::Literal(_) => {}
            }
        }
    }
}
