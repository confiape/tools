//! Convention, the most common one: attributes are keys that start with "@",
//! repeated elements are arrays, and the text of an element that has something
//! else is "#text".

use std::collections::{HashMap, HashSet};

use crate::json::{Entry, Node, Scalar, is_number, push_child_path, scalar};
use crate::warnings::Warnings;
use crate::xml::{self, Element, Kind, decode, encode_attribute, encode_text, is_blank, is_name, is_name_char};
use crate::{Result, js};

const TEXT: &str = "#text";
const COMMENTS: &str = "Los comentarios no se conservan";

pub fn child_path(path: &str, key: &str) -> String {
    let mut out = path.to_owned();
    push_child_path(&mut out, key);
    out
}

pub fn read(source: &str, warnings: &mut Warnings, detect_types: bool) -> Result<Node> {
    let document = xml::parse(source)?;
    if document.nodes.iter().any(|node| node.is(Kind::Comment)) {
        warnings.add("comments", COMMENTS);
    }
    if document.nodes.iter().any(|node| node.is(Kind::Doctype)) {
        warnings.add("doctype", "El DOCTYPE no se conserva ni se interpreta");
    }
    let root = document.root();
    let value = Reader { warnings, detect_types }.element(root, &format!("$.{}", root.name));
    Ok(Node::Object(vec![Entry::new(root.name, value)]))
}

struct Reader<'a> {
    warnings: &'a mut Warnings,
    detect_types: bool,
}

impl Reader<'_> {
    fn text(&mut self, raw: &str) -> String {
        decode(raw, &mut |name| self.warnings.add("entities", format!("{name} no es una entidad de XML, quedó sin decodificar")))
    }

    fn scalar(&self, value: &str) -> Node {
        if self.detect_types && (is_number(value) || value == "true" || value == "false") { Node::Literal(value.into()) } else { Node::string(value) }
    }

    fn element(&mut self, element: &Element, path: &str) -> Node {
        let mut content = String::new();
        let mut groups: Vec<(&str, Vec<Node>)> = Vec::new();
        let mut places: HashMap<&str, usize> = HashMap::new();
        let mut last = "";
        for child in &element.children {
            match child {
                xml::Node::Element(child) => {
                    let child_path = child_path(path, child.name);
                    let known = places.get(child.name).copied();
                    if known.is_some() && last != child.name {
                        self.warnings.add("order", format!("{child_path}: estaba intercalado con otras etiquetas; ese orden se pierde"));
                    }
                    last = child.name;
                    let value = self.element(child, &child_path);
                    match known {
                        Some(at) => groups[at].1.push(value),
                        None => {
                            places.insert(child.name, groups.len());
                            groups.push((child.name, vec![value]));
                        }
                    }
                }
                xml::Node::Raw { kind: Kind::Text, raw, .. } => content.push_str(&self.text(raw)),
                xml::Node::Raw { kind: Kind::Cdata, raw, .. } => content.push_str(&xml::unify_lines(&raw[9..raw.len() - 3])),
                xml::Node::Raw { kind: Kind::Comment, .. } => self.warnings.add("comments", COMMENTS),
                xml::Node::Raw { .. } => self.warnings.add("instructions", "Las instrucciones <?…?> no se conservan"),
            }
        }
        if groups.is_empty() && element.attributes.is_empty() {
            return self.scalar(&content);
        }
        let mut entries = Vec::new();
        for attribute in &element.attributes {
            // Decoding turns line breaks written as such into spaces, but keeps &#10;.
            let value = self.text(&attribute.raw.replace("\r\n", " ").replace(['\r', '\n', '\t'], " "));
            entries.push(Entry::new(format!("@{}", attribute.name), self.scalar(&value)));
        }
        let has_groups = !groups.is_empty();
        for (name, mut values) in groups {
            let value = if values.len() == 1 { values.remove(0) } else { Node::Array(values) };
            entries.push(Entry::new(name, value));
        }
        if has_groups && !is_blank(&content) {
            self.warnings.add("mixed", format!("{path}: el texto mezclado con etiquetas se juntó en «{TEXT}»"));
            entries.push(Entry::new(TEXT, self.scalar(js::trim(&content))));
        } else if !has_groups && !content.is_empty() {
            entries.push(Entry::new(TEXT, self.scalar(&content)));
        }
        Node::Object(entries)
    }
}

pub fn write(node: &Node, warnings: &mut Warnings) -> String {
    let mut writer = Writer { warnings, out: "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".into() };
    // A document has one root element: the only key, or an added <root>.
    match node {
        Node::Object(entries) if entries.len() == 1 && !matches!(entries[0].value, Node::Array(_)) && !entries[0].key.starts_with('@') && entries[0].key != TEXT => {
            let path = child_path("$", &entries[0].key);
            let name = writer.name(&entries[0].key, &path);
            writer.element(&name, &entries[0].value, &path, 0);
        }
        _ => {
            writer.warnings.add("root", "XML necesita un solo elemento raíz: se agregó <root>");
            writer.element("root", node, "$", 0);
        }
    }
    writer.out
}

struct Writer<'a> {
    warnings: &'a mut Warnings,
    out: String,
}

impl Writer<'_> {
    fn name(&mut self, key: &str, path: &str) -> String {
        if is_name(key) {
            return key.into();
        }
        let mut name: String = key.chars().map(|c| if is_name_char(c) { c } else { '_' }).collect();
        if !is_name(&name) {
            name.insert(0, '_');
        }
        self.warnings.add("names", format!("{path}: «{key}» no sirve como nombre en XML, quedó como «{name}»"));
        name
    }

    fn scalar(&mut self, raw: &str, path: &str) -> String {
        let text = match scalar(raw) {
            Scalar::Null => {
                self.warnings.add("null", format!("{path}: XML no tiene null, quedó vacío"));
                return String::new();
            }
            Scalar::String(text) | Scalar::Number(text) => text,
            Scalar::Bool(value) => value.to_string(),
        };
        let clean = xml::replace_forbidden(&text);
        if clean != text {
            self.warnings.add("characters", format!("{path}: tiene caracteres que XML no admite, quedaron como \u{fffd}"));
        }
        clean
    }

    fn element(&mut self, name: &str, value: &Node, path: &str, depth: usize) {
        let pad = "  ".repeat(depth);
        let simple = |attributes: &str, text: &str| {
            if text.is_empty() { format!("{pad}<{name}{attributes}/>\n") } else { format!("{pad}<{name}{attributes}>{text}</{name}>\n") }
        };
        let entries = match value {
            Node::Literal(raw) => {
                let text = encode_text(&self.scalar(raw, path));
                self.out.push_str(&simple("", &text));
                return;
            }
            Node::Array(items) if items.is_empty() => {
                self.warnings.add("empty", format!("{path}: una lista vacía no se distingue de un elemento vacío"));
                self.out.push_str(&simple("", ""));
                return;
            }
            Node::Array(items) => {
                self.out.push_str(&format!("{pad}<{name}>\n"));
                for (i, item) in items.iter().enumerate() {
                    self.element("item", item, &format!("{path}[{i}]"), depth + 1);
                }
                self.out.push_str(&format!("{pad}</{name}>\n"));
                return;
            }
            Node::Object(entries) => entries,
        };
        let mut attributes = String::new();
        let mut text = String::new();
        let mut seen = HashSet::new();
        let mut children: Vec<(String, &Node, String)> = Vec::new();
        for Entry { key, value, .. } in entries {
            let path = child_path(path, key);
            match value {
                Node::Literal(raw) if key.len() > 1 && key.starts_with('@') => {
                    let attribute = self.name(&key[1..], &path);
                    if seen.contains(&attribute) {
                        self.warnings.add("repeated", format!("{path}: ya había un atributo «{attribute}», se omitió"));
                    } else {
                        attributes.push_str(&format!(" {attribute}=\"{}\"", encode_attribute(&self.scalar(raw, &path))));
                        seen.insert(attribute);
                    }
                }
                Node::Literal(raw) if key == TEXT => text = encode_text(&self.scalar(raw, &path)),
                Node::Array(items) => {
                    let child = self.name(key, &path);
                    match items.len() {
                        0 => self.warnings.add("dropped", format!("{path}: la lista vacía no aparece en el XML")),
                        1 => self.warnings.add("single", format!("{path}: con un solo elemento, al volver a JSON ya no será una lista")),
                        _ => {}
                    }
                    children.extend(items.iter().enumerate().map(|(i, item)| (child.clone(), item, format!("{path}[{i}]"))));
                }
                _ => children.push((self.name(key, &path), value, path)),
            }
        }
        if children.is_empty() {
            self.out.push_str(&simple(&attributes, &text));
            return;
        }
        self.out.push_str(&format!("{pad}<{name}{attributes}>{text}\n"));
        for (name, value, path) in children {
            self.element(&name, value, &path, depth + 1);
        }
        self.out.push_str(&format!("{pad}</{name}>\n"));
    }
}
