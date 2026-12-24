//! Small XML 1.0 parser that keeps the source text of every node.
//!
//! It checks that the document is well formed, but never reads DTDs or
//! external entities, so a hostile document cannot expand or load anything.

use std::borrow::Cow;

use crate::json::MAX_DEPTH;
use crate::{Error, Result, js};

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute<'a> {
    pub name: &'a str,
    /// Value as written, without the quotes.
    pub raw: &'a str,
    pub quote: char,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element<'a> {
    pub name: &'a str,
    pub attributes: Vec<Attribute<'a>>,
    pub children: Vec<Node<'a>>,
    /// Range of the element in the source.
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Cdata,
    Comment,
    Instruction,
    Doctype,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node<'a> {
    Element(Element<'a>),
    Raw { kind: Kind, raw: &'a str, start: usize },
}

impl Node<'_> {
    pub fn is(&self, wanted: Kind) -> bool {
        matches!(self, Node::Raw { kind, .. } if *kind == wanted)
    }

    pub fn start(&self) -> usize {
        match self {
            Node::Element(element) => element.start,
            Node::Raw { start, .. } => *start,
        }
    }
}

/// Declaration, comments, doctype and the root element, in order, without the
/// blanks between them.
#[derive(Debug)]
pub struct Document<'a> {
    pub nodes: Vec<Node<'a>>,
}

impl<'a> Document<'a> {
    pub fn root(&self) -> &Element<'a> {
        let root = self.nodes.iter().find_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Raw { .. } => None,
        });
        root.expect("the parser requires one")
    }
}

fn is_name_start(c: char) -> bool {
    matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}'
        | '\u{37f}'..='\u{1fff}' | '\u{200c}' | '\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}'
        | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

pub fn is_name_char(c: char) -> bool {
    is_name_start(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}' | '\u{2040}')
}

pub fn is_name(name: &str) -> bool {
    name.starts_with(is_name_start) && name.chars().all(is_name_char)
}

/// Only the four characters that XML treats as white space.
pub fn is_blank(text: &str) -> bool {
    text.bytes().all(is_space)
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Characters that XML 1.0 cannot contain, even escaped.
fn is_forbidden(c: char) -> bool {
    (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')
}

pub fn parse(source: &str) -> Result<Document<'_>> {
    if let Some((at, c)) = source.char_indices().find(|&(_, c)| is_forbidden(c)) {
        return Err(Error::at(format!("XML no admite el carácter U+{:04X}", c as u32), source, at));
    }
    let start = if source.starts_with('\u{feff}') { 3 } else { 0 };
    Parser { source, pos: start, nodes: Vec::new(), open: Vec::new(), has_root: false }.run(start)
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    nodes: Vec<Node<'a>>,
    open: Vec<Element<'a>>,
    has_root: bool,
}

impl<'a> Parser<'a> {
    fn fail<T>(&self, reason: impl Into<String>, at: usize) -> Result<T> {
        Err(Error::at(reason, self.source, at))
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn find(&self, text: &str, from: usize) -> Option<usize> {
        self.source.get(from..)?.find(text).map(|at| from + at)
    }

    fn add(&mut self, node: Node<'a>) {
        match self.open.last_mut() {
            Some(parent) => parent.children.push(node),
            None => self.nodes.push(node),
        }
    }

    fn read_name(&mut self, what: &str) -> Result<&'a str> {
        let rest = self.rest();
        if !rest.starts_with(is_name_start) {
            return self.fail(format!("se esperaba {what}"), self.pos);
        }
        let name = &rest[..rest.find(|c| !is_name_char(c)).unwrap_or(rest.len())];
        self.pos += name.len();
        Ok(name)
    }

    fn skip_space(&mut self) -> bool {
        let count = self.rest().bytes().take_while(|&byte| is_space(byte)).count();
        self.pos += count;
        count > 0
    }

    /// Checks references. Undeclared names are accepted here: a DTD may define them.
    fn check_references(&self, raw: &str, at: usize) -> Result<()> {
        for (i, _) in raw.match_indices('&') {
            match reference(&raw[i..]) {
                None => return self.fail("«&» suelto; escríbelo como &amp;", at + i),
                Some((whole, Reference::Char(None))) => return self.fail(format!("{whole} no es un carácter válido en XML"), at + i),
                Some(_) => {}
            }
        }
        Ok(())
    }

    fn read_until(&mut self, kind: Kind, prefix: &str, close: &str, what: &str) -> Result<()> {
        let start = self.pos;
        let Some(end) = self.find(close, start + prefix.len()) else {
            return self.fail(format!("{what} sin cerrar: falta «{close}»"), start);
        };
        self.pos = end + close.len();
        self.add(Node::Raw { kind, raw: &self.source[start..self.pos], start });
        Ok(())
    }

    fn read_doctype(&mut self) -> Result<()> {
        let start = self.pos;
        if self.has_root || !self.open.is_empty() {
            return self.fail("DOCTYPE debe ir antes del elemento raíz", start);
        }
        let mut depth = 0;
        let mut quote = 0;
        loop {
            let Some(&byte) = self.source.as_bytes().get(self.pos) else { return self.fail("DOCTYPE sin cerrar", start) };
            match byte {
                _ if quote != 0 => {
                    if byte == quote {
                        quote = 0;
                    }
                }
                b'"' | b'\'' => quote = byte,
                b'<' if self.rest().starts_with("<!--") => match self.find("-->", self.pos + 4) {
                    Some(end) => self.pos = end + 2,
                    None => return self.fail("comentario sin cerrar", self.pos),
                },
                b'[' => depth += 1,
                b']' => depth -= 1,
                b'>' if depth == 0 => break,
                _ => {}
            }
            self.pos += 1;
        }
        self.pos += 1;
        self.add(Node::Raw { kind: Kind::Doctype, raw: &self.source[start..self.pos], start });
        Ok(())
    }

    fn read_open_tag(&mut self) -> Result<()> {
        let start = self.pos;
        self.pos += 1;
        if self.has_root {
            return self.fail("solo puede haber un elemento raíz", start);
        }
        if self.open.len() >= MAX_DEPTH {
            return self.fail(format!("más de {MAX_DEPTH} niveles de anidamiento"), start);
        }
        let name = self.read_name("un nombre de etiqueta después de «<» (si es texto, escribe &lt;)")?;
        let mut element = Element { name, attributes: Vec::new(), children: Vec::new(), start, end: 0 };
        loop {
            let spaced = self.skip_space();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.pos += 2;
                element.end = self.pos;
                self.has_root = self.open.is_empty();
                self.add(Node::Element(element));
                return Ok(());
            }
            if rest.starts_with('>') {
                self.pos += 1;
                self.open.push(element);
                return Ok(());
            }
            if rest.is_empty() {
                return self.fail(format!("la etiqueta <{name}> no se cierra"), start);
            }
            if !spaced {
                return self.fail("falta un espacio antes del atributo", self.pos);
            }
            let attribute = self.read_attribute(&element)?;
            element.attributes.push(attribute);
        }
    }

    fn read_attribute(&mut self, element: &Element) -> Result<Attribute<'a>> {
        let at = self.pos;
        let name = self.read_name("un atributo o «>»")?;
        self.skip_space();
        if !self.rest().starts_with('=') {
            return self.fail(format!("al atributo «{name}» le falta su valor: {name}=\"…\""), self.pos);
        }
        self.pos += 1;
        self.skip_space();
        let quote = match self.rest().chars().next() {
            Some(quote @ ('"' | '\'')) => quote,
            _ => return self.fail(format!("el valor de «{name}» debe ir entre comillas"), self.pos),
        };
        let from = self.pos + 1;
        let Some(length) = self.source[from..].find(quote) else {
            return self.fail(format!("las comillas del atributo «{name}» no se cierran"), self.pos);
        };
        let raw = &self.source[from..from + length];
        if let Some(i) = raw.find('<') {
            return self.fail(format!("«<» dentro del atributo «{name}»; escríbelo como &lt;"), from + i);
        }
        self.check_references(raw, from)?;
        if element.attributes.iter().any(|attribute| attribute.name == name) {
            return self.fail(format!("atributo «{name}» repetido"), at);
        }
        self.pos = from + length + 1;
        Ok(Attribute { name, raw, quote })
    }

    fn read_close_tag(&mut self) -> Result<()> {
        let start = self.pos;
        self.pos += 2;
        let name = self.read_name("el nombre de la etiqueta de cierre")?;
        self.skip_space();
        if !self.rest().starts_with('>') {
            return self.fail(format!("la etiqueta </{name}> no se cierra"), start);
        }
        self.pos += 1;
        let Some(mut element) = self.open.pop() else {
            return self.fail(format!("</{name}> no tiene una etiqueta de apertura"), start);
        };
        if element.name != name {
            return self.fail(format!("se esperaba </{}> y se encontró </{name}>", element.name), start);
        }
        element.end = self.pos;
        self.has_root = self.open.is_empty();
        self.add(Node::Element(element));
        Ok(())
    }

    fn read_text(&mut self) -> Result<()> {
        let start = self.pos;
        let rest = self.rest();
        let raw = &rest[..rest.find('<').unwrap_or(rest.len())];
        self.pos += raw.len();
        if !self.open.is_empty() {
            self.check_references(raw, start)?;
            if let Some(at) = raw.find("]]>") {
                return self.fail("«]]>» no puede aparecer en el texto; escríbelo como ]]&gt;", start + at);
            }
            self.add(Node::Raw { kind: Kind::Text, raw, start });
        } else if let Some(at) = raw.bytes().position(|byte| !is_space(byte)) {
            return self.fail("texto fuera del elemento raíz", start + at);
        }
        Ok(())
    }

    fn run(mut self, first: usize) -> Result<Document<'a>> {
        while self.pos < self.source.len() {
            let rest = self.rest();
            if rest.starts_with("<!--") {
                if let Some(end) = self.find("--", self.pos + 4)
                    && !self.source[end + 2..].starts_with('>')
                {
                    return self.fail("un comentario no puede contener «--»", end);
                }
                self.read_until(Kind::Comment, "<!--", "-->", "comentario")?;
            } else if rest.starts_with("<![CDATA[") {
                if self.open.is_empty() {
                    return self.fail("CDATA fuera del elemento raíz", self.pos);
                }
                self.read_until(Kind::Cdata, "<![CDATA[", "]]>", "CDATA")?;
            } else if rest.starts_with("<!DOCTYPE") {
                self.read_doctype()?;
            } else if rest.starts_with("<!") {
                return self.fail("declaración «<!» no válida", self.pos);
            } else if rest.starts_with("<?") {
                let is_declaration =
                    rest.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("<?xml")) && rest[5..].starts_with(|c| c == '?' || js::is_space(c));
                if is_declaration && self.pos != first {
                    return self.fail("la declaración <?xml …?> debe ser lo primero del documento", self.pos);
                }
                self.read_until(Kind::Instruction, "<?", "?>", if is_declaration { "declaración" } else { "instrucción" })?;
            } else if rest.starts_with("</") {
                self.read_close_tag()?;
            } else if rest.starts_with('<') {
                self.read_open_tag()?;
            } else {
                self.read_text()?;
            }
        }
        if let Some(element) = self.open.last() {
            return self.fail(format!("<{}> no se cierra", element.name), element.start);
        }
        if !self.has_root {
            return self.fail("no hay ningún elemento", self.pos);
        }
        Ok(Document { nodes: self.nodes })
    }
}

enum Reference<'a> {
    /// `None` when the number is not a character that XML admits.
    Char(Option<char>),
    Named(&'a str),
}

/// Reference at the start of `text`, which starts with "&", with its source.
fn reference(text: &str) -> Option<(&str, Reference<'_>)> {
    let end = text[1..].find(|c: char| matches!(c, ';' | '&' | '<') || js::is_space(c))? + 1;
    if !text[end..].starts_with(';') {
        return None;
    }
    let (whole, name) = (&text[..=end], &text[1..end]);
    let number = |digits: &str, radix| {
        let valid = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
        valid.then(|| u32::from_str_radix(digits, radix).ok().and_then(char::from_u32).filter(|&c| !is_forbidden(c)))
    };
    if let Some(digits) = name.strip_prefix("#x") {
        return Some((whole, Reference::Char(number(digits, 16)?)));
    }
    if let Some(digits) = name.strip_prefix('#') {
        return Some((whole, Reference::Char(number(digits, 10)?)));
    }
    (!name.is_empty() && !name.contains('#')).then_some((whole, Reference::Named(name)))
}

/// Line endings as a parser has to report them.
pub fn unify_lines(text: &str) -> Cow<'_, str> {
    if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n").into() } else { text.into() }
}

/// Decodes the predefined and numeric references. Others are kept and passed to `on_unknown`.
pub fn decode(raw: &str, on_unknown: &mut dyn FnMut(&str)) -> String {
    let text = unify_lines(raw);
    let mut out = String::with_capacity(text.len());
    let mut rest = &*text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some((whole, found)) = reference(rest) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        rest = &rest[whole.len()..];
        match found {
            Reference::Char(Some(c)) => out.push(c),
            Reference::Char(None) => out.push_str(whole),
            Reference::Named("amp") => out.push('&'),
            Reference::Named("lt") => out.push('<'),
            Reference::Named("gt") => out.push('>'),
            Reference::Named("quot") => out.push('"'),
            Reference::Named("apos") => out.push('\''),
            Reference::Named(_) => {
                on_unknown(whole);
                out.push_str(whole);
            }
        }
    }
    out + rest
}

/// Replaces the characters that XML cannot contain with U+FFFD.
pub fn replace_forbidden(text: &str) -> String {
    text.replace(is_forbidden, "\u{fffd}")
}

pub fn encode_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\r', "&#13;")
}

pub fn encode_attribute(text: &str) -> String {
    encode_text(text).replace('"', "&quot;").replace('\n', "&#10;").replace('\t', "&#9;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind_of_node() {
        let source = "<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ENTITY x \"]>\"> <!-- ' ]> -->]>\n<!-- c --><a b='1' c=\"&lt;\">t<b/><![CDATA[<x>&]]><?p i?></a>\n";
        let document = parse(source).unwrap();
        assert_eq!(document.nodes.len(), 4);
        assert!(document.nodes[0].is(Kind::Instruction) && document.nodes[1].is(Kind::Doctype) && document.nodes[2].is(Kind::Comment));
        let root = document.root();
        assert_eq!(root.attributes, [Attribute { name: "b", raw: "1", quote: '\'' }, Attribute { name: "c", raw: "&lt;", quote: '"' }]);
        assert_eq!(root.children.len(), 4);
        assert!(root.children[0].is(Kind::Text) && matches!(root.children[1], Node::Element(_)));
        assert!(root.children[2].is(Kind::Cdata) && root.children[3].is(Kind::Instruction));
    }

    #[test]
    fn rejects_what_is_not_well_formed() {
        for (source, reason) in [
            ("", "ningún elemento"),
            ("<a>", "<a> no se cierra"),
            ("<a></b>", "se esperaba </a>"),
            ("</a>", "apertura"),
            ("<a/><b/>", "un elemento raíz"),
            ("<a></a><b/>", "un elemento raíz"),
            ("<a/>x", "fuera del elemento raíz"),
            ("<a b=1/>", "entre comillas"),
            ("<a b/>", "le falta su valor"),
            ("<a b=\"1\" b=\"2\"/>", "repetido"),
            ("<a b=\"1\"c=\"2\"/>", "falta un espacio"),
            ("<a b=\"<\"/>", "&lt;"),
            ("<a>x & y</a>", "&amp;"),
            ("<a>&#0;</a>", "no es un carácter válido"),
            ("<a>&#x110000;</a>", "no es un carácter válido"),
            ("<a>1 < 2</a>", "&lt;"),
            ("<a>]]></a>", "]]"),
            ("<a><!-- -- --></a>", "«--»"),
            ("<a><!-- </a>", "comentario sin cerrar"),
            ("<a><![CDATA[ </a>", "CDATA sin cerrar"),
            (" <?xml version=\"1.0\"?><a/>", "lo primero"),
            ("<!DOCTYPE a", "DOCTYPE sin cerrar"),
            ("<a>\u{1}</a>", "U+0001"),
            ("<1/>", "nombre de etiqueta"),
        ] {
            let error = parse(source).unwrap_err();
            assert!(error.reason.contains(reason), "{source}: {error}");
        }
    }

    #[test]
    fn gives_the_position_of_the_error() {
        let error = parse("<a>\n  <b>\n  </c>\n</a>").unwrap_err();
        assert!(error.message.starts_with("Línea 3, columna 3: se esperaba </b>"), "{error}");
        assert!(parse(&"<a>".repeat(50_000)).unwrap_err().reason.contains("anidamiento"));
    }

    #[test]
    fn decodes_known_references_and_reports_the_others() {
        let mut unknown = Vec::new();
        let text = decode("&lt;&#241;&#x1F680;&amp;lt;&nbsp;&toString;\r\n", &mut |entity| unknown.push(entity.to_owned()));
        assert_eq!(text, "<ñ🚀&lt;&nbsp;&toString;\n");
        assert_eq!(unknown, ["&nbsp;", "&toString;"]);
    }

    #[test]
    fn encodes_so_that_decoding_gives_the_same_text() {
        let text = "<a href=\"x\">'&amp;' ]]>\r\n\t";
        assert_eq!(decode(&encode_text(text), &mut |_| {}), text);
        assert_eq!(decode(&encode_attribute(text), &mut |_| {}), text);
        assert!(!encode_attribute(text).contains(['"', '<', '\n', '\t', '\r']));
    }

    #[test]
    fn checks_names() {
        assert!(["a", "_x", "ns:a-1.b", "año"].into_iter().all(is_name));
        assert!(!["", "1a", "a b", "-a", "a/"].into_iter().any(is_name));
    }
}
