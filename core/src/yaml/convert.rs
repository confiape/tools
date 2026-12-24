//! YAML to and from the JSON tree, keeping the digits of numbers.

use std::collections::HashMap;

use super::write::{self, is_ambiguous};
use super::{Content, Document, Node, Pair, Style, Value, alias_targets, parse};
use crate::json::{self, Entry, MAX_DEPTH, is_number};
use crate::warnings::Warnings;
use crate::{Error, Result};

/// Limits what aliases can expand to, so a small text cannot fill the memory.
const MAX_NODES: usize = 500_000;

/// Reads YAML as a JSON tree. Several documents become an array. `warnings`
/// receives whatever JSON cannot represent.
pub fn to_json(source: &str, warnings: &mut Warnings) -> Result<json::Node> {
    let documents = parse(source, true)?;
    for document in &documents {
        if let Some(problem) = document.errors.first() {
            return Err(problem.error(source));
        }
        for problem in &document.warnings {
            warnings.add("tags", format!("{}. Se usó el valor sin la etiqueta", problem.error(source).message));
        }
    }
    let mut budget = MAX_NODES;
    let mut roots = Vec::new();
    for document in &documents {
        let mut reader = Reader { targets: alias_targets(document), budget, warnings };
        roots.push(reader.node(&document.content, 0)?);
        budget = reader.budget;
    }
    match roots.len() {
        0 => Ok(json::Node::null()),
        1 => Ok(roots.remove(0)),
        count => {
            warnings.add("documents", format!("Hay {count} documentos: se convirtieron en una lista"));
            Ok(json::Node::Array(roots))
        }
    }
}

struct Reader<'a> {
    targets: HashMap<usize, &'a Node>,
    budget: usize,
    warnings: &'a mut Warnings,
}

/// Entries by key, in the order of their first appearance.
#[derive(Default)]
struct Entries {
    list: Vec<Entry>,
    positions: HashMap<String, usize>,
}

impl Entries {
    fn set(&mut self, entry: Entry) {
        match self.positions.get(&entry.key) {
            Some(&at) => self.list[at] = entry,
            None => {
                self.positions.insert(entry.key.clone(), self.list.len());
                self.list.push(entry);
            }
        }
    }

    fn has(&self, key: &str) -> bool {
        self.positions.contains_key(key)
    }
}

impl<'a> Reader<'a> {
    fn resolve(&self, node: &'a Node) -> Result<&'a Node> {
        match &node.content {
            Content::Alias(name) => {
                let target = self.targets.get(&node.start).copied();
                target.ok_or_else(|| Error::new(format!("El alias *{name} no tiene un ancla")))
            }
            _ => Ok(node),
        }
    }

    fn node(&mut self, node: &'a Node, depth: usize) -> Result<json::Node> {
        self.budget = self.budget.checked_sub(1).ok_or_else(|| Error::new("El YAML se expande a demasiados valores por sus alias"))?;
        if depth > MAX_DEPTH {
            return Err(Error::new(format!("Más de {MAX_DEPTH} niveles de anidamiento")));
        }
        Ok(match &node.content {
            Content::Empty => json::Node::null(),
            Content::Alias(_) => {
                let target = self.resolve(node)?;
                self.node(target, depth + 1)?
            }
            Content::Scalar { value, source, .. } => self.scalar(value, source),
            Content::Seq(items) => json::Node::Array(items.iter().map(|item| self.node(item, depth + 1)).collect::<Result<_>>()?),
            Content::Map(pairs) => json::Node::Object(self.entries(pairs, depth)?.list),
        })
    }

    fn entries(&mut self, pairs: &'a [Pair], depth: usize) -> Result<Entries> {
        if depth > MAX_DEPTH {
            return Err(Error::new(format!("Más de {MAX_DEPTH} niveles de anidamiento")));
        }
        let mut own = Entries::default();
        let mut merged = Entries::default();
        for Pair { key, value } in pairs {
            let is_merge = matches!(&key.content, Content::Scalar { value: Value::Text(text), style: Style::Plain, .. } if text == "<<");
            if is_merge {
                let target = value.as_ref().map(|value| self.resolve(value)).transpose()?;
                let sources = match target {
                    Some(Node { content: Content::Seq(items), .. }) => items.iter().collect(),
                    target => target.into_iter().collect::<Vec<_>>(),
                };
                if sources.is_empty() && target.is_none() {
                    return Err(not_a_map());
                }
                for source in sources {
                    let pairs = self.resolve(source)?.pairs().ok_or_else(not_a_map)?;
                    for entry in self.entries(pairs, depth + 1)?.list {
                        if !merged.has(&entry.key) {
                            merged.set(entry);
                        }
                    }
                }
                continue;
            }
            let name = self.key(key)?;
            let value = value.as_ref().map_or_else(|| Ok(json::Node::null()), |value| self.node(value, depth + 1))?;
            own.set(Entry::new(name, value));
        }
        let mut out = Entries::default();
        merged.list.into_iter().filter(|entry| !own.has(&entry.key)).for_each(|entry| out.set(entry));
        own.list.into_iter().for_each(|entry| out.set(entry));
        Ok(out)
    }

    fn key(&mut self, key: &'a Node) -> Result<String> {
        match &self.resolve(key)?.content {
            Content::Scalar { value: Value::Text(text), .. } => Ok(text.clone()),
            Content::Scalar { source, .. } => {
                let name = if source.is_empty() { "vacía" } else { source };
                self.warnings.add("keys", format!("La clave {name} no era texto y se convirtió en «{source}»"));
                Ok(source.clone())
            }
            Content::Empty => Ok(String::new()),
            _ => Err(Error::new("Una clave es una lista o un mapa, y JSON solo admite texto")),
        }
    }

    fn scalar(&mut self, value: &Value, source: &str) -> json::Node {
        // .5, 5. and +1.5 are valid only in YAML.
        let number = || {
            let raw = source.strip_prefix('+').unwrap_or(source);
            let (sign, digits) = raw.strip_prefix('-').map_or(("", raw), |digits| ("-", digits));
            let zero = if digits.starts_with('.') { "0" } else { "" };
            let mut raw = format!("{sign}{zero}{digits}");
            if let Some(dot) = raw.find('.')
                && !raw[dot + 1..].starts_with(|c: char| c.is_ascii_digit())
            {
                raw.remove(dot);
            }
            is_number(&raw).then_some(json::Node::Literal(raw))
        };
        match value {
            Value::Null => json::Node::null(),
            Value::Bool(value) => json::Node::bool(*value),
            Value::Text(text) | Value::Other(text) => json::Node::string(text),
            Value::Int(digits) => number().unwrap_or_else(|| json::Node::Literal(digits.clone())),
            Value::Float(value) => number().unwrap_or_else(|| {
                if value.is_finite() {
                    return json::Node::Literal(value.to_string());
                }
                let text = match value {
                    value if value.is_nan() => "NaN",
                    value if *value > 0.0 => "Infinity",
                    _ => "-Infinity",
                };
                self.warnings.add("infinite", format!("{source} no existe en JSON: se convirtió en el texto \"{text}\""));
                json::Node::string(text)
            }),
        }
    }
}

fn not_a_map() -> Error {
    Error::new("El valor de «<<» debe ser un mapa o un alias a un mapa")
}

fn text_node(text: &str) -> Node {
    let style = if is_ambiguous(text) { Style::DoubleQuoted } else { Style::Any };
    Node::scalar(Value::Text(text.into()), "", style)
}

fn from_node(node: &json::Node) -> Node {
    match node {
        json::Node::Array(items) => Node { content: Content::Seq(items.iter().map(from_node).collect()), ..Node::default() },
        json::Node::Object(entries) => {
            let pairs = entries.iter().map(|entry| Pair { key: text_node(&entry.key), value: Some(from_node(&entry.value)) });
            Node { content: Content::Map(pairs.collect()), ..Node::default() }
        }
        json::Node::Literal(raw) if raw.starts_with('"') => text_node(&json::unquote(raw)),
        json::Node::Literal(raw) => {
            let value = match &**raw {
                "null" => Value::Null,
                "true" | "false" => Value::Bool(raw == "true"),
                _ => Value::Int(raw.clone()),
            };
            Node::scalar(value, raw, Style::Plain)
        }
    }
}

/// Repeated keys must be removed first: they are not valid YAML.
pub fn from_json(node: &json::Node, indent: usize) -> String {
    write::document(&Document { content: from_node(node), ..Document::default() }, indent)
}

/// Numbers that most programs would round.
pub fn imprecise_numbers(node: &json::Node) -> Vec<String> {
    match node {
        json::Node::Array(items) => items.iter().flat_map(imprecise_numbers).collect(),
        json::Node::Object(entries) => entries.iter().flat_map(|entry| imprecise_numbers(&entry.value)).collect(),
        json::Node::Literal(raw) if is_number(raw) && !json::fits_double(raw) => vec![raw.clone()],
        json::Node::Literal(_) => Vec::new(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{MINIFIED, parse, stringify};

    fn read(source: &str) -> (String, Vec<String>) {
        let mut warnings = Warnings::default();
        let node = to_json(source, &mut warnings).unwrap_or_else(|error| panic!("{source}: {error}"));
        (stringify(&node, MINIFIED), warnings.into_messages())
    }

    fn json(source: &str) -> String {
        read(source).0
    }

    fn write(json: &str) -> String {
        from_json(&parse(json).unwrap(), 2)
    }

    #[test]
    fn keeps_the_digits_of_numbers() {
        assert_eq!(
            json("a: 12345678901234567890\nb: 1.10\nc: 0x1F\nd: .5\ne: +3\nf: 5.\ng: 0.12345678901234567891"),
            r#"{"a":12345678901234567890,"b":1.10,"c":31,"d":0.5,"e":3,"f":5,"g":0.12345678901234567891}"#
        );
    }

    #[test]
    fn resolves_aliases_and_merge_keys_with_own_keys_winning() {
        assert_eq!(
            json("base: &b {x: 1, y: 2}\nuse:\n  <<: *b\n  y: 3\ncopy: *b"),
            r#"{"base":{"x":1,"y":2},"use":{"x":1,"y":3},"copy":{"x":1,"y":2}}"#
        );
        assert!(json("a: &a {k: 1}\nb: &b {k: 2, z: 3}\nc:\n  <<: [*a, *b]").contains(r#""c":{"k":1,"z":3}"#));
        assert_eq!(json("\"<<\": 1"), r#"{"<<":1}"#);
    }

    #[test]
    fn warns_about_what_json_does_not_have() {
        let (text, warnings) = read(".inf");
        assert_eq!(text, "\"Infinity\"");
        assert!(warnings.len() == 1 && warnings[0].contains(".inf"));
        assert!(read("1: a").1[0].contains("clave 1"));
        assert_eq!(read("a: !mine x").1.len(), 1);
        let (text, warnings) = read("a: 1\n---\nb: 2");
        assert_eq!(text, r#"[{"a":1},{"b":2}]"#);
        assert!(warnings[0].contains("2 documentos"));
    }

    #[test]
    fn reports_the_position_of_errors() {
        let failing = |source: &str| to_json(source, &mut Warnings::default()).unwrap_err().message;
        let message = failing("a: 1\nb: [1, 2");
        assert!(message.starts_with("Línea 2, columna ") && message.contains(": falta"), "{message}");
        assert_eq!(failing("a: 1\na: 2"), "Línea 2, columna 1: clave repetida");
        assert!(failing("a:\n\t- 1").contains("tabulador"));
        assert!(failing("? [a]\n: 1").contains("clave"));
    }

    #[test]
    fn stops_alias_bombs() {
        let mut lines = vec!["a0: &a0 [x,x,x,x,x,x,x,x,x,x]".to_owned()];
        for i in 1..10 {
            lines.push(format!("a{i}: &a{i} [{}]", vec![format!("*a{}", i - 1); 10].join(",")));
        }
        assert!(to_json(&lines.join("\n"), &mut Warnings::default()).unwrap_err().message.contains("demasiados"));
    }

    #[test]
    fn reads_an_empty_text_as_null() {
        assert_eq!(json(""), "null");
        assert_eq!(json("a:"), r#"{"a":null}"#);
    }

    #[test]
    fn round_trips_values_digits_and_odd_strings() {
        for text in [
            r#"{"n":12345678901234567890,"f":1.10,"e":1E400,"z":-0}"#,
            r##"{"a":"no","b":"12:30:00","c":"2024-01-01","d":"1_000","e":"0123","f":"null","g":"~","h":"","i":" x ","j":"# x","k":"a: b","l":"- x","m":"*a","n":"1e3","o":"true","p":"<<"}"##,
            "{\"multi\":\"line 1\\nline 2\\n\",\"tail\":\"x\\n\\n\",\"tab\":\"a\\tb\",\"ctl\":\"\\u0001\u{7f}\",\"cr\":\"a\\r\\nb\",\"emoji\":\"🚀\",\"sep\":\"\u{2028}\"}",
            r#"{"yes":1,"1":2,"":3,"a b":4,"? x":5,"<<":{"q":1},"__proto__":6}"#,
            r#"[[],{},[[1]],[{"a":[]}],null]"#,
            "\"solo\"",
            "42",
        ] {
            assert_eq!(json(&write(text)), text);
        }
    }

    #[test]
    fn quotes_text_that_yaml_1_1_parsers_would_reinterpret() {
        assert_eq!(
            write(r#"{"no":"yes","t":"12:30","d":"2024-01-01","ok":"texto"}"#),
            "\"no\": \"yes\"\nt: \"12:30\"\nd: \"2024-01-01\"\nok: texto\n"
        );
        let old = format!("%YAML 1.1\n---\n{}", write(r#"{"a":"off","b":"012","c":"1_0"}"#));
        assert_eq!(json(&old), r#"{"a":"off","b":"012","c":"1_0"}"#);
    }
}
