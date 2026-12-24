use std::collections::HashMap;

use crate::warnings::Warnings;
use crate::xml::unify_lines;
use crate::{Error, Result, js};

/// Names and values, in the order in which each name appeared first.
#[derive(Debug, Default)]
pub struct Variables {
    list: Vec<(String, String)>,
    places: HashMap<String, usize>,
}

impl Variables {
    /// Returns whether the name was already there.
    pub fn set(&mut self, name: &str, value: String) -> bool {
        if let Some(&at) = self.places.get(name) {
            self.list[at].1 = value;
            return true;
        }
        self.places.insert(name.to_owned(), self.list.len());
        self.list.push((name.to_owned(), value));
        false
    }

    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.list.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// Length of the line ending at the start of `text`.
fn line_end(text: &str) -> usize {
    if text.starts_with("\r\n") { 2 } else { usize::from(!text.is_empty()) }
}

fn is_blank_or_comment(line: &str) -> bool {
    let line = line.trim_start_matches(js::is_space);
    line.is_empty() || line.starts_with('#')
}

fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| js::is_word(c) || c == '.' || c == '-')
}

/// Whether a program could replace a variable in the value.
fn has_variable(value: &str) -> bool {
    value.match_indices('$').any(|(at, _)| {
        let rest = &value[at + 1..];
        rest.strip_prefix('{').unwrap_or(rest).starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    })
}

/// Reads the common .env syntax: comments, export, quotes and values of several lines.
pub fn parse(source: &str, warnings: &mut Warnings) -> Result<Variables> {
    let mut variables = Variables::default();
    let mut pos = if source.starts_with('\u{feff}') { 3 } else { 0 };
    while pos < source.len() {
        let start = pos;
        let rest = &source[pos..];
        let line = &rest[..rest.find(['\r', '\n']).unwrap_or(rest.len())];
        pos += line.len();
        pos += line_end(&source[pos..]);
        if is_blank_or_comment(line) {
            continue;
        }
        let (name, value) = line.split_once('=').map_or((line, None), |(name, value)| (name, Some(value)));
        let mut name = js::trim(name);
        if let Some(rest) = name.strip_prefix("export")
            && rest.starts_with(js::is_space)
        {
            name = rest.trim_start_matches(js::is_space);
        }
        let name_at = start + line.len() - line.trim_start_matches(js::is_space).len();
        let shown = js::head(name, 40);
        let Some(value) = value else { return Err(Error::at(format!("«{shown}» no tiene «=»"), source, name_at)) };
        if name.is_empty() {
            return Err(Error::at("falta el nombre antes de «=»", source, name_at));
        }
        if !is_name(name) {
            return Err(Error::at(format!("«{shown}» no es un nombre de variable válido"), source, name_at));
        }
        let quote = value.trim_start_matches(js::is_space).chars().next();
        let text = match quote {
            Some(quote @ ('"' | '\'' | '`')) => {
                let open = start + line.len() - value.trim_start_matches(js::is_space).len();
                let Some(close) = closing(source, open, quote) else {
                    return Err(Error::at(format!("el valor de {name} no cierra sus comillas"), source, open));
                };
                let text = unify_lines(&source[open + 1..close]);
                let after = &source[close + 1..];
                let after = &after[..after.find(['\r', '\n']).unwrap_or(after.len())];
                if !is_blank_or_comment(after) {
                    return Err(Error::at(format!("sobra texto después de las comillas de {name}"), source, close + 1));
                }
                pos = close + 1 + after.len();
                pos += line_end(&source[pos..]);
                if quote == '"' { unescape(&text) } else { text.into_owned() }
            }
            _ => {
                let comment = value.match_indices('#').find(|&(at, _)| at == 0 || value[..at].ends_with(js::is_space));
                js::trim(&value[..comment.map_or(value.len(), |(at, _)| at)]).to_owned()
            }
        };
        if quote != Some('\'') && has_variable(&text) {
            warnings.add("expansion", format!("{name}: contiene una variable ($…); aquí queda como texto"));
        }
        if variables.set(name, text) {
            warnings.add("duplicates", format!("{name}: está repetida, se usó el último valor"));
        }
    }
    Ok(variables)
}

/// Place of the quote that closes the one at `open`.
fn closing(source: &str, open: usize, quote: char) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut at = open + 1;
    while at < bytes.len() && bytes[at] != quote as u8 {
        at += if quote == '"' && bytes[at] == b'\\' { 2 } else { 1 };
    }
    (at < bytes.len()).then_some(at)
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(c @ ('\\' | '"' | '$' | '`')) => out.push(c),
            other => {
                out.push('\\');
                out.extend(other);
            }
        }
    }
    out
}

/// Quotes only when needed.
pub fn write(variables: &Variables, warnings: &mut Warnings) -> String {
    let mut out = String::new();
    for (name, value) in variables.iter() {
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') || !name.chars().all(js::is_word) {
            warnings.add("names", format!("«{name}» no se puede usar como variable en un shell"));
        }
        out.push_str(&name.replace(|c| js::is_space(c) || c == '=' || c == '#', "_"));
        out.push('=');
        out.push_str(&quote_value(name, value, warnings));
        out.push('\n');
    }
    out
}

fn quote_value(name: &str, value: &str, warnings: &mut Warnings) -> String {
    if !value.contains(|c| js::is_space(c) || matches!(c, '"' | '\'' | '`' | '#' | '$' | '\\')) {
        return value.into();
    }
    // Single quotes keep everything as is, so no program expands $ or \.
    if !value.contains(['\'', '\n', '\r']) {
        return format!("'{value}'");
    }
    if value.contains('$') {
        warnings.add("dollar", format!("{name}: lleva «\\$»; algunos programas no quitan esa barra"));
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('\n', "\\n").replace('\r', "\\r");
    format!("\"{escaped}\"")
}
