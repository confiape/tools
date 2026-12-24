//! First step: splits the text in tokens. Port of the lexer of `yaml` for
//! JavaScript (<https://eemeli.org/yaml/>, ISC licence), see `mod.rs`.

/// Piece of the text, or a mark between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lexeme {
    /// A document starts with the next token.
    Document,
    /// Unexpected end of a flow collection.
    FlowEnd,
    /// The next token is a scalar.
    Scalar,
    /// Bytes from the current position.
    Text(usize),
}

#[derive(Clone, Copy)]
enum State {
    Stream,
    LineStart,
    BlockStart,
    Document,
    Flow,
}

struct Lexer<'a> {
    text: &'a [u8],
    out: Vec<Lexeme>,
    pos: usize,
    block_indent: Option<usize>,
    block_keep: bool,
    /// The indicator `:` can come right after this node, within a flow collection.
    flow_key: bool,
    flow_level: usize,
    indent_next: usize,
    indent: usize,
    /// Known position of the next line break, or the end of the text.
    line_end: Option<usize>,
}

pub fn lex(source: &str) -> Vec<Lexeme> {
    let mut lexer = Lexer {
        text: source.as_bytes(),
        out: Vec::new(),
        pos: 0,
        block_indent: None,
        block_keep: false,
        flow_key: false,
        flow_level: 0,
        indent_next: 0,
        indent: 0,
        line_end: None,
    };
    let mut state = State::Stream;
    while lexer.pos < source.len() {
        state = match state {
            State::Stream => lexer.stream(),
            State::LineStart => lexer.line_start(),
            State::BlockStart => lexer.block_start(),
            State::Document => lexer.document(),
            State::Flow => lexer.flow(),
        };
    }
    lexer.out
}

fn is_empty(byte: Option<u8>) -> bool {
    matches!(byte, None | Some(b' ' | b'\n' | b'\r' | b'\t'))
}

fn is_flow_indicator(byte: Option<u8>) -> bool {
    matches!(byte, Some(b',' | b'[' | b']' | b'{' | b'}'))
}

fn ends_anchor(byte: Option<u8>) -> bool {
    is_empty(byte) || is_flow_indicator(byte)
}

impl Lexer<'_> {
    fn at(&self, index: usize) -> Option<u8> {
        self.text.get(index).copied()
    }

    fn ahead(&self, count: usize) -> Option<u8> {
        self.at(self.pos + count)
    }

    fn find(&self, byte: u8, from: usize) -> Option<usize> {
        let rest = self.text.get(from..)?;
        rest.iter().position(|&b| b == byte).map(|at| from + at)
    }

    /// End of the current line, without its line break.
    fn line(&mut self) -> usize {
        let end = match self.line_end {
            Some(end) if end >= self.pos => end,
            _ => self.find(b'\n', self.pos).unwrap_or(self.text.len()),
        };
        self.line_end = Some(end);
        if end < self.text.len() && end > self.pos && self.text[end - 1] == b'\r' { end - 1 } else { end }
    }

    fn at_line_end(&self) -> bool {
        let mut i = self.pos;
        while matches!(self.at(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        match self.at(i) {
            None | Some(b'#' | b'\n') => true,
            Some(b'\r') => self.at(i + 1) == Some(b'\n'),
            _ => false,
        }
    }

    /// Where the scalar goes on in the line that starts at `offset`.
    fn continue_scalar(&self, offset: usize) -> Option<usize> {
        if self.indent_next > 0 {
            let mut end = offset;
            while self.at(end) == Some(b' ') {
                end += 1;
            }
            if self.at(end) == Some(b'\r') && self.at(end + 1) == Some(b'\n') {
                return Some(end + 1);
            }
            return (self.at(end) == Some(b'\n') || end - offset >= self.indent_next).then_some(end);
        }
        (!self.is_marker(offset)).then_some(offset)
    }

    /// `---` or `...` at the start of a line.
    fn is_marker(&self, offset: usize) -> bool {
        matches!(self.text.get(offset..offset + 3), Some(b"---" | b"...")) && is_empty(self.at(offset + 3))
    }

    fn stream(&mut self) -> State {
        if self.text[self.pos..].starts_with("\u{feff}".as_bytes()) {
            self.push(3);
        }
        let line = self.line();
        if self.pos < line && self.text[self.pos] == b'%' {
            let mut end = line;
            let mut hash = self.find(b'#', self.pos).filter(|&at| at < line);
            while let Some(at) = hash {
                if matches!(self.text[at - 1], b' ' | b'\t') {
                    end = at - 1;
                    break;
                }
                hash = self.find(b'#', at + 1).filter(|&at| at < line);
            }
            while matches!(self.text[end - 1], b' ' | b'\t') {
                end -= 1;
            }
            self.push(end - self.pos);
            self.spaces(true);
            self.push(line - self.pos);
            return State::Stream;
        }
        if self.at_line_end() {
            self.spaces(true);
            self.push(line.saturating_sub(self.pos));
            self.newline();
            return State::Stream;
        }
        self.out.push(Lexeme::Document);
        self.line_start()
    }

    fn line_start(&mut self) -> State {
        if self.is_marker(self.pos) {
            let starts = self.text[self.pos] == b'-';
            self.push(3);
            self.indent = 0;
            self.indent_next = 0;
            return if starts { State::Document } else { State::Stream };
        }
        self.indent = self.spaces(false);
        // The original looks at the second UTF-16 unit.
        let width = match self.ahead(0) {
            Some(0xc0..=0xdf) => 2,
            Some(0xe0..=0xef) => 3,
            _ => 1,
        };
        if self.indent_next > self.indent && !is_empty(self.ahead(width)) {
            self.indent_next = self.indent;
        }
        self.block_start()
    }

    fn block_start(&mut self) -> State {
        if matches!(self.ahead(0), Some(b'-' | b'?' | b':')) && is_empty(self.ahead(1)) {
            let count = self.push(1) + self.spaces(true);
            self.indent_next = self.indent + 1;
            self.indent += count;
            return State::BlockStart;
        }
        State::Document
    }

    fn document(&mut self) -> State {
        self.spaces(true);
        let line = self.line();
        self.indicators();
        let next = if self.pos < line { self.ahead(0) } else { None };
        match next {
            None | Some(b'#') => {
                self.push(line.saturating_sub(self.pos));
                self.newline();
                self.line_start()
            }
            Some(b'{' | b'[') => {
                self.push(1);
                self.flow_key = false;
                self.flow_level = 1;
                State::Flow
            }
            Some(b'}' | b']') => {
                self.push(1);
                State::Document
            }
            Some(b'*') => {
                self.until(ends_anchor);
                State::Document
            }
            Some(b'"' | b'\'') => self.quoted_scalar(),
            Some(b'|' | b'>') => {
                self.block_header();
                self.spaces(true);
                self.push(line.saturating_sub(self.pos));
                self.newline();
                self.block_scalar()
            }
            Some(_) => self.plain_scalar(),
        }
    }

    fn flow(&mut self) -> State {
        let mut indent = None;
        loop {
            let breaks = self.newline();
            let mut spaces = 0;
            if breaks > 0 {
                spaces = self.spaces(false);
                self.indent = spaces;
                indent = Some(spaces);
            }
            spaces += self.spaces(true);
            if breaks + spaces == 0 {
                break;
            }
        }
        let line = self.line();
        let first = if self.pos < line { self.ahead(0) } else { None };
        let unindented = indent.is_some_and(|indent| indent < self.indent_next) && first != Some(b'#');
        if unindented || (indent == Some(0) && self.is_marker(self.pos)) {
            // A closing bracket at the indentation of its start is wrong, but common.
            let closes = indent.is_some_and(|indent| indent + 1 == self.indent_next) && self.flow_level == 1 && matches!(first, Some(b']' | b'}'));
            if !closes {
                self.flow_level = 0;
                self.out.push(Lexeme::FlowEnd);
                return self.line_start();
            }
        }
        while self.pos < line && self.ahead(0) == Some(b',') {
            self.push(1);
            self.spaces(true);
            self.flow_key = false;
        }
        self.indicators();
        let next = if self.pos < line { self.ahead(0) } else { None };
        match next {
            None => State::Flow,
            Some(b'#') => {
                self.push(line - self.pos);
                State::Flow
            }
            Some(b'{' | b'[') => {
                self.push(1);
                self.flow_key = false;
                self.flow_level += 1;
                State::Flow
            }
            Some(b'}' | b']') => {
                self.push(1);
                self.flow_key = true;
                self.flow_level = self.flow_level.saturating_sub(1);
                if self.flow_level > 0 { State::Flow } else { State::Document }
            }
            Some(b'*') => {
                self.until(ends_anchor);
                State::Flow
            }
            Some(b'"' | b'\'') => {
                self.flow_key = true;
                self.quoted_scalar()
            }
            Some(b':') if self.flow_key || is_empty(self.ahead(1)) || self.ahead(1) == Some(b',') => {
                self.flow_key = false;
                self.push(1);
                self.spaces(true);
                State::Flow
            }
            Some(_) => {
                self.flow_key = false;
                self.plain_scalar()
            }
        }
    }

    fn after_scalar(&self) -> State {
        if self.flow_level > 0 { State::Flow } else { State::Document }
    }

    fn quoted_scalar(&mut self) -> State {
        let quote = self.text[self.pos];
        let mut end = self.find(quote, self.pos + 1);
        if quote == b'\'' {
            while let Some(at) = end
                && self.at(at + 1) == Some(b'\'')
            {
                end = self.find(quote, at + 2);
            }
        } else {
            while let Some(at) = end
                && self.text[..at].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1
            {
                end = self.find(quote, at + 1);
            }
        }
        // Ends before a line with less indentation than it needs, which is an error.
        if let Some(close) = end {
            let mut from = self.pos;
            while let Some(at) = self.find(b'\n', from).filter(|&at| at < close) {
                match self.continue_scalar(at + 1) {
                    Some(next) => from = next,
                    None => {
                        end = Some(at - if self.text[at - 1] == b'\r' { 2 } else { 1 });
                        break;
                    }
                }
            }
        }
        let end = end.map_or(self.text.len(), |end| end + 1);
        self.push_to(end, false);
        self.after_scalar()
    }

    fn block_header(&mut self) {
        self.block_indent = None;
        self.block_keep = false;
        for i in self.pos + 1.. {
            match self.at(i) {
                Some(b'+') => self.block_keep = true,
                Some(digit @ b'1'..=b'9') => self.block_indent = Some(usize::from(digit - b'1')),
                Some(b'-') => {}
                _ => break,
            }
        }
        self.until(|byte| is_empty(byte) || byte == Some(b'#'));
    }

    fn block_scalar(&mut self) -> State {
        // Just after the last line break of the content.
        let mut end = self.pos;
        let mut indent = 0;
        for i in self.pos.. {
            match self.at(i) {
                Some(b' ') => indent += 1,
                Some(b'\n') => {
                    end = i + 1;
                    indent = 0;
                }
                Some(b'\r') if self.at(i + 1) == Some(b'\n') => {}
                _ => break,
            }
        }
        if indent >= self.indent_next {
            self.indent_next = match self.block_indent {
                None => indent,
                Some(explicit) => explicit + if self.indent_next == 0 { 1 } else { self.indent_next },
            };
            while let Some(from) = self.continue_scalar(end) {
                match self.find(b'\n', from) {
                    Some(at) => end = at + 1,
                    None => {
                        end = self.text.len() + 1;
                        break;
                    }
                }
            }
        }
        // Tabs with too little indentation are part of it, so the error is found later.
        let mut i = end;
        while self.at(i) == Some(b' ') {
            i += 1;
        }
        if self.at(i) == Some(b'\t') {
            while matches!(self.at(i), Some(b'\t' | b' ' | b'\r' | b'\n')) {
                i += 1;
            }
            end = i;
        } else if !self.block_keep {
            // Trailing empty lines, except the ones with more spaces than the content.
            while end >= self.pos + 2 {
                let mut i = end as isize - 2;
                let get = |i: isize| if i < 0 { None } else { self.at(i as usize) };
                if get(i) == Some(b'\r') {
                    i -= 1;
                }
                let last = i;
                while get(i) == Some(b' ') {
                    i -= 1;
                }
                if get(i) == Some(b'\n') && i >= self.pos as isize && i + 1 + indent as isize > last {
                    end = i as usize + 1;
                } else {
                    break;
                }
            }
        }
        self.out.push(Lexeme::Scalar);
        self.push_to(end, true);
        if self.pos >= self.text.len() { State::LineStart } else { self.line_start() }
    }

    fn plain_scalar(&mut self) -> State {
        let in_flow = self.flow_level > 0;
        let mut end = self.pos;
        let mut i = self.pos;
        while let Some(byte) = self.at(i) {
            if byte == b':' {
                let next = self.at(i + 1);
                if is_empty(next) || (in_flow && is_flow_indicator(next)) {
                    break;
                }
                end = i + 1;
            } else if is_empty(Some(byte)) {
                let mut byte = byte;
                let mut next = self.at(i + 1);
                if byte == b'\r' {
                    if next == Some(b'\n') {
                        i += 1;
                        byte = b'\n';
                        next = self.at(i + 1);
                    } else {
                        end = i + 1;
                    }
                }
                if next == Some(b'#') || (in_flow && is_flow_indicator(next)) {
                    break;
                }
                if byte == b'\n' {
                    let Some(from) = self.continue_scalar(i + 1) else { break };
                    // Goes on, but still takes " #" into account.
                    i = i.max(from.saturating_sub(2));
                }
            } else {
                if in_flow && is_flow_indicator(Some(byte)) {
                    break;
                }
                end = i + 1;
            }
            i += 1;
        }
        self.out.push(Lexeme::Scalar);
        self.push_to(end, true);
        self.after_scalar()
    }

    // Output.

    fn push(&mut self, count: usize) -> usize {
        if count > 0 {
            self.out.push(Lexeme::Text(count));
            self.pos += count;
        }
        count
    }

    fn push_to(&mut self, end: usize, allow_empty: bool) {
        let end = end.min(self.text.len());
        if end > self.pos {
            self.push(end - self.pos);
        } else if allow_empty {
            self.out.push(Lexeme::Text(0));
        }
    }

    fn indicators(&mut self) {
        loop {
            match self.ahead(0) {
                Some(b'!') => self.tag(),
                Some(b'&') => self.until(ends_anchor),
                Some(b'-' | b'?' | b':') => {
                    let in_flow = self.flow_level > 0;
                    let next = self.ahead(1);
                    if !is_empty(next) && !(in_flow && is_flow_indicator(next)) {
                        return;
                    }
                    if in_flow {
                        self.flow_key = false;
                    } else {
                        self.indent_next = self.indent + 1;
                    }
                    self.push(1);
                }
                _ => return,
            }
            self.spaces(true);
        }
    }

    fn tag(&mut self) {
        let mut i = self.pos + 1;
        if self.at(i) == Some(b'<') {
            while !is_empty(self.at(i)) && self.at(i) != Some(b'>') {
                i += 1;
            }
            i += usize::from(self.at(i) == Some(b'>'));
            return self.push_to(i, false);
        }
        while let Some(byte) = self.at(i) {
            let is_hex = |at: usize| self.at(at).is_some_and(|b| b.is_ascii_hexdigit());
            if byte.is_ascii_alphanumeric() || b"-#;/?:@&=+$_.!~*'()".contains(&byte) {
                i += 1;
            } else if byte == b'%' && is_hex(i + 1) && is_hex(i + 2) {
                i += 3;
            } else {
                break;
            }
        }
        self.push_to(i, false);
    }

    fn newline(&mut self) -> usize {
        match (self.ahead(0), self.ahead(1)) {
            (Some(b'\n'), _) => self.push(1),
            (Some(b'\r'), Some(b'\n')) => self.push(2),
            _ => 0,
        }
    }

    fn spaces(&mut self, tabs: bool) -> usize {
        let is_space = |b: &&u8| **b == b' ' || (tabs && **b == b'\t');
        let count = self.text[self.pos..].iter().take_while(is_space).count();
        self.push(count)
    }

    fn until(&mut self, stop: fn(Option<u8>) -> bool) {
        let mut i = self.pos;
        while !stop(self.at(i)) {
            i += 1;
        }
        self.push_to(i, false);
    }
}
