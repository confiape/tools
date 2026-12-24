//! YAML 1.2 (and 1.1 when a directive asks for it), with comments, positions
//! and every error, not just the first one.
//!
//! It is a port of the library `yaml` 2.9 for JavaScript, by Eemeli Aro and
//! contributors, under the ISC licence:
//!
//! > Permission to use, copy, modify, and/or distribute this software for any
//! > purpose with or without fee is hereby granted, provided that the above
//! > copyright notice and this permission notice appear in all copies.
//! > THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
//! > WITH REGARD TO THIS SOFTWARE. Copyright Eemeli Aro <eemeli@gmail.com>

mod compose;
mod convert;
mod cst;
mod lexer;
mod scalar;
mod write;

use std::collections::HashMap;

pub use convert::{from_json, imprecise_numbers, to_json};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Any,
    Plain,
    SingleQuoted,
    DoubleQuoted,
    Literal,
    Folded,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// Digits in base 10, with sign.
    Int(String),
    Float(f64),
    Text(String),
    /// A date or binary data, only as text.
    Other(String),
}

#[derive(Debug, Clone, Default)]
pub enum Content {
    #[default]
    Empty,
    Scalar {
        value: Value,
        /// Text without quotes, escapes or indentation.
        source: String,
        style: Style,
    },
    Alias(String),
    Seq(Vec<Node>),
    Map(Vec<Pair>),
}

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub content: Content,
    /// Collection written with brackets.
    pub flow: bool,
    pub anchor: String,
    /// Resolved tag, or "".
    pub tag: String,
    pub comment: String,
    pub comment_before: String,
    pub space_before: bool,
    pub start: usize,
    /// End of the node, with its comments.
    pub end: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Pair {
    pub key: Node,
    pub value: Option<Node>,
}

impl Node {
    pub fn text(text: &str) -> Self {
        Self::scalar(Value::Text(text.into()), "", Style::Any)
    }

    pub fn scalar(value: Value, source: &str, style: Style) -> Self {
        Self { content: Content::Scalar { value, source: source.into(), style }, ..Self::default() }
    }

    pub fn as_text(&self) -> Option<&str> {
        match &self.content {
            Content::Scalar { value: Value::Text(text), .. } => Some(text),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(&self.content, Content::Empty | Content::Scalar { value: Value::Null, .. })
    }

    pub fn pairs(&self) -> Option<&Vec<Pair>> {
        if let Content::Map(pairs) = &self.content { Some(pairs) } else { None }
    }

    pub fn items(&self) -> Option<&Vec<Node>> {
        if let Content::Seq(items) = &self.content { Some(items) } else { None }
    }

    /// Value of a key of a map.
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.pairs()?.iter().find(|pair| pair.key.as_text() == Some(key))?.value.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    AliasProps,
    BadAlias,
    BadCollectionType,
    BadDirective,
    BadEscape,
    BadIndent,
    BadPropOrder,
    BadScalarStart,
    BlockAsImplicitKey,
    BlockInFlow,
    DuplicateKey,
    LongKey,
    MissingChar,
    MultilineKey,
    MultipleAnchors,
    MultipleTags,
    Tab,
    Tag,
    Unclosed(char),
    Unexpected,
}

/// Error or warning of the parser, at a byte of the text.
#[derive(Debug, Clone, Copy)]
pub struct Problem {
    pub code: Code,
    pub offset: usize,
}

impl Problem {
    pub fn reason(&self) -> String {
        let reason = match self.code {
            Code::AliasProps => "un alias (*) no puede llevar ancla ni etiqueta",
            Code::BadAlias => "ancla o alias no válido",
            Code::BadCollectionType => "la etiqueta no corresponde a este tipo de colección",
            Code::BadDirective => "directiva % no válida",
            Code::BadEscape => "secuencia de escape no válida entre comillas dobles",
            Code::BadIndent => "sangría incorrecta",
            Code::BadPropOrder => "el ancla o la etiqueta está en un lugar no válido",
            Code::BadScalarStart => "un texto sin comillas no puede empezar con este carácter",
            Code::BlockAsImplicitKey => "hay un mapa donde no se admite; suele faltar un salto de línea o sobrar un «:»",
            Code::BlockInFlow => "no se puede usar un bloque dentro de [ ] o { }",
            Code::DuplicateKey => "clave repetida",
            Code::LongKey => "la clave tiene más de 1024 caracteres",
            Code::MissingChar => "falta un carácter: revisa comillas, corchetes, comas y el espacio después de «:»",
            Code::MultilineKey => "la clave ocupa varias líneas; suele faltar un «:»",
            Code::MultipleAnchors => "un valor no puede tener dos anclas",
            Code::MultipleTags => "un valor no puede tener dos etiquetas",
            Code::Tab => "tabulador usado como sangría; YAML solo admite espacios",
            Code::Tag => "etiqueta (!) desconocida o con un valor no válido",
            Code::Unclosed(bracket) => return format!("falta el cierre «{bracket}», o su sangría es menor que la del bloque"),
            Code::Unexpected => "contenido inesperado",
        };
        reason.into()
    }

    pub fn error(&self, source: &str) -> Error {
        Error::at(self.reason(), source, self.offset)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Document {
    pub content: Node,
    pub comment: String,
    pub comment_before: String,
    pub errors: Vec<Problem>,
    pub warnings: Vec<Problem>,
    pub directives: Directives,
}

#[derive(Debug, Clone)]
pub struct Directives {
    /// The version is written in the text.
    pub explicit: bool,
    pub version_1_1: bool,
    /// Handles and prefixes, such as `!!` and `tag:yaml.org,2002:`.
    pub tags: Vec<(String, String)>,
    /// `---` and `...` are written in the text.
    pub start: bool,
    pub end: bool,
}

const CORE: &str = "tag:yaml.org,2002:";

impl Default for Directives {
    fn default() -> Self {
        Self { explicit: false, version_1_1: false, tags: vec![("!!".into(), CORE.into())], start: false, end: false }
    }
}

/// Reads every document. Syntax errors stay in each one.
pub fn parse(source: &str, unique_keys: bool) -> Result<Vec<Document>> {
    match cst::parse(source) {
        Some(tokens) => Ok(compose::compose(source, tokens, unique_keys)),
        None => Err(Error::new("El YAML tiene demasiados niveles de anidamiento")),
    }
}

pub fn stringify(document: &Document) -> String {
    write::document(document, 2)
}

/// What each alias stands for, by its position in the text.
pub fn alias_targets(document: &Document) -> HashMap<usize, &Node> {
    fn visit<'a>(node: &'a Node, anchors: &mut HashMap<&'a str, &'a Node>, targets: &mut HashMap<usize, &'a Node>) {
        if !node.anchor.is_empty() {
            anchors.insert(&node.anchor, node);
        }
        match &node.content {
            Content::Alias(name) => {
                if let Some(target) = anchors.get(&**name) {
                    targets.insert(node.start, target);
                }
            }
            Content::Seq(items) => items.iter().for_each(|item| visit(item, anchors, targets)),
            Content::Map(pairs) => {
                for pair in pairs {
                    visit(&pair.key, anchors, targets);
                    if let Some(value) = &pair.value {
                        visit(value, anchors, targets);
                    }
                }
            }
            _ => {}
        }
    }
    let mut targets = HashMap::new();
    visit(&document.content, &mut HashMap::new(), &mut targets);
    targets
}
