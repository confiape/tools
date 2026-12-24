//! Third step: gives a meaning to the tree, and finds what is not valid in it.
//! Port of the composer of `yaml` for JavaScript, see `mod.rs`.

use std::collections::HashSet;

use super::cst::{self, Item, Kind, Token};
use super::scalar;
use super::{CORE, Code, Content, Directives, Document, Node, Pair, Problem, Style, Value};
use crate::encoding::percent_decode;

/// Joins every document of the text.
pub fn compose(source: &str, tokens: Vec<cst::Node>, unique_keys: bool) -> Vec<Document> {
    let mut composer = Composer {
        source,
        unique_keys,
        errors: Vec::new(),
        warnings: Vec::new(),
        directives: Directives::default(),
        reset_directives: false,
        at_key: false,
        at_root: true,
    };
    let mut documents: Vec<Document> = Vec::new();
    let mut prelude: Vec<&str> = Vec::new();
    let mut at_directives = false;
    for node in &tokens {
        let token = node.token;
        match token.kind {
            Kind::Directive => {
                composer.directive(token);
                prelude.push(token.text(source));
                at_directives = true;
            }
            Kind::Document => {
                let mut document = composer.document(node);
                if at_directives && !document.directives.start {
                    composer.error(token.offset, Code::MissingChar);
                }
                before_document(&mut document, &prelude);
                document.errors = std::mem::take(&mut composer.errors);
                document.warnings = std::mem::take(&mut composer.warnings);
                prelude.clear();
                documents.push(document);
                at_directives = false;
            }
            Kind::Comment | Kind::Newline => prelude.push(token.text(source)),
            Kind::Error => {
                let problem = Problem { code: Code::Unexpected, offset: token.offset };
                match documents.last_mut() {
                    Some(document) if !at_directives => document.errors.push(problem),
                    _ => composer.errors.push(problem),
                }
            }
            Kind::DocEnd => {
                let Some(document) = documents.last_mut() else {
                    composer.error(token.offset, Code::Unexpected);
                    continue;
                };
                document.directives.end = true;
                let (comment, _) = composer.end(node.end.as_deref(), token.end(), true);
                after_document(document, &mut composer, &mut prelude);
                append(&mut document.comment, "\n", &comment);
            }
            _ => {}
        }
    }
    if let Some(document) = documents.last_mut() {
        after_document(document, &mut composer, &mut prelude);
    }
    documents
}

fn append(text: &mut String, separator: &str, more: &str) {
    if !more.is_empty() {
        if !text.is_empty() {
            text.push_str(separator);
        }
        text.push_str(more);
    }
}

/// Comments between documents, and whether there is an empty line after them.
fn read_prelude(prelude: &[&str]) -> (String, bool) {
    let mut comment = String::new();
    let mut at_comment = false;
    let mut after_empty = false;
    let mut i = 0;
    while i < prelude.len() {
        match prelude[i].as_bytes().first() {
            Some(b'#') => {
                append(&mut comment, if after_empty { "\n\n" } else { "\n" }, or_space(&prelude[i][1..]));
                at_comment = true;
                after_empty = false;
            }
            Some(b'%') => {
                if prelude.get(i + 1).is_none_or(|next| !next.starts_with('#')) {
                    i += 1;
                }
                at_comment = false;
            }
            _ => {
                after_empty |= !at_comment;
                at_comment = false;
            }
        }
        i += 1;
    }
    (comment, after_empty)
}

fn or_space(text: &str) -> &str {
    if text.is_empty() { " " } else { text }
}

fn before_document(document: &mut Document, prelude: &[&str]) {
    let (comment, after_empty) = read_prelude(prelude);
    if comment.is_empty() {
        return;
    }
    let has_start = document.directives.start;
    let node = &mut document.content;
    let target = if after_empty || has_start {
        document.comment_before = comment;
        return;
    } else if node.flow {
        node
    } else {
        match &mut node.content {
            Content::Seq(items) if !items.is_empty() => &mut items[0],
            Content::Map(pairs) if !pairs.is_empty() => &mut pairs[0].key,
            _ => node,
        }
    };
    let known = std::mem::replace(&mut target.comment_before, comment);
    append(&mut target.comment_before, "\n", &known);
}

fn after_document(document: &mut Document, composer: &mut Composer, prelude: &mut Vec<&str>) {
    append(&mut document.comment, "\n", &read_prelude(prelude).0);
    document.errors.append(&mut composer.errors);
    document.warnings.append(&mut composer.warnings);
    prelude.clear();
}

/// What precedes a node: its comments, anchor and tag.
struct Props {
    comma: Option<Token>,
    found: Option<Token>,
    space_before: bool,
    comment: String,
    has_newline: bool,
    anchor: Option<Token>,
    tag: Option<Token>,
    newline_after: Option<Token>,
    start: usize,
    end: usize,
}

struct Expected<'a> {
    /// Name of the flow collection, if it is one.
    flow: bool,
    indicator: Kind,
    next: Option<&'a Token>,
    offset: usize,
    parent_indent: usize,
    on_new_line: bool,
}

struct Composer<'a> {
    source: &'a str,
    unique_keys: bool,
    errors: Vec<Problem>,
    warnings: Vec<Problem>,
    directives: Directives,
    /// The directives of the previous document do not apply to the next ones.
    reset_directives: bool,
    at_key: bool,
    at_root: bool,
}

fn is_block(node: Option<&cst::Node>) -> bool {
    node.is_some_and(|node| matches!(node.token.kind, Kind::BlockMap | Kind::BlockSeq))
}

fn has_newline(tokens: &[Token]) -> bool {
    tokens.iter().any(|token| token.kind == Kind::Newline)
}

/// Where a node without text is.
fn empty_position(mut offset: usize, before: &[Token]) -> usize {
    for i in (0..before.len()).rev() {
        if matches!(before[i].kind, Kind::Space | Kind::Comment | Kind::Newline) {
            offset -= before[i].len;
            continue;
        }
        return offset + before[i + 1..].iter().take_while(|token| token.kind == Kind::Space).map(|token| token.len).sum::<usize>();
    }
    offset
}

/// Values of the keys of a map, to find the repeated ones.
#[derive(Default)]
struct Keys(HashSet<String>);

impl Keys {
    fn is_new(&mut self, key: &Node) -> bool {
        let Content::Scalar { value, .. } = &key.content else { return true };
        let text = match value {
            Value::Null => "n".into(),
            Value::Bool(value) => format!("b{value}"),
            Value::Int(digits) => format!("i{digits}"),
            Value::Float(value) if value.is_nan() => return true,
            Value::Float(value) => format!("f{}", value + 0.0),
            Value::Text(text) => format!("t{text}"),
            Value::Other(_) => return true,
        };
        self.0.insert(text)
    }
}

impl Composer<'_> {
    fn error(&mut self, offset: usize, code: Code) {
        self.errors.push(Problem { code, offset });
    }

    fn warning(&mut self, offset: usize, code: Code) {
        self.warnings.push(Problem { code, offset });
    }

    fn directive(&mut self, token: Token) {
        if std::mem::take(&mut self.reset_directives) {
            self.directives = Directives { version_1_1: true, ..Directives::default() };
        }
        let mut parts = token.text(self.source).split_ascii_whitespace();
        let name = parts.next().unwrap_or_default();
        let parts: Vec<&str> = parts.collect();
        match name {
            "%TAG" => {
                if parts.len() != 2 {
                    self.error(token.offset, Code::BadDirective);
                }
                if let [handle, prefix, ..] = parts[..] {
                    let tags = &mut self.directives.tags;
                    match tags.iter_mut().find(|(known, _)| known == handle) {
                        Some(known) => known.1 = prefix.to_owned(),
                        None => tags.push((handle.to_owned(), prefix.to_owned())),
                    }
                }
            }
            "%YAML" => {
                self.directives.explicit = true;
                match parts[..] {
                    ["1.1"] => self.directives.version_1_1 = true,
                    ["1.2"] => self.directives.version_1_1 = false,
                    [version] => {
                        let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
                        let is_version = version.split_once('.').is_some_and(|(major, minor)| is_number(major) && is_number(minor));
                        let problem = Problem { code: Code::BadDirective, offset: token.offset + 6 };
                        if is_version { &mut self.warnings } else { &mut self.errors }.push(problem);
                    }
                    _ => self.error(token.offset, Code::BadDirective),
                }
            }
            _ => self.warning(token.offset, Code::BadDirective),
        }
    }

    fn document(&mut self, node: &cst::Node) -> Document {
        let directives = self.directives.clone();
        if directives.version_1_1 {
            self.reset_directives = true;
        } else {
            self.reset_directives = false;
            self.directives = Directives::default();
        }
        // The nodes need these ones, not the ones of the next document.
        let next = std::mem::replace(&mut self.directives, directives);
        self.at_key = false;
        self.at_root = true;
        let value = node.value.as_deref();
        let expected = Expected {
            flow: false,
            indicator: Kind::DocStart,
            next: value.map(|value| &value.token).or(node.end.as_ref().and_then(|end| end.first())),
            offset: node.token.offset,
            parent_indent: 0,
            on_new_line: true,
        };
        let props = self.props(&node.start, expected);
        let starts = props.found.is_some();
        if starts && is_block(value) && !props.has_newline {
            self.error(props.end, Code::MissingChar);
        }
        let content = match value {
            Some(value) => self.node(value, &props),
            None => self.empty(props.end, &node.start, &props),
        };
        let (comment, _) = self.end(node.end.as_deref(), content.end, false);
        let directives = std::mem::replace(&mut self.directives, next);
        Document { content, comment, directives: Directives { start: starts, ..directives }, ..Document::default() }
    }

    /// Comment and end of what follows a node.
    fn end(&mut self, tokens: Option<&[Token]>, mut offset: usize, needs_space: bool) -> (String, usize) {
        let mut comment = String::new();
        let mut has_space = false;
        let mut separator = String::new();
        for token in tokens.unwrap_or_default() {
            let text = token.text(self.source);
            match token.kind {
                Kind::Space => has_space = true,
                Kind::Comment => {
                    if needs_space && !has_space {
                        self.error(token.offset, Code::MissingChar);
                    }
                    append(&mut comment, &separator, or_space(&text[1..]));
                    separator.clear();
                }
                Kind::Newline => {
                    if !comment.is_empty() {
                        separator.push_str(text);
                    }
                    has_space = true;
                }
                _ => self.error(token.offset, Code::Unexpected),
            }
            offset += token.len;
        }
        (comment, offset)
    }

    fn props(&mut self, tokens: &[Token], expected: Expected) -> Props {
        let Expected { flow, indicator, next, offset, parent_indent, on_new_line } = expected;
        let mut at_newline = on_new_line;
        let mut has_space = on_new_line;
        let mut separator = String::new();
        let mut needs_space = false;
        let mut tab: Option<Token> = None;
        let mut start = None;
        let end = tokens.last().map_or(offset, Token::end);
        let mut props = Props {
            comma: None,
            found: None,
            space_before: false,
            comment: String::new(),
            has_newline: false,
            anchor: None,
            tag: None,
            newline_after: None,
            start: end,
            end,
        };
        for &token in tokens {
            let text = token.text(self.source);
            if std::mem::take(&mut needs_space) && !matches!(token.kind, Kind::Space | Kind::Newline | Kind::Comma) {
                self.error(token.offset, Code::MissingChar);
            }
            if let Some(tab) = tab.take()
                && at_newline
                && !matches!(token.kind, Kind::Comment | Kind::Newline)
            {
                self.error(tab.offset, Code::Tab);
            }
            match token.kind {
                Kind::Space => {
                    let before_flow = indicator == Kind::DocStart && next.is_some_and(|next| next.kind == Kind::FlowCollection);
                    if !flow && !before_flow && text.contains('\t') {
                        tab = Some(token);
                    }
                    has_space = true;
                }
                Kind::Comment => {
                    if !has_space {
                        self.error(token.offset, Code::MissingChar);
                    }
                    append(&mut props.comment, &separator, or_space(&text[1..]));
                    separator.clear();
                    at_newline = false;
                }
                Kind::Newline => {
                    if !at_newline {
                        separator.push_str(text);
                    } else if !props.comment.is_empty() {
                        props.comment.push_str(text);
                    } else if props.found.is_none() || indicator != Kind::SeqItem {
                        props.space_before = true;
                    }
                    at_newline = true;
                    props.has_newline = true;
                    if props.anchor.is_some() || props.tag.is_some() {
                        props.newline_after = Some(token);
                    }
                    has_space = true;
                }
                Kind::Anchor | Kind::Tag => {
                    let (known, repeated) = match token.kind {
                        Kind::Anchor => (&mut props.anchor, Code::MultipleAnchors),
                        _ => (&mut props.tag, Code::MultipleTags),
                    };
                    let is_repeated = known.replace(token).is_some();
                    if is_repeated {
                        self.error(token.offset, repeated);
                    }
                    if token.kind == Kind::Anchor && text.ends_with(':') {
                        self.warning(token.end() - 1, Code::BadAlias);
                    }
                    start.get_or_insert(token.offset);
                    at_newline = false;
                    has_space = false;
                    needs_space = true;
                }
                kind if kind == indicator => {
                    if props.anchor.is_some() || props.tag.is_some() {
                        self.error(token.offset, Code::BadPropOrder);
                    }
                    if props.found.replace(token).is_some() {
                        self.error(token.offset, Code::Unexpected);
                    }
                    at_newline = matches!(indicator, Kind::SeqItem | Kind::ExplicitKey);
                    has_space = false;
                }
                Kind::Comma if flow => {
                    if props.comma.replace(token).is_some() {
                        self.error(token.offset, Code::Unexpected);
                    }
                    at_newline = false;
                    has_space = false;
                }
                _ => {
                    self.error(token.offset, Code::Unexpected);
                    at_newline = false;
                    has_space = false;
                }
            }
        }
        if let Some(next) = next {
            let separates = matches!(next.kind, Kind::Space | Kind::Newline | Kind::Comma) || (next.kind == Kind::Scalar && next.len == 0);
            if needs_space && !separates {
                self.error(next.offset, Code::MissingChar);
            }
        }
        if let Some(tab) = tab {
            let before_block = next.is_some_and(|next| matches!(next.kind, Kind::BlockMap | Kind::BlockSeq));
            if (at_newline && tab.indent <= parent_indent) || before_block {
                self.error(tab.offset, Code::Tab);
            }
        }
        props.start = start.unwrap_or(end);
        props
    }

    // Nodes.

    fn node(&mut self, node: &cst::Node, props: &Props) -> Node {
        let token = node.token;
        let mut out = match token.kind {
            Kind::Alias => {
                let alias = self.alias(node);
                if props.anchor.is_some() || props.tag.is_some() {
                    self.error(token.offset, Code::AliasProps);
                }
                alias
            }
            Kind::Scalar | Kind::SingleQuoted | Kind::DoubleQuoted | Kind::BlockScalar => self.scalar(node, props),
            Kind::BlockMap | Kind::BlockSeq | Kind::FlowCollection => self.collection(node, props),
            _ => {
                self.error(token.offset, Code::Unexpected);
                return self.empty(token.offset, &[], props);
            }
        };
        self.anchor(&mut out, props);
        out.space_before |= props.space_before;
        if !props.comment.is_empty() {
            let is_empty = token.kind == Kind::Scalar && token.len == 0;
            *if is_empty { &mut out.comment } else { &mut out.comment_before } = props.comment.clone();
        }
        out
    }

    fn anchor(&mut self, node: &mut Node, props: &Props) {
        if let Some(anchor) = props.anchor
            && !matches!(node.content, Content::Alias(_))
        {
            anchor.text(self.source)[1..].clone_into(&mut node.anchor);
            if node.anchor.is_empty() {
                self.error(anchor.offset, Code::BadAlias);
            }
        }
    }

    /// Node without text, after `before`.
    fn empty(&mut self, offset: usize, before: &[Token], props: &Props) -> Node {
        let offset = empty_position(offset, before);
        let token = Token { kind: Kind::Scalar, offset, len: 0, indent: 0 };
        let mut out = self.scalar(&token.into(), props);
        self.anchor(&mut out, props);
        out.space_before = props.space_before;
        if !props.comment.is_empty() {
            out.comment.clone_from(&props.comment);
            out.end = props.end;
        }
        out
    }

    fn alias(&mut self, node: &cst::Node) -> Node {
        let token = node.token;
        let name = &token.text(self.source)[1..];
        if name.is_empty() {
            self.error(token.offset, Code::BadAlias);
        }
        if name.ends_with(':') {
            self.warning(token.end() - 1, Code::BadAlias);
        }
        let (comment, end) = self.end(node.end.as_deref(), token.end(), true);
        Node { content: Content::Alias(name.to_owned()), comment, start: token.offset, end, ..Node::default() }
    }

    /// Resolves a tag as written.
    fn tag_name(&mut self, token: Token) -> Option<String> {
        let text = token.text(self.source);
        if text == "!" {
            return Some("!".into());
        }
        if let Some(verbatim) = text.strip_prefix("!<") {
            let name = verbatim.strip_suffix('>');
            match name {
                None => self.error(token.offset, Code::Unclosed('>')),
                Some("!" | "!!") => self.error(token.offset, Code::Tag),
                Some(_) => {}
            }
            return name.filter(|name| !matches!(*name, "!" | "!!")).map(str::to_owned);
        }
        let split = text.rfind('!').map_or(0, |at| at + 1);
        let (handle, suffix) = text.split_at(split);
        if suffix.is_empty() {
            self.error(token.offset, Code::Tag);
        }
        if let Some((_, prefix)) = self.directives.tags.iter().find(|(known, _)| known == handle) {
            let name = percent_decode(suffix).map(|suffix| format!("{prefix}{suffix}"));
            if name.is_none() {
                self.error(token.offset, Code::Tag);
            }
            return name;
        }
        if handle == "!" {
            return Some(text.to_owned());
        }
        self.error(token.offset, Code::Tag);
        None
    }

    fn scalar(&mut self, node: &cst::Node, props: &Props) -> Node {
        let token = node.token;
        let (text, style, comment, end) = if token.kind == Kind::BlockScalar {
            self.block_scalar(node)
        } else {
            let text = token.text(self.source);
            let (text, style) = match token.kind {
                Kind::SingleQuoted => (self.single_quoted(text, token.offset), Style::SingleQuoted),
                Kind::DoubleQuoted => (self.double_quoted(text, token.offset), Style::DoubleQuoted),
                _ => {
                    if matches!(text.as_bytes().first(), Some(b'\t' | b',' | b'%' | b'|' | b'>' | b'@' | b'`')) {
                        self.error(token.offset, Code::BadScalarStart);
                    }
                    (unfold_lines(text), Style::Plain)
                }
            };
            let (comment, end) = self.end(node.end.as_deref(), token.end(), true);
            (text, style, comment, end)
        };
        let tag = props.tag.and_then(|tag| self.tag_name(tag)).unwrap_or_default();
        let version_1_1 = self.directives.version_1_1;
        let value = if tag.is_empty() && token.kind == Kind::Scalar {
            scalar::plain(&text, version_1_1)
        } else if tag.is_empty() || tag == "!" {
            Value::Text(text.clone())
        } else {
            self.tagged_scalar(&text, &tag, props.tag.unwrap_or(token).offset)
        };
        let content = Content::Scalar { value, source: text, style };
        Node { content, tag, comment, start: token.offset, end, ..Node::default() }
    }

    fn tagged_scalar(&mut self, text: &str, tag: &str, offset: usize) -> Value {
        let name = tag.strip_prefix(CORE).unwrap_or_default();
        if name == "str" {
            return Value::Text(text.to_owned());
        }
        if let Some(value) = scalar::tagged(text, name, self.directives.version_1_1) {
            return value;
        }
        match name {
            "binary" => {
                let valid = text.bytes().all(|b| b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b"+/=".contains(&b));
                if !valid {
                    self.error(offset, Code::Tag);
                }
                Value::Other(text.to_owned())
            }
            "timestamp" => {
                if !matches!(scalar::plain(text, true), Value::Other(_)) {
                    self.error(offset, Code::Tag);
                }
                Value::Other(text.to_owned())
            }
            _ => {
                self.warning(offset, Code::Tag);
                Value::Text(text.to_owned())
            }
        }
    }

    fn block_scalar(&mut self, node: &cst::Node) -> (String, Style, String, usize) {
        let header = node.start[0];
        let mut explicit = 0;
        let mut chomp = None;
        let mut is_wrong = false;
        for (i, byte) in header.text(self.source).bytes().enumerate().skip(1) {
            match byte {
                b'-' | b'+' if chomp.is_none() => chomp = Some(byte),
                b'1'..=b'9' if explicit == 0 => explicit = usize::from(byte - b'0'),
                _ if !is_wrong => {
                    is_wrong = true;
                    self.error(header.offset + i, Code::Unexpected);
                }
                _ => {}
            }
        }
        let mut has_space = false;
        let mut comment = String::new();
        for token in &node.start[1..] {
            match token.kind {
                Kind::Space => has_space = true,
                Kind::Newline => {}
                Kind::Comment => {
                    if !has_space {
                        self.error(token.offset, Code::MissingChar);
                    }
                    token.text(self.source)[1..].clone_into(&mut comment);
                }
                _ => self.error(token.offset, Code::Unexpected),
            }
        }
        let folded = header.text(self.source).starts_with('>');
        let style = if folded { Style::Folded } else { Style::Literal };
        let begin = node.start.last().map_or(header.end(), Token::end);
        let end = begin + node.token.len;
        let content = &self.source[begin..end];

        // Indentation and rest of each line.
        let lines: Vec<(&str, &str)> = if content.is_empty() {
            Vec::new()
        } else {
            content.split('\n').map(|line| line.split_at(line.bytes().take_while(|&b| b == b' ').count())).collect()
        };
        let is_empty = |line: &(&str, &str)| matches!(line.1, "" | "\r");
        let mut last = lines.iter().rposition(|line| !is_empty(line)).map_or(0, |at| at + 1);
        if last == 0 {
            let breaks = if chomp == Some(b'+') && !lines.is_empty() { (lines.len() - 1).max(1) } else { 0 };
            return ("\n".repeat(breaks), style, comment, end);
        }
        let mut trim = node.token.indent + explicit;
        let mut offset = begin;
        let mut first = 0;
        for (i, line) in lines[..last].iter().enumerate() {
            let (indent, text) = *line;
            if is_empty(line) {
                if explicit == 0 && indent.len() > trim {
                    trim = indent.len();
                }
            } else {
                if indent.len() < trim {
                    self.error(offset + indent.len(), Code::MissingChar);
                }
                if explicit == 0 {
                    trim = indent.len();
                }
                first = i;
                if trim == 0 && !self.at_root {
                    self.error(offset, Code::BadIndent);
                }
                break;
            }
            offset += indent.len() + text.len() + 1;
        }
        if let Some(longer) = lines[last..].iter().rposition(|line| line.0.len() > trim) {
            last += longer + 1;
        }
        let extra = |indent: &str| " ".repeat(indent.len().saturating_sub(trim));
        let mut value = String::new();
        let mut separator = "";
        let mut was_indented = false;
        for line in &lines[..first] {
            value.push_str(&extra(line.0));
            value.push('\n');
        }
        for &(indent, text) in &lines[first..last] {
            let line_start = offset;
            offset += indent.len() + text.len() + 1;
            let text = text.strip_suffix('\r').unwrap_or(text);
            if !text.is_empty() && indent.len() < trim {
                self.error(line_start + indent.len(), Code::BadIndent);
            }
            if !folded {
                value.push_str(separator);
                value.push_str(&extra(indent));
                value.push_str(text);
                separator = "\n";
            } else if indent.len() > trim || text.starts_with('\t') {
                if separator == " " {
                    separator = "\n";
                } else if !was_indented && separator == "\n" {
                    separator = "\n\n";
                }
                value.push_str(separator);
                value.push_str(&extra(indent));
                value.push_str(text);
                separator = "\n";
                was_indented = true;
            } else if text.is_empty() {
                if separator == "\n" {
                    value.push('\n');
                } else {
                    separator = "\n";
                }
            } else {
                value.push_str(separator);
                value.push_str(text);
                separator = " ";
                was_indented = false;
            }
        }
        match chomp {
            Some(b'-') => {}
            Some(_) => {
                for line in &lines[last..] {
                    value.push('\n');
                    value.push_str(&extra(line.0));
                }
                if !value.ends_with('\n') {
                    value.push('\n');
                }
            }
            None => value.push('\n'),
        }
        (value, style, comment, end)
    }

    fn single_quoted(&mut self, text: &str, offset: usize) -> String {
        let closed = text.len() > 1 && text.ends_with('\'');
        if !closed {
            self.error(offset + text.len(), Code::MissingChar);
        }
        let end = if closed { text.len() - 1 } else { text.len() };
        unfold_lines(&text[1..end]).replace("''", "'")
    }

    fn double_quoted(&mut self, text: &str, offset: usize) -> String {
        let closed = text.len() > 1 && text.ends_with('"');
        let bytes = text.as_bytes();
        let end = if closed { text.len() - 1 } else { text.len() };
        let at = |i: usize| bytes.get(i).copied();
        let mut out = String::new();
        // Halves of characters written as two \u escapes.
        let mut units: Vec<u16> = Vec::new();
        let flush = |units: &mut Vec<u16>, out: &mut String| {
            out.extend(char::decode_utf16(units.drain(..)).map(|c| c.unwrap_or('\u{fffd}')));
        };
        let mut i = 1;
        while i < end {
            let byte = bytes[i];
            if byte != b'\\' {
                flush(&mut units, &mut out);
            }
            match byte {
                b'\r' if at(i + 1) == Some(b'\n') => i += 1,
                b'\n' => {
                    let mut breaks = 0;
                    i += 1;
                    while let Some(next @ (b' ' | b'\t' | b'\n' | b'\r')) = at(i) {
                        if next == b'\r' && at(i + 1) != Some(b'\n') {
                            break;
                        }
                        breaks += usize::from(next == b'\n');
                        i += 1;
                    }
                    out.push_str(&if breaks == 0 { " ".into() } else { "\n".repeat(breaks) });
                }
                b' ' | b'\t' => {
                    let start = i;
                    while matches!(at(i), Some(b' ' | b'\t')) {
                        i += 1;
                    }
                    let before_break = at(i) == Some(b'\n') || (at(i) == Some(b'\r') && at(i + 1) == Some(b'\n'));
                    if !before_break {
                        out.push_str(&text[start..i]);
                    }
                }
                b'\\' => {
                    let next = text[i + 1..].chars().next().unwrap_or('\\');
                    let length = match next {
                        'x' => 2,
                        'u' => 4,
                        'U' => 8,
                        _ => 0,
                    };
                    if length > 0 {
                        let digits = text.get(i + 2..i + 2 + length).filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()));
                        let code = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok()).filter(|&code| code <= 0x10_ffff);
                        match (code, code.and_then(char::from_u32)) {
                            (Some(code), None) => units.push(code as u16),
                            (_, Some(c)) => {
                                flush(&mut units, &mut out);
                                out.push(c);
                            }
                            (None, None) => {
                                self.error(offset + i, Code::BadEscape);
                                flush(&mut units, &mut out);
                                out.push_str(&text[i..(i + 2).min(end)]);
                                i += 2;
                                continue;
                            }
                        }
                        i += 2 + length;
                        continue;
                    }
                    flush(&mut units, &mut out);
                    let line_break = match next {
                        '\n' => 1,
                        '\r' if at(i + 2) == Some(b'\n') => 2,
                        _ => 0,
                    };
                    i += 1 + if line_break > 0 { line_break } else { next.len_utf8() };
                    if line_break > 0 {
                        while matches!(at(i), Some(b' ' | b'\t')) {
                            i += 1;
                        }
                        continue;
                    }
                    let c = match next {
                        '0' => '\0',
                        'a' => '\u{7}',
                        'b' => '\u{8}',
                        'e' => '\u{1b}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' | '\t' => '\t',
                        'v' => '\u{b}',
                        'N' => '\u{85}',
                        '_' => '\u{a0}',
                        'L' => '\u{2028}',
                        'P' => '\u{2029}',
                        ' ' | '"' | '/' | '\\' => next,
                        _ => {
                            self.error(offset + i - 1 - next.len_utf8(), Code::BadEscape);
                            out.push('\\');
                            next
                        }
                    };
                    out.push(c);
                }
                _ => {
                    let len = text[i..].bytes().take_while(|b| !matches!(b, b'\\' | b' ' | b'\t' | b'\n' | b'\r')).count().max(1);
                    let stop = (i + len).min(end);
                    out.push_str(&text[i..stop]);
                    i = stop;
                }
            }
        }
        flush(&mut units, &mut out);
        if !closed {
            self.error(offset + text.len(), Code::MissingChar);
        }
        out
    }

    // Collections.

    fn collection(&mut self, node: &cst::Node, props: &Props) -> Node {
        let kind = node.token.kind;
        let tag = props.tag.and_then(|tag| self.tag_name(tag));
        if kind == Kind::BlockSeq {
            let last = [props.anchor, props.tag].into_iter().flatten().max_by_key(|token| token.offset);
            if let Some(last) = last
                && props.newline_after.is_none_or(|newline| newline.offset < last.offset)
            {
                self.error(last.offset, Code::MissingChar);
            }
        }
        let is_map = match kind {
            Kind::FlowCollection => self.source.as_bytes()[node.token.offset] == b'{',
            _ => kind == Kind::BlockMap,
        };
        let resolved = tag.as_deref().unwrap_or("!");
        let name = resolved.strip_prefix(CORE).unwrap_or_default();
        let tag_offset = props.tag.map_or(0, |tag| tag.offset);
        let known = resolved == "!" || name == if is_map { "map" } else { "seq" } || (is_map && name == "set") || (!is_map && matches!(name, "omap" | "pairs"));
        if !known {
            let other = matches!(name, "binary" | "merge" | "omap" | "pairs" | "set" | "timestamp");
            self.warning(tag_offset, if other { Code::BadCollectionType } else { Code::Tag });
        }
        let mut out = match kind {
            Kind::BlockMap => self.block_map(node),
            Kind::BlockSeq => self.block_seq(node),
            _ => self.flow_collection(node, is_map),
        };
        let is_single = |item: &Node| item.pairs().is_some_and(|pairs| pairs.len() == 1);
        let fits = match &out.content {
            Content::Map(pairs) if name == "set" => pairs.iter().all(|pair| pair.value.as_ref().is_none_or(Node::is_null)),
            Content::Seq(items) if matches!(name, "omap" | "pairs") => items.iter().all(is_single),
            _ => true,
        };
        if !fits {
            self.error(tag_offset, Code::Tag);
        }
        out.tag = match tag {
            Some(tag) if tag == "!" => format!("{CORE}{}", if is_map { "map" } else { "seq" }),
            tag => tag.unwrap_or_default(),
        };
        out
    }

    fn block_map(&mut self, map: &cst::Node) -> Node {
        self.at_root = false;
        let indent = map.token.indent;
        let mut offset = map.token.offset;
        let mut comment_end = None;
        let mut comment = String::new();
        let mut pairs: Vec<Pair> = Vec::new();
        let mut keys = Keys::default();
        for Item { start, key, sep, value, .. } in &map.items {
            let (key, value) = (key.as_deref(), value.as_deref());
            let next = key.map(|key| &key.token).or(sep.as_ref().and_then(|sep| sep.first()));
            let expected = Expected { flow: false, indicator: Kind::ExplicitKey, next, offset, parent_indent: indent, on_new_line: true };
            let key_props = self.props(start, expected);
            let implicit = key_props.found.is_none();
            if implicit {
                if let Some(key) = key {
                    if key.token.kind == Kind::BlockSeq {
                        self.error(offset, Code::BlockAsImplicitKey);
                    } else if key.token.indent != indent {
                        self.error(offset, Code::BadIndent);
                    }
                }
                if key_props.anchor.is_none() && key_props.tag.is_none() && sep.is_none() {
                    comment_end = Some(key_props.end);
                    append(&mut comment, "\n", &key_props.comment);
                    continue;
                }
                if key_props.newline_after.is_some() || key.is_some_and(|key| contains_newline(key, self.source)) {
                    let at = key.map(|key| key.token.offset).or(start.last().map(|token| token.offset));
                    self.error(at.unwrap_or(offset), Code::MultilineKey);
                }
            } else if key_props.found.is_some_and(|found| found.indent != indent) {
                self.error(offset, Code::BadIndent);
            }

            self.at_key = true;
            let mut key_node = match key {
                Some(key) => self.node(key, &key_props),
                None => self.empty(key_props.end, start, &key_props),
            };
            self.at_key = false;
            if self.unique_keys && !keys.is_new(&key_node) {
                self.error(key_props.end, Code::DuplicateKey);
            }

            let sep = sep.as_deref().unwrap_or_default();
            let expected = Expected {
                flow: false,
                indicator: Kind::MapValue,
                next: value.map(|value| &value.token),
                offset: key_node.end,
                parent_indent: indent,
                on_new_line: key.is_none_or(|key| key.token.kind == Kind::BlockScalar),
            };
            let value_props = self.props(sep, expected);
            offset = value_props.end;
            let Some(found) = value_props.found else {
                if implicit {
                    self.error(key_node.start, Code::MissingChar);
                }
                append(&mut key_node.comment, "\n", &value_props.comment);
                pairs.push(Pair { key: key_node, value: None });
                continue;
            };
            if implicit {
                if value.is_some_and(|value| value.token.kind == Kind::BlockMap) && !value_props.has_newline {
                    self.error(offset, Code::BlockAsImplicitKey);
                }
                if self.is_long(key_props.start, found.offset) {
                    self.error(key_node.start, Code::LongKey);
                }
            }
            let value_node = match value {
                Some(value) => self.node(value, &value_props),
                None => self.empty(offset, sep, &value_props),
            };
            offset = value_node.end;
            pairs.push(Pair { key: key_node, value: Some(value_node) });
        }
        if comment_end.is_some_and(|end| end < offset) {
            self.error(comment_end.unwrap_or_default(), Code::Unexpected);
        }
        Node { content: Content::Map(pairs), comment, start: map.token.offset, end: comment_end.unwrap_or(offset), ..Node::default() }
    }

    fn is_long(&self, start: usize, end: usize) -> bool {
        end > start + 1024 && self.source[start..end].encode_utf16().count() > 1024
    }

    fn block_seq(&mut self, seq: &cst::Node) -> Node {
        self.at_root = false;
        self.at_key = false;
        let mut offset = seq.token.offset;
        let mut comment_end = None;
        let mut comment = String::new();
        let mut items = Vec::new();
        for Item { start, value, .. } in &seq.items {
            let value = value.as_deref();
            let next = value.map(|value| &value.token);
            let expected = Expected { flow: false, indicator: Kind::SeqItem, next, offset, parent_indent: seq.token.indent, on_new_line: true };
            let props = self.props(start, expected);
            if props.found.is_none() {
                if props.anchor.is_none() && props.tag.is_none() && value.is_none() {
                    comment_end = Some(props.end);
                    if !props.comment.is_empty() {
                        comment = props.comment;
                    }
                    continue;
                }
                if value.is_some_and(|value| value.token.kind == Kind::BlockSeq) {
                    self.error(props.end, Code::BadIndent);
                } else {
                    self.error(offset, Code::MissingChar);
                }
            }
            let node = match value {
                Some(value) => self.node(value, &props),
                None => self.empty(props.end, start, &props),
            };
            offset = node.end;
            items.push(node);
        }
        Node { content: Content::Seq(items), comment, start: seq.token.offset, end: comment_end.unwrap_or(offset), ..Node::default() }
    }

    fn flow_collection(&mut self, flow: &cst::Node, is_map: bool) -> Node {
        self.at_root = false;
        self.at_key = false;
        let indent = flow.token.indent;
        let mut offset = flow.token.offset + 1;
        let mut comment = String::new();
        let mut items: Vec<Node> = Vec::new();
        let mut pairs: Vec<Pair> = Vec::new();
        let mut keys = Keys::default();
        for (i, Item { start, key, sep, value, .. }) in flow.items.iter().enumerate() {
            let (key, value) = (key.as_deref(), value.as_deref());
            let next = key.map(|key| &key.token).or(sep.as_ref().and_then(|sep| sep.first()));
            let expected = Expected { flow: true, indicator: Kind::ExplicitKey, next, offset, parent_indent: indent, on_new_line: false };
            let mut props = self.props(start, expected);
            if props.found.is_none() {
                if props.anchor.is_none() && props.tag.is_none() && sep.is_none() && value.is_none() {
                    match props.comma {
                        Some(comma) if i == 0 => self.error(comma.offset, Code::Unexpected),
                        _ if i + 1 < flow.items.len() => self.error(props.start, Code::Unexpected),
                        _ => {}
                    }
                    append(&mut comment, "\n", &props.comment);
                    offset = props.end;
                    continue;
                }
                if !is_map
                    && let Some(key) = key.filter(|key| contains_newline(key, self.source))
                {
                    self.error(key.token.offset, Code::MultilineKey);
                }
            }
            match props.comma {
                Some(comma) if i == 0 => self.error(comma.offset, Code::Unexpected),
                None if i > 0 => self.error(props.start, Code::MissingChar),
                _ => {}
            }
            if i > 0 && !props.comment.is_empty() {
                // A comment right after the comma is about the previous item.
                let first = start.iter().find(|token| !matches!(token.kind, Kind::Comma | Kind::Space));
                let previous = if is_map { pairs.last_mut().map(|pair| pair.value.as_mut().unwrap_or(&mut pair.key)) } else { items.last_mut() };
                if let (Some(first), Some(previous)) = (first.filter(|token| token.kind == Kind::Comment && token.len > 1), previous) {
                    let text = &first.text(self.source)[1..];
                    append(&mut previous.comment, "\n", text);
                    props.comment = props.comment.get(text.len() + 1..).unwrap_or_default().to_owned();
                }
            }
            if !is_map && sep.is_none() && props.found.is_none() {
                let node = match value {
                    Some(value) => self.node(value, &props),
                    None => self.empty(props.end, &[], &props),
                };
                offset = node.end;
                if is_block(value) {
                    self.error(node.start, Code::BlockInFlow);
                }
                items.push(node);
                continue;
            }

            self.at_key = true;
            let mut key_node = match key {
                Some(key) => self.node(key, &props),
                None => self.empty(props.end, start, &props),
            };
            if is_block(key) {
                self.error(key_node.start, Code::BlockInFlow);
            }
            self.at_key = false;
            let sep = sep.as_deref().unwrap_or_default();
            let next = value.map(|value| &value.token);
            let expected = Expected { flow: true, indicator: Kind::MapValue, next, offset: key_node.end, parent_indent: indent, on_new_line: false };
            let value_props = self.props(sep, expected);
            if let Some(found) = value_props.found {
                if !is_map && props.found.is_none() {
                    let before = sep.iter().take_while(|token| token.offset != found.offset);
                    if let Some(newline) = before.into_iter().find(|token| token.kind == Kind::Newline) {
                        self.error(newline.offset, Code::MultilineKey);
                    }
                    if self.is_long(props.start, found.offset) {
                        self.error(found.offset, Code::LongKey);
                    }
                }
            } else if let Some(value) = value {
                let starts_colon = value.token.len > 0 && self.source.as_bytes()[value.token.offset] == b':';
                self.error(if starts_colon { value.token.offset } else { value_props.start }, Code::MissingChar);
            }
            let value_node = match value {
                Some(value) => Some(self.node(value, &value_props)),
                None if value_props.found.is_some() => Some(self.empty(value_props.end, sep, &value_props)),
                None => None,
            };
            match &value_node {
                Some(node) if is_block(value) => self.error(node.start, Code::BlockInFlow),
                Some(_) => {}
                None => append(&mut key_node.comment, "\n", &value_props.comment),
            }
            offset = value_node.as_ref().map_or(value_props.end, |node| node.end);
            if is_map {
                if self.unique_keys && !keys.is_new(&key_node) {
                    self.error(props.end, Code::DuplicateKey);
                }
                pairs.push(Pair { key: key_node, value: value_node });
            } else {
                let (start, end) = (key_node.start, value_node.as_ref().unwrap_or(&key_node).end);
                let content = Content::Map(vec![Pair { key: key_node, value: value_node }]);
                items.push(Node { content, flow: true, start, end, ..Node::default() });
            }
        }
        let close = if is_map { '}' } else { ']' };
        let mut rest = flow.end.as_deref().unwrap_or_default();
        let mut end = offset;
        match rest.first() {
            Some(first) if self.source[first.offset..].starts_with(close) => {
                end = first.end();
                rest = &rest[1..];
            }
            first => {
                self.error(offset, Code::Unclosed(close));
                if first.is_some_and(|first| first.len == 1) {
                    rest = &rest[1..];
                }
            }
        }
        if !rest.is_empty() {
            let (more, after) = self.end(Some(rest), end, true);
            append(&mut comment, "\n", &more);
            end = after;
        }
        let content = if is_map { Content::Map(pairs) } else { Content::Seq(items) };
        Node { content, flow: true, comment, start: flow.token.offset, end, ..Node::default() }
    }
}

fn contains_newline(key: &cst::Node, source: &str) -> bool {
    let breaks = |tokens: Option<&Vec<Token>>| tokens.is_some_and(|tokens| has_newline(tokens));
    match key.token.kind {
        Kind::Alias | Kind::Scalar | Kind::DoubleQuoted | Kind::SingleQuoted => key.token.text(source).contains('\n') || breaks(key.end.as_ref()),
        Kind::FlowCollection => key.items.iter().any(|item| {
            let inside = |node: &Option<Box<cst::Node>>| node.as_deref().is_some_and(|node| contains_newline(node, source));
            has_newline(&item.start) || breaks(item.sep.as_ref()) || inside(&item.key) || inside(&item.value)
        }),
        _ => true,
    }
}

/// Joins the lines of a scalar: one line break is a space, and more are one less.
fn unfold_lines(text: &str) -> String {
    if !text.contains('\n') {
        return text.to_owned();
    }
    const SPACES: [char; 2] = [' ', '\t'];
    let mut lines = text.split('\n').peekable();
    let clean = |line: &str| line.strip_suffix('\r').unwrap_or(line).trim_end_matches(SPACES).to_owned();
    let mut out = lines.next().map(clean).unwrap_or_default();
    let mut separator = " ";
    while let Some(line) = lines.next() {
        if lines.peek().is_none() {
            out.push_str(separator);
            out.push_str(line.trim_start_matches(SPACES));
            break;
        }
        let line = clean(line);
        let line = line.trim_start_matches(SPACES);
        if line.is_empty() {
            if separator == "\n" {
                out.push('\n');
            } else {
                separator = "\n";
            }
        } else {
            out.push_str(separator);
            out.push_str(line);
            separator = " ";
        }
    }
    out
}
