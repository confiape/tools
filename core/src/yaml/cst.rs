//! Second step: groups the tokens in a tree that still has every space and
//! comment. Port of the CST parser of `yaml` for JavaScript, see `mod.rs`.

use super::lexer::{Lexeme, lex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    ByteOrderMark,
    DocMode,
    FlowErrorEnd,
    DocStart,
    DocEnd,
    Newline,
    SeqItem,
    ExplicitKey,
    MapValue,
    FlowMapStart,
    FlowMapEnd,
    FlowSeqStart,
    FlowSeqEnd,
    Comma,
    #[default]
    Space,
    Comment,
    Directive,
    Alias,
    Anchor,
    Tag,
    SingleQuoted,
    DoubleQuoted,
    BlockHeader,
    Scalar,
    BlockScalar,
    BlockMap,
    BlockSeq,
    FlowCollection,
    Document,
    Error,
}

/// Piece of the text, from `offset`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Token {
    pub kind: Kind,
    pub offset: usize,
    pub len: usize,
    pub indent: usize,
}

impl Token {
    pub fn end(&self) -> usize {
        self.offset + self.len
    }

    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.offset..self.end()]
    }
}

#[derive(Debug, Default)]
pub struct Item {
    pub start: Vec<Token>,
    pub explicit: bool,
    pub key: Option<Box<Node>>,
    pub sep: Option<Vec<Token>>,
    pub value: Option<Box<Node>>,
}

#[derive(Debug, Default)]
pub struct Node {
    /// Without the length of the content for collections and documents.
    pub token: Token,
    pub items: Vec<Item>,
    /// What precedes the content of a document or block scalar.
    pub start: Vec<Token>,
    pub end: Option<Vec<Token>>,
    /// Content of a document.
    pub value: Option<Box<Node>>,
}

impl From<Token> for Node {
    fn from(token: Token) -> Self {
        Self { token, ..Self::default() }
    }
}

impl Node {
    fn collection(kind: Kind, at: Token, item: Item) -> Self {
        Self { token: Token { kind, len: 0, ..at }, items: vec![item], ..Self::default() }
    }
}

/// Nesting that no real file has, and that the recursive steps can handle.
const MAX_DEPTH: usize = 2000;

/// Every directive, document and loose token. `None` with too much nesting.
pub fn parse(source: &str) -> Option<Vec<Node>> {
    let mut parser = Parser { source, out: Vec::new(), stack: Vec::new(), at_new_line: true, token: Token::default(), indent: 0, on_key_line: false };
    let mut offset = 0;
    let mut at_scalar = false;
    for lexeme in lex(source) {
        if parser.stack.len() > MAX_DEPTH {
            return None;
        }
        offset += parser.next(lexeme, offset, &mut at_scalar);
    }
    while !parser.stack.is_empty() {
        parser.pop();
    }
    Some(parser.out)
}

fn kind_of(text: &str) -> Option<Kind> {
    Some(match text {
        "\u{feff}" => Kind::ByteOrderMark,
        "---" => Kind::DocStart,
        "..." => Kind::DocEnd,
        "" | "\n" | "\r\n" => Kind::Newline,
        "-" => Kind::SeqItem,
        "?" => Kind::ExplicitKey,
        ":" => Kind::MapValue,
        "{" => Kind::FlowMapStart,
        "}" => Kind::FlowMapEnd,
        "[" => Kind::FlowSeqStart,
        "]" => Kind::FlowSeqEnd,
        "," => Kind::Comma,
        _ => match text.as_bytes()[0] {
            b' ' | b'\t' => Kind::Space,
            b'#' => Kind::Comment,
            b'%' => Kind::Directive,
            b'*' => Kind::Alias,
            b'&' => Kind::Anchor,
            b'!' => Kind::Tag,
            b'\'' => Kind::SingleQuoted,
            b'"' => Kind::DoubleQuoted,
            b'|' | b'>' => Kind::BlockHeader,
            _ => return None,
        },
    })
}

fn includes(list: &[Token], kind: Kind) -> bool {
    list.iter().any(|token| token.kind == kind)
}

fn is_blank(kind: Kind) -> bool {
    matches!(kind, Kind::Space | Kind::Comment | Kind::Newline)
}

fn is_flow_scalar(kind: Kind) -> bool {
    matches!(kind, Kind::Alias | Kind::Scalar | Kind::SingleQuoted | Kind::DoubleQuoted)
}

/// Takes out the anchor, tag and spaces that belong to the first key of a new map.
fn take_key_props(before: &mut Vec<Token>) -> Vec<Token> {
    let marks = [Kind::DocStart, Kind::ExplicitKey, Kind::MapValue, Kind::SeqItem, Kind::Newline];
    let mut from = before.iter().rposition(|token| marks.contains(&token.kind)).map_or(0, |at| at + 1);
    while before.get(from).is_some_and(|token| token.kind == Kind::Space) {
        from += 1;
    }
    before.split_off(from)
}

/// What precedes the node being added to `parent`.
fn props_of(parent: &mut Node) -> Option<&mut Vec<Token>> {
    match parent.token.kind {
        Kind::Document => Some(&mut parent.start),
        Kind::BlockMap => parent.items.last_mut().map(|item| item.sep.as_mut().unwrap_or(&mut item.start)),
        Kind::BlockSeq => parent.items.last_mut().map(|item| &mut item.start),
        _ => None,
    }
}

/// In `[a b]`, what looked like a key is a value.
fn fix_flow_items(flow: &mut Node, source: &str) {
    if &source[flow.token.offset..=flow.token.offset] != "[" {
        return;
    }
    for item in &mut flow.items {
        let is_value = item.value.is_none() && !includes(&item.start, Kind::ExplicitKey);
        let Some(sep) = item.sep.take_if(|sep| is_value && !includes(sep, Kind::MapValue)) else { continue };
        item.value = item.key.take();
        match &mut item.value {
            Some(value) if is_flow_scalar(value.token.kind) || value.token.kind == Kind::FlowCollection => {
                value.end.get_or_insert_default().extend(sep);
            }
            _ => item.start.extend(sep),
        }
    }
}

struct Parser<'a> {
    source: &'a str,
    out: Vec<Node>,
    /// The last one is the node being built.
    stack: Vec<Node>,
    /// Spaces and indicators count as indentation.
    at_new_line: bool,
    token: Token,
    indent: usize,
    /// In the same line as the key of a block map.
    on_key_line: bool,
}

impl Parser<'_> {
    /// Returns how many bytes it used.
    fn next(&mut self, lexeme: Lexeme, offset: usize, at_scalar: &mut bool) -> usize {
        let len = if let Lexeme::Text(len) = lexeme { len } else { 0 };
        self.token = Token { kind: Kind::Scalar, offset, len, indent: self.indent };
        if std::mem::take(at_scalar) {
            self.step();
            return len;
        }
        let kind = match lexeme {
            Lexeme::Scalar => {
                self.at_new_line = false;
                *at_scalar = true;
                return 0;
            }
            Lexeme::Document => Some(Kind::DocMode),
            Lexeme::FlowEnd => Some(Kind::FlowErrorEnd),
            Lexeme::Text(_) => kind_of(self.token.text(self.source)),
        };
        let Some(kind) = kind else {
            self.token.kind = Kind::Error;
            self.pop_with(self.token.into());
            return len;
        };
        self.token.kind = kind;
        self.step();
        match kind {
            Kind::Newline => {
                self.at_new_line = true;
                self.indent = 0;
            }
            Kind::Space => {
                if self.at_new_line && self.source.as_bytes()[offset] == b' ' {
                    self.indent += len;
                }
            }
            Kind::ExplicitKey | Kind::MapValue | Kind::SeqItem => {
                if self.at_new_line {
                    self.indent += len;
                }
            }
            Kind::DocMode | Kind::FlowErrorEnd => {}
            _ => self.at_new_line = false,
        }
        len
    }

    fn top(&mut self) -> &mut Node {
        self.stack.last_mut().expect("there is an open node")
    }

    fn error(&mut self) {
        self.out.push(Token { kind: Kind::Error, ..self.token }.into());
    }

    fn close_and_retry(&mut self) {
        self.pop();
        self.step();
    }

    fn step(&mut self) {
        let top = self.stack.last().map(|top| top.token.kind);
        if self.token.kind == Kind::DocEnd && top != Some(Kind::DocEnd) {
            while !self.stack.is_empty() {
                self.pop();
            }
            return self.stack.push(self.token.into());
        }
        match top {
            None => self.stream(),
            Some(Kind::Document) => self.document(),
            Some(Kind::BlockScalar) => self.block_scalar(),
            Some(Kind::BlockMap) => self.block_map(),
            Some(Kind::BlockSeq) => self.block_seq(),
            Some(Kind::FlowCollection) => self.flow_collection(),
            Some(Kind::DocEnd) => self.document_end(),
            Some(kind) if is_flow_scalar(kind) => self.scalar(),
            Some(_) => self.pop(),
        }
    }

    fn pop(&mut self) {
        if let Some(node) = self.stack.pop() {
            self.pop_with(node);
        }
    }

    /// Adds a complete node to the one that contains it.
    fn pop_with(&mut self, mut node: Node) {
        let source = self.source;
        let Some(top) = self.stack.last_mut() else { return self.out.push(node) };
        let (kind, parent) = (node.token.kind, top.token.kind);
        if kind == Kind::BlockScalar {
            // Its indentation is the one of its parent, not of its header.
            node.token.indent = if parent == Kind::Document { 0 } else { top.token.indent };
        } else if kind == Kind::FlowCollection {
            if parent == Kind::Document {
                node.token.indent = 0;
            }
            fix_flow_items(&mut node, source);
        }
        // Empty lines and comments after a block belong to what contains it.
        let mut rest = None;
        let is_value = match parent {
            Kind::Document | Kind::BlockSeq => true,
            Kind::BlockMap => top.items.last().is_some_and(|item| item.sep.is_some() && item.value.is_none()),
            _ => false,
        };
        if is_value && matches!(kind, Kind::BlockMap | Kind::BlockSeq) {
            let indent = node.token.indent;
            let is_rest = |item: &mut Item| {
                let is_outside = |token: &Token| is_blank(token.kind) && (indent == 0 || token.kind != Kind::Comment || token.indent < indent);
                item.sep.is_none() && item.value.is_none() && !item.start.is_empty() && item.start.iter().all(is_outside)
            };
            rest = node.items.pop_if(is_rest).map(|item| item.start);
        }
        let node = Box::new(node);
        match parent {
            Kind::Document => {
                top.value = Some(node);
                if rest.is_some() {
                    top.end = rest;
                }
            }
            Kind::BlockScalar => top.start.push(node.token),
            Kind::BlockMap => {
                let item = top.items.last_mut().expect("a map has items");
                if item.value.is_some() {
                    top.items.push(Item { key: Some(node), sep: Some(Vec::new()), ..Item::default() });
                    self.on_key_line = true;
                } else if item.sep.is_some() {
                    item.value = Some(node);
                    if let Some(start) = rest {
                        top.items.push(Item { start, ..Item::default() });
                    }
                } else {
                    item.key = Some(node);
                    item.sep = Some(Vec::new());
                    self.on_key_line = !item.explicit;
                }
            }
            Kind::BlockSeq => {
                let item = top.items.last_mut().expect("a sequence has items");
                if item.value.is_some() {
                    top.items.push(Item { value: Some(node), ..Item::default() });
                } else {
                    item.value = Some(node);
                }
                if let Some(start) = rest {
                    top.items.push(Item { start, ..Item::default() });
                }
            }
            Kind::FlowCollection => match top.items.last_mut() {
                Some(item) if item.value.is_none() && item.sep.is_some() => item.value = Some(node),
                Some(item) if item.value.is_none() => {
                    item.key = Some(node);
                    item.sep = Some(Vec::new());
                }
                _ => top.items.push(Item { key: Some(node), sep: Some(Vec::new()), ..Item::default() }),
            },
            _ => {
                self.pop();
                self.pop_with(*node);
            }
        }
    }

    fn stream(&mut self) {
        match self.token.kind {
            Kind::Directive | Kind::ByteOrderMark | Kind::Space | Kind::Comment | Kind::Newline => self.out.push(self.token.into()),
            Kind::DocMode | Kind::DocStart => {
                let start = if self.token.kind == Kind::DocStart { vec![self.token] } else { Vec::new() };
                self.stack.push(Node { token: Token { kind: Kind::Document, len: 0, ..self.token }, start, ..Node::default() });
            }
            _ => self.error(),
        }
    }

    fn document(&mut self) {
        let token = self.token;
        if self.top().value.is_some() {
            return self.line_end();
        }
        match token.kind {
            Kind::DocStart => {
                if self.top().start.iter().any(|token| !is_blank(token.kind)) {
                    self.close_and_retry();
                } else {
                    self.top().start.push(token);
                }
            }
            Kind::Anchor | Kind::Tag | Kind::Space | Kind::Comment | Kind::Newline => self.top().start.push(token),
            _ => match self.start_value() {
                Some(value) => self.stack.push(value),
                None => self.error(),
            },
        }
    }

    /// The scalar just read is a key if `:` follows.
    fn scalar(&mut self) {
        if self.token.kind != Kind::MapValue {
            return self.line_end();
        }
        let mut key = self.stack.pop().expect("the scalar");
        let sep = key.end.take().unwrap_or_default();
        self.start_map_with(key, sep);
    }

    fn start_map_with(&mut self, key: Node, mut sep: Vec<Token>) {
        sep.push(self.token);
        let start = self.stack.last_mut().and_then(props_of).map(take_key_props).unwrap_or_default();
        let at = key.token;
        let item = Item { start, key: Some(Box::new(key)), sep: Some(sep), ..Item::default() };
        self.on_key_line = true;
        self.stack.push(Node::collection(Kind::BlockMap, at, item));
    }

    fn block_scalar(&mut self) {
        let token = self.token;
        match token.kind {
            Kind::Space | Kind::Comment | Kind::Newline => self.top().start.push(token),
            Kind::Scalar => {
                // The header is in `start`; from here on, the token is the content.
                let top = self.top();
                top.token.len = token.len;
                self.at_new_line = true;
                self.indent = 0;
                self.pop();
            }
            _ => self.close_and_retry(),
        }
    }

    /// Adds a line break after a complete value, or a comment to the value before it.
    fn blank_in_block(&mut self) {
        let token = self.token;
        let node = self.top();
        let indent = node.token.indent;
        let item = node.items.last_mut().expect("a block has items");
        if let Some(value) = &mut item.value {
            let after_comment = value.end.as_mut().filter(|end| end.last().is_some_and(|last| last.kind == Kind::Comment));
            match after_comment {
                Some(end) if token.kind == Kind::Newline => end.push(token),
                _ => node.items.push(Item { start: vec![token], ..Item::default() }),
            }
            return;
        }
        if let Some(sep) = &mut item.sep {
            return sep.push(token);
        }
        let is_indented_comment = token.kind == Kind::Comment && token.indent > indent && item.start.iter().all(|t| matches!(t.kind, Kind::Newline | Kind::Space));
        if is_indented_comment && node.items.len() > 1 {
            let previous = node.items.len() - 2;
            if node.items[previous].value.as_ref().is_some_and(|value| value.end.is_some()) {
                let start = node.items.pop().expect("the last item").start;
                let end = node.items[previous].value.as_mut().and_then(|value| value.end.as_mut()).expect("just checked");
                end.extend(start);
                return end.push(token);
            }
        }
        node.items.last_mut().expect("a block has items").start.push(token);
    }

    fn block_map(&mut self) {
        let token = self.token;
        match token.kind {
            Kind::Newline => {
                self.on_key_line = false;
                return self.blank_in_block();
            }
            Kind::Space | Kind::Comment => return self.blank_in_block(),
            _ => {}
        }
        let on_key_line = self.on_key_line;
        let map = self.stack.last_mut().expect("the map");
        if token.indent < map.token.indent {
            return self.close_and_retry();
        }
        let map_indent = map.token.indent;
        let at_map_indent = !on_key_line && token.indent == map_indent;
        let item = map.items.last_mut().expect("a map has items");
        let has_value = item.value.is_some();
        let at_next = at_map_indent && (item.sep.is_some() || item.explicit) && token.kind != Kind::SeqItem;

        // Lines after an empty value belong to the next node.
        let mut start = Vec::new();
        if at_next
            && !has_value
            && let Some(sep) = &mut item.sep
        {
            let mut breaks = Vec::new();
            for (i, token) in sep.iter().enumerate() {
                match token.kind {
                    Kind::Newline => breaks.push(i),
                    Kind::Space => {}
                    Kind::Comment if token.indent <= map_indent => {}
                    _ => breaks.clear(),
                }
            }
            if let Some(&second) = breaks.get(1) {
                start = sep.split_off(second);
            }
        }
        let next = at_next || has_value;
        let new_map = |item: Item| Node::collection(Kind::BlockMap, token, item);
        match token.kind {
            Kind::Anchor | Kind::Tag => {
                if next {
                    start.push(token);
                    map.items.push(Item { start, ..Item::default() });
                    self.on_key_line = true;
                } else {
                    item.sep.as_mut().unwrap_or(&mut item.start).push(token);
                }
            }
            Kind::ExplicitKey => {
                if item.sep.is_none() && !item.explicit {
                    item.start.push(token);
                    item.explicit = true;
                } else if next {
                    start.push(token);
                    map.items.push(Item { start, explicit: true, ..Item::default() });
                } else {
                    self.stack.push(new_map(Item { start: vec![token], explicit: true, ..Item::default() }));
                }
                self.on_key_line = true;
            }
            Kind::MapValue => {
                self.on_key_line = true;
                let empty_key = |start: Vec<Token>| Item { start, sep: Some(vec![token]), ..Item::default() };
                let is_flow_key = item.key.as_ref().is_some_and(|key| is_flow_scalar(key.token.kind) || key.token.kind == Kind::FlowCollection);
                match &mut item.sep {
                    None if item.explicit && !includes(&item.start, Kind::Newline) => {
                        let start = take_key_props(&mut item.start);
                        self.stack.push(new_map(empty_key(start)));
                    }
                    None => item.sep = Some(vec![token]),
                    Some(_) if item.explicit && has_value => map.items.push(empty_key(Vec::new())),
                    Some(_) if !item.explicit && next => map.items.push(empty_key(start)),
                    Some(sep) if includes(sep, Kind::MapValue) => {
                        let start = if item.explicit { start } else { Vec::new() };
                        self.stack.push(new_map(empty_key(start)));
                    }
                    Some(sep) if item.explicit && is_flow_key && !includes(sep, Kind::Newline) => {
                        let mut sep = std::mem::take(sep);
                        sep.push(token);
                        item.sep = None;
                        let key = item.key.take();
                        let start = take_key_props(&mut item.start);
                        self.stack.push(new_map(Item { start, key, sep: Some(sep), ..Item::default() }));
                    }
                    Some(sep) => {
                        sep.append(&mut start);
                        sep.push(token);
                    }
                }
            }
            kind if is_flow_scalar(kind) => {
                let scalar = Node::from(token);
                if next {
                    map.items.push(Item { start, key: Some(Box::new(scalar)), sep: Some(Vec::new()), ..Item::default() });
                    self.on_key_line = true;
                } else if item.sep.is_some() {
                    self.stack.push(scalar);
                } else {
                    item.key = Some(Box::new(scalar));
                    item.sep = Some(Vec::new());
                    self.on_key_line = true;
                }
            }
            _ => {
                let same_line = !item.explicit && item.sep.as_ref().is_some_and(|sep| !includes(sep, Kind::Newline));
                let Some(value) = self.start_value() else { return self.close_and_retry() };
                if value.token.kind == Kind::BlockSeq {
                    if same_line {
                        return self.pop_with(Token { kind: Kind::Error, ..token }.into());
                    }
                } else if at_map_indent {
                    self.top().items.push(Item { start, ..Item::default() });
                }
                self.stack.push(value);
            }
        }
    }

    fn block_seq(&mut self) {
        let token = self.token;
        let seq = self.stack.last_mut().expect("the sequence");
        let indent = seq.token.indent;
        let item = seq.items.last_mut().expect("a sequence has items");
        match token.kind {
            Kind::Newline | Kind::Space | Kind::Comment => return self.blank_in_block(),
            Kind::Anchor | Kind::Tag if item.value.is_none() && token.indent > indent => return item.start.push(token),
            Kind::Anchor | Kind::Tag => {}
            Kind::SeqItem if token.indent == indent => {
                if item.value.is_some() || includes(&item.start, Kind::SeqItem) {
                    seq.items.push(Item { start: vec![token], ..Item::default() });
                } else {
                    item.start.push(token);
                }
                return;
            }
            _ => {}
        }
        if token.indent > indent
            && let Some(value) = self.start_value()
        {
            return self.stack.push(value);
        }
        self.close_and_retry();
    }

    fn flow_collection(&mut self) {
        let token = self.token;
        if token.kind == Kind::FlowErrorEnd {
            loop {
                self.pop();
                if self.stack.last().is_none_or(|top| top.token.kind != Kind::FlowCollection) {
                    return;
                }
            }
        }
        let flow = self.stack.last_mut().expect("the collection");
        if flow.end.as_ref().is_some_and(|end| !end.is_empty()) {
            return self.after_flow();
        }
        let item = flow.items.last_mut().filter(|item| item.value.is_none());
        match token.kind {
            Kind::Comma | Kind::ExplicitKey => match flow.items.last_mut() {
                Some(item) if item.sep.is_none() => item.start.push(token),
                _ => flow.items.push(Item { start: vec![token], ..Item::default() }),
            },
            Kind::MapValue => match item {
                None => flow.items.push(Item { sep: Some(vec![token]), ..Item::default() }),
                Some(item) => item.sep.get_or_insert_default().push(token),
            },
            Kind::Space | Kind::Comment | Kind::Newline | Kind::Anchor | Kind::Tag => match item {
                None => flow.items.push(Item { start: vec![token], ..Item::default() }),
                Some(item) => item.sep.as_mut().unwrap_or(&mut item.start).push(token),
            },
            Kind::FlowMapEnd | Kind::FlowSeqEnd => flow.end.get_or_insert_default().push(token),
            kind if is_flow_scalar(kind) => match item {
                Some(item) if item.sep.is_some() => self.stack.push(token.into()),
                Some(item) => {
                    item.key = Some(Box::new(token.into()));
                    item.sep = Some(Vec::new());
                }
                None => flow.items.push(Item { key: Some(Box::new(token.into())), sep: Some(Vec::new()), ..Item::default() }),
            },
            _ => match self.start_value() {
                Some(value) => self.stack.push(value),
                None => self.close_and_retry(),
            },
        }
    }

    /// After the closing bracket.
    fn after_flow(&mut self) {
        let kind = self.token.kind;
        let depth = self.stack.len();
        let flow_indent = self.stack[depth - 1].token.indent;
        let parent = &self.stack[depth - 2];
        let ends_key = (kind == Kind::MapValue && parent.token.indent == flow_indent)
            || (kind == Kind::Newline && parent.items.last().is_some_and(|item| item.sep.is_none()));
        if parent.token.kind == Kind::BlockMap && ends_key {
            self.close_and_retry();
        } else if kind == Kind::MapValue && parent.token.kind != Kind::FlowCollection {
            let mut key = self.stack.pop().expect("the collection");
            fix_flow_items(&mut key, self.source);
            let sep = key.end.as_mut().map(|end| end.split_off(1)).unwrap_or_default();
            self.start_map_with(key, sep);
        } else {
            self.line_end();
        }
    }

    /// The node that this token starts, inside the one being built.
    fn start_value(&mut self) -> Option<Node> {
        let token = self.token;
        let mut key_props = || {
            self.on_key_line = true;
            self.stack.last_mut().and_then(props_of).map(take_key_props).unwrap_or_default()
        };
        Some(match token.kind {
            kind if is_flow_scalar(kind) => token.into(),
            Kind::BlockHeader => Node { token: Token { kind: Kind::BlockScalar, len: 0, ..token }, start: vec![token], ..Node::default() },
            Kind::FlowMapStart | Kind::FlowSeqStart => Node { token: Token { kind: Kind::FlowCollection, ..token }, end: Some(Vec::new()), ..Node::default() },
            Kind::SeqItem => Node::collection(Kind::BlockSeq, token, Item { start: vec![token], ..Item::default() }),
            Kind::ExplicitKey => {
                let mut start = key_props();
                start.push(token);
                Node::collection(Kind::BlockMap, token, Item { start, explicit: true, ..Item::default() })
            }
            Kind::MapValue => {
                let start = key_props();
                Node::collection(Kind::BlockMap, token, Item { start, sep: Some(vec![token]), ..Item::default() })
            }
            _ => return None,
        })
    }

    fn document_end(&mut self) {
        if self.token.kind != Kind::DocMode {
            let token = self.token;
            self.top().end.get_or_insert_default().push(token);
            if token.kind == Kind::Newline {
                self.pop();
            }
        }
    }

    fn line_end(&mut self) {
        let token = self.token;
        match token.kind {
            Kind::Comma | Kind::DocStart | Kind::DocEnd | Kind::FlowSeqEnd | Kind::FlowMapEnd | Kind::MapValue => self.close_and_retry(),
            _ => {
                if token.kind == Kind::Newline {
                    self.on_key_line = false;
                }
                self.top().end.get_or_insert_default().push(token);
                if token.kind == Kind::Newline {
                    self.pop();
                }
            }
        }
    }
}
