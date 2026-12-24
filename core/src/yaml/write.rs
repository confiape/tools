//! Writes the documents. Port of the stringifier of `yaml` for JavaScript,
//! without its folding of long lines, see `mod.rs`.

use std::sync::LazyLock;

use regex::Regex;

use super::{CORE, Content, Directives, Document, Node, Pair, Style, Value, scalar};
use crate::json::quote;

#[derive(Clone)]
struct Context<'a> {
    directives: &'a Directives,
    step: usize,
    indent: usize,
    implicit_key: bool,
    in_flow: bool,
    all_null: bool,
    force_block_indent: bool,
}

/// What a value tells to the node that contains it.
#[derive(Default)]
struct Done {
    /// It already wrote its own comment.
    comment: bool,
    /// It ends with line breaks that are part of it.
    keep: bool,
}

pub fn document(document: &Document, step: usize) -> String {
    let Document { content, directives, .. } = document;
    let mut lines: Vec<String> = Vec::new();
    let mut names = Vec::new();
    if directives.explicit {
        names.push(format!("%YAML {}", if directives.version_1_1 { "1.1" } else { "1.2" }));
    }
    for (handle, prefix) in &directives.tags {
        if (handle != "!!" || prefix != CORE) && uses_tag(content, prefix) {
            names.push(format!("%TAG {handle} {prefix}"));
        }
    }
    let has_start = !names.is_empty() || directives.start;
    if !names.is_empty() {
        lines.push(names.join("\n"));
    }
    if has_start {
        lines.push("---".into());
    }
    if !document.comment_before.is_empty() {
        if lines.len() != 1 {
            lines.insert(0, String::new());
        }
        lines.insert(0, indented(&hashes(&document.comment_before), 0));
    }
    if content.space_before && has_start {
        lines.push(String::new());
    }
    if !content.comment_before.is_empty() {
        lines.push(indented(&hashes(&content.comment_before), 0));
    }
    let context = Context {
        directives,
        step,
        indent: 0,
        implicit_key: false,
        in_flow: false,
        all_null: false,
        force_block_indent: !document.comment.is_empty(),
    };
    let mut done = Done::default();
    let mut body = node(content, &context, &mut done);
    let has_comment = !content.comment.is_empty() && !done.comment;
    if has_comment {
        body += &line_comment(&body, 0, &content.comment);
    }
    let keep = done.keep && content.comment.is_empty();
    match lines.last_mut() {
        Some(last) if last == "---" && body.starts_with(['|', '>']) => *last = format!("--- {body}"),
        _ => lines.push(body),
    }
    let comment = &document.comment;
    if directives.end {
        let comment = hashes(comment);
        if comment.contains('\n') {
            lines.push("...".into());
            lines.push(indented(&comment, 0));
        } else {
            lines.push(if comment.is_empty() { "...".into() } else { format!("... {comment}") });
        }
    } else {
        let comment = if keep { comment.trim_start_matches('\n') } else { comment };
        if !comment.is_empty() {
            if (!keep || has_comment) && lines.last().is_some_and(|last| !last.is_empty()) {
                lines.push(String::new());
            }
            lines.push(indented(&hashes(comment), 0));
        }
    }
    lines.join("\n") + "\n"
}

fn uses_tag(node: &Node, prefix: &str) -> bool {
    let inside = match &node.content {
        Content::Seq(items) => items.iter().any(|item| uses_tag(item, prefix)),
        Content::Map(pairs) => pairs.iter().any(|pair| uses_tag(&pair.key, prefix) || pair.value.as_ref().is_some_and(|value| uses_tag(value, prefix))),
        _ => false,
    };
    inside || (!node.tag.is_empty() && node.tag.starts_with(prefix))
}

// Comments.

/// Puts `#` before each line that is not empty.
fn hashes(comment: &str) -> String {
    let line = |line: &str| match line {
        "" | "\r" => line.to_owned(),
        " " => "#".into(),
        " \r" => "#\r".into(),
        line => format!("#{line}"),
    };
    comment.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

fn indented(comment: &str, indent: usize) -> String {
    if !comment.is_empty() && comment.bytes().all(|b| b == b'\n') {
        return comment[1..].to_owned();
    }
    let line = |line: &str| if line.trim_end_matches('\r').bytes().all(|b| b == b' ') { line.to_owned() } else { " ".repeat(indent) + line };
    comment.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// Comment at the end of `text`.
fn line_comment(text: &str, indent: usize, comment: &str) -> String {
    let comment = hashes(comment);
    if text.ends_with('\n') {
        indented(&comment, indent)
    } else if comment.contains('\n') {
        format!("\n{}", indented(&comment, indent))
    } else {
        format!("{}{comment}", if text.ends_with(' ') { "" } else { " " })
    }
}

fn comment_before(lines: &mut Vec<String>, node: &Node, indent: usize, keep: bool) {
    let comment = if keep { node.comment_before.trim_start_matches('\n') } else { &node.comment_before };
    if !comment.is_empty() {
        lines.push(indented(&hashes(comment), indent).trim_start().to_owned());
    }
}

// Nodes.

fn tag_text(directives: &Directives, tag: &str) -> String {
    for (handle, prefix) in &directives.tags {
        if let Some(rest) = tag.strip_prefix(&**prefix) {
            let mut out = handle.clone();
            for c in rest.chars() {
                match c {
                    '!' | ',' | '[' | ']' | '{' | '}' => out.push_str(&format!("%{:02X}", c as u32)),
                    c => out.push(c),
                }
            }
            return out;
        }
    }
    if tag.starts_with('!') { tag.to_owned() } else { format!("!<{tag}>") }
}

fn node(node: &Node, context: &Context, done: &mut Done) -> String {
    let mut props = Vec::new();
    if !node.anchor.is_empty() {
        props.push(format!("&{}", node.anchor));
    }
    if !node.tag.is_empty() {
        props.push(tag_text(context.directives, &node.tag));
    }
    let props = props.join(" ");
    let (text, is_scalar) = match &node.content {
        Content::Empty => ("null".into(), true),
        // The space separates it from the «:» of a key.
        Content::Alias(name) => return format!("*{name}{}", if context.implicit_key { " " } else { "" }),
        Content::Scalar { value, source, style } => {
            let text = match value {
                Value::Text(text) | Value::Other(text) => string(text, *style, &node.comment, context, done),
                Value::Null if !matches!(scalar::plain(source, false), Value::Null) => "null".into(),
                Value::Bool(value) if source.is_empty() => value.to_string(),
                Value::Int(digits) if source.is_empty() => digits.clone(),
                // As the user wrote it.
                _ => source.clone(),
            };
            (text, true)
        }
        Content::Seq(items) => {
            let lines = Lines { prefix: "- ", brackets: ["[", "]"], extra: 2, comment: &node.comment };
            let items = items.iter().map(Entry::Node).collect();
            (collection(items, node.flow, lines, context, done), false)
        }
        Content::Map(pairs) => {
            let lines = Lines { prefix: "", brackets: ["{", "}"], extra: 0, comment: &node.comment };
            let all_null = context.all_null || pairs.iter().all(|pair| pair.value.is_none());
            let items = pairs.iter().map(Entry::Pair).collect();
            (collection(items, node.flow, lines, &Context { all_null, ..context.clone() }, done), false)
        }
    };
    if props.is_empty() {
        text
    } else if is_scalar || text.starts_with(['{', '[']) {
        format!("{props} {text}")
    } else {
        format!("{props}\n{}{text}", " ".repeat(context.indent))
    }
}

#[derive(Clone, Copy)]
enum Entry<'a> {
    Node(&'a Node),
    Pair(&'a Pair),
}

impl Entry<'_> {
    fn write(self, context: &Context, done: &mut Done) -> String {
        match self {
            Self::Node(item) => node(item, context, done),
            Self::Pair(item) => pair(item, context, done),
        }
    }

    fn first(&self) -> &Node {
        match self {
            Self::Node(item) => item,
            Self::Pair(item) => &item.key,
        }
    }
}

struct Lines<'a> {
    prefix: &'a str,
    brackets: [&'a str; 2],
    /// Indentation of the items, after the one of the collection.
    extra: usize,
    comment: &'a str,
}

fn collection(items: Vec<Entry>, flow: bool, style: Lines, context: &Context, done: &mut Done) -> String {
    if context.in_flow || flow {
        return flow_collection(&items, &style, context);
    }
    let indent = context.indent + style.extra;
    let inner = Context { indent, ..context.clone() };
    let mut keep = false;
    let mut lines: Vec<String> = Vec::new();
    for item in &items {
        let first = item.first();
        if !keep && first.space_before {
            lines.push(String::new());
        }
        comment_before(&mut lines, first, context.indent, keep);
        let mut inside = Done::default();
        let mut text = item.write(&inner, &mut inside);
        keep = inside.keep;
        if let Entry::Node(node) = item
            && !node.comment.is_empty()
            && !inside.comment
        {
            text += &line_comment(&text, indent, &node.comment);
            keep = false;
        }
        lines.push(format!("{}{text}", style.prefix));
    }
    let mut out = if lines.is_empty() { style.brackets.concat() } else { String::new() };
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
            if !line.is_empty() {
                out.push_str(&" ".repeat(context.indent));
            }
        }
        out.push_str(line);
    }
    if !style.comment.is_empty() {
        out.push('\n');
        out.push_str(&indented(&hashes(style.comment), context.indent));
        done.comment = true;
    } else if keep {
        done.keep = true;
    }
    out
}

fn flow_collection(items: &[Entry], style: &Lines, context: &Context) -> String {
    let indent = context.indent + style.extra + context.step;
    let inner = Context { indent, in_flow: true, ..context.clone() };
    let mut needs_lines = false;
    let mut known = 0;
    let mut lines: Vec<String> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let first = item.first();
        if first.space_before {
            lines.push(String::new());
        }
        comment_before(&mut lines, first, context.indent, false);
        let comment = match item {
            Entry::Node(node) => &node.comment,
            Entry::Pair(Pair { key, value }) => {
                needs_lines |= !key.comment.is_empty() || value.as_ref().is_some_and(|value| !value.comment_before.is_empty());
                value.as_ref().map_or(&key.comment, |value| &value.comment)
            }
        };
        needs_lines |= !comment.is_empty();
        let mut inside = Done::default();
        let mut text = item.write(&inner, &mut inside);
        needs_lines |= lines.len() > known || text.contains('\n');
        if i + 1 < items.len() {
            text.push(',');
        }
        if !comment.is_empty() && !inside.comment {
            text += &line_comment(&text, indent, comment);
        }
        lines.push(text);
        known = lines.len();
    }
    let [start, end] = style.brackets;
    if lines.is_empty() {
        return style.brackets.concat();
    }
    if !needs_lines {
        return format!("{start} {} {end}", lines.join(" "));
    }
    let mut out = start.to_owned();
    for line in &lines {
        out.push('\n');
        if !line.is_empty() {
            out.push_str(&" ".repeat(context.step + context.indent));
            out.push_str(line);
        }
    }
    format!("{out}\n{}{end}", " ".repeat(context.indent))
}

fn pair(item: &Pair, outer: &Context, done: &mut Done) -> String {
    let Pair { key, value } = item;
    let value = value.as_ref();
    let is_block = |style: &Style| matches!(style, Style::Literal | Style::Folded);
    let has_comment = !key.comment.is_empty();
    let mut explicit = (has_comment && value.is_none() && !outer.in_flow)
        || match &key.content {
            Content::Seq(_) | Content::Map(_) => true,
            Content::Scalar { style, .. } => is_block(style),
            _ => false,
        };
    let context = Context { all_null: false, implicit_key: !explicit && !outer.all_null, indent: outer.indent + outer.step, ..outer.clone() };
    let mut inside = Done::default();
    let mut text = node(key, &context, &mut inside);
    if !explicit && !context.in_flow && text.encode_utf16().count() > 1024 {
        explicit = true;
    }
    if context.in_flow {
        if outer.all_null || value.is_none() {
            done.comment |= inside.comment;
            return if text.is_empty() {
                "?".into()
            } else if explicit {
                format!("? {text}")
            } else {
                text
            };
        }
    } else if outer.all_null || (value.is_none() && explicit) {
        text.insert_str(0, "? ");
        if has_comment && !inside.comment {
            text += &line_comment(&text, context.indent, &key.comment);
        } else if inside.keep {
            done.keep = true;
        }
        return text;
    }
    let has_comment = has_comment && !inside.comment;
    if explicit {
        if has_comment {
            text += &line_comment(&text, context.indent, &key.comment);
        }
        text = format!("? {text}\n{}:", " ".repeat(outer.indent));
    } else {
        text.push(':');
        if has_comment {
            text += &line_comment(&text, context.indent, &key.comment);
        }
    }

    let empty = Node::default();
    let written = value.unwrap_or(&empty);
    let context = Context { implicit_key: false, ..context };
    let mut inside = Done::default();
    let body = node(written, &context, &mut inside);
    let line = format!("\n{}", " ".repeat(context.indent));
    let mut space = " ".to_owned();
    if has_comment || written.space_before || !written.comment_before.is_empty() {
        space = if written.space_before { "\n".into() } else { String::new() };
        if !written.comment_before.is_empty() {
            space.push('\n');
            space.push_str(&indented(&hashes(&written.comment_before), context.indent));
        }
        if !body.is_empty() || context.in_flow {
            space.push_str(&line);
        } else if space == "\n" && !written.comment.is_empty() {
            space = "\n\n".into();
        }
    } else if !explicit && matches!(written.content, Content::Seq(_) | Content::Map(_)) {
        let is_empty = written.items().is_some_and(Vec::is_empty) || written.pairs().is_some_and(Vec::is_empty);
        let flow = context.in_flow || written.flow || is_empty;
        let first_line = body.lines().next().unwrap_or_default();
        let has_lines = body.contains('\n');
        if has_lines || !flow {
            // The anchor and tag stay in the line of the key.
            let props = first_line.split(' ').take(2).take_while(|part| part.starts_with(['&', '!'])).collect::<Vec<_>>().join(" ");
            if !(has_lines && !props.is_empty() && props == first_line) {
                space.clone_from(&line);
            }
        }
    } else if body.is_empty() || body.starts_with('\n') {
        space.clear();
    }
    text.push_str(&space);
    text.push_str(&body);
    if context.in_flow {
        done.comment |= inside.comment;
    } else if !written.comment.is_empty() && !inside.comment {
        text += &line_comment(&text, context.indent, &written.comment);
    } else if inside.keep {
        done.keep = true;
    }
    text
}

// Text.

/// Unquoted, these are text in YAML 1.2 but booleans, numbers or dates for
/// YAML 1.1 parsers such as PyYAML.
pub fn is_ambiguous(text: &str) -> bool {
    static AMBIGUOUS: LazyLock<Regex> = LazyLock::new(|| {
        let numbers = r"[-+]?0b[01_]+|[-+]?0[0-7_]+|[-+]?[0-9][0-9_]*(?:\.[0-9_]*)?|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+(?:\.[0-9]*)?";
        let dates = r"[0-9]{4}-[0-9][0-9]?-[0-9][0-9]?(?:[Tt\s].*)?";
        Regex::new(&format!(r"^(?i:y|n|yes|no|on|off|{numbers}|{dates}|=|<<)$")).unwrap()
    });
    AMBIGUOUS.is_match(text)
}

fn string(text: &str, style: Style, comment: &str, context: &Context, done: &mut Done) -> String {
    let has_control = text.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'..='\u{9f}'));
    match if has_control { Style::DoubleQuoted } else { style } {
        Style::DoubleQuoted => double_quoted(text, context),
        Style::SingleQuoted => single_quoted(text, context),
        Style::Literal | Style::Folded if context.implicit_key || context.in_flow => quoted(text, context),
        Style::Literal | Style::Folded => block(text, style, comment, context, done),
        Style::Plain | Style::Any => plain(text, style, comment, context, done),
    }
}

fn has_document_marker(text: &str) -> bool {
    text.split('\n').any(|line| line.starts_with('%') || line.starts_with("---") || line.starts_with("..."))
}

/// Indentation of the lines that follow the first one.
fn text_indent(text: &str, context: &Context) -> String {
    " ".repeat(if context.indent == 0 && has_document_marker(text) { 2 } else { context.indent })
}

fn double_quoted(text: &str, context: &Context) -> String {
    let json = quote(text);
    let indent = text_indent(text, context);
    let length = json.encode_utf16().count();
    let bytes = json.as_bytes();
    let at = |i: usize| bytes.get(i).copied();
    let mut out = String::with_capacity(json.len());
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b' ' && at(i + 1) == Some(b'\\') && at(i + 2) == Some(b'n') {
            out.push_str(&json[start..i]);
            out.push_str("\\ ");
            i += 1;
            start = i;
        }
        if bytes[i] != b'\\' {
            i += 1;
            continue;
        }
        match at(i + 1) {
            Some(b'u') => {
                out.push_str(&json[start..i]);
                let code = &json[i + 2..i + 6];
                out.push_str(&match code {
                    "0000" => "\\0".into(),
                    "0007" => "\\a".into(),
                    "000b" => "\\v".into(),
                    "001b" => "\\e".into(),
                    _ => format!("\\x{}", &code[2..]),
                });
                i += 6;
                start = i;
            }
            Some(b'n') if !context.implicit_key && at(i + 2) != Some(b'"') && length >= 40 => {
                // Joining the lines takes the first line break away.
                out.push_str(&json[start..i]);
                out.push_str("\n\n");
                while at(i + 2) == Some(b'\\') && at(i + 3) == Some(b'n') && at(i + 4) != Some(b'"') {
                    out.push('\n');
                    i += 2;
                }
                out.push_str(&indent);
                if at(i + 2) == Some(b' ') {
                    out.push('\\');
                }
                i += 2;
                start = i;
            }
            _ => i += 2,
        }
    }
    out.push_str(&json[start..]);
    out
}

/// Adds the indentation after each group of line breaks, repeating them `more` times.
fn indent_lines(text: &str, more: usize, indent: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\n') {
        let end = at + rest[at..].bytes().take_while(|&b| b == b'\n').count();
        out.push_str(&rest[..end]);
        out.push_str(&"\n".repeat(more));
        out.push_str(indent);
        rest = &rest[end..];
    }
    out + rest
}

fn single_quoted(text: &str, context: &Context) -> String {
    let spaces_at_break = [" \n", "\t\n", "\n ", "\n\t"].iter().any(|pattern| text.contains(pattern));
    if (context.implicit_key && text.contains('\n')) || spaces_at_break {
        return double_quoted(text, context);
    }
    format!("'{}'", indent_lines(&text.replace('\'', "''"), 1, &text_indent(text, context)))
}

fn quoted(text: &str, context: &Context) -> String {
    if text.contains('"') && !text.contains('\'') { single_quoted(text, context) } else { double_quoted(text, context) }
}

fn plain(text: &str, style: Style, comment: &str, context: &Context, done: &mut Done) -> String {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r##"^[\n\t ,\[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$"##).unwrap()
    });
    let lines = text.contains('\n');
    let quotes = context.implicit_key || context.in_flow;
    if (context.implicit_key && lines) || (context.in_flow && text.contains(['[', ']', '{', '}', ','])) {
        return quoted(text, context);
    }
    if UNSAFE.is_match(text) {
        return if quotes || !lines { quoted(text, context) } else { block(text, style, comment, context, done) };
    }
    if !quotes && style != Style::Plain && lines {
        return block(text, style, comment, context, done);
    }
    if has_document_marker(text) {
        if context.indent == 0 {
            return block(text, style, comment, &Context { force_block_indent: true, ..context.clone() }, done);
        }
        if context.implicit_key && context.indent == context.step {
            return quoted(text, context);
        }
    }
    let out = indent_lines(text, 1, &" ".repeat(context.indent));
    if !matches!(scalar::plain(&out, context.directives.version_1_1), Value::Text(_)) {
        return quoted(text, context);
    }
    out
}

fn block(text: &str, style: Style, comment: &str, context: &Context, done: &mut Done) -> String {
    let last_line = text.rsplit('\n').next().unwrap_or_default();
    if text.contains('\n') && !last_line.is_empty() && last_line.bytes().all(|b| matches!(b, b' ' | b'\t')) {
        return quoted(text, context);
    }
    let needs_indent = context.indent == 0 && (context.force_block_indent || has_document_marker(text));
    let indent = " ".repeat(if needs_indent { 2 } else { context.indent });
    let mark = if style == Style::Folded { '>' } else { '|' };
    if text.is_empty() {
        return format!("{mark}\n");
    }
    let body = text.trim_end_matches(['\n', '\t', ' ']);
    let mut end = &text[body.len()..];
    let chomp = match end.find('\n') {
        None => "-",
        Some(at) if body.is_empty() || at + 1 != end.len() => {
            done.keep = true;
            "+"
        }
        Some(_) => "",
    };
    end = end.strip_suffix('\n').unwrap_or(end);
    // Line breaks at the very end have no indentation after them.
    let inner = end.trim_end_matches('\n');
    let end = indent_lines(inner, 0, &indent) + &end[inner.len()..];
    let spaces = &body[..body.len() - body.trim_start_matches([' ', '\n']).len()];
    let start = &body[..spaces.rfind('\n').map_or(0, |at| at + 1)];
    let body = &body[start.len()..];
    let mut header = format!("{}{chomp}", if spaces.contains(' ') { if indent.is_empty() { "1" } else { "2" } } else { "" });
    if !comment.is_empty() {
        let mut one_line = String::new();
        for (i, part) in comment.split(['\r', '\n']).filter(|part| !part.is_empty()).enumerate() {
            one_line.push_str(if i > 0 { " " } else { "" });
            one_line.push_str(part);
        }
        header.push(' ');
        header.push_str(&hashes(&one_line));
        done.comment = true;
    }
    let start = indent_lines(start, 0, &indent);
    let body = if style == Style::Folded { indent_lines(&folded(body), 0, &indent) } else { indent_lines(body, 0, &indent) };
    format!("{mark}{header}\n{indent}{start}{body}{end}")
}

/// Repeats the line breaks that joining the lines takes away, except next to
/// lines with more indentation, which are not joined.
fn folded(text: &str) -> String {
    let is_indented = |line: &str| line.starts_with([' ', '\t']);
    let mut out = String::new();
    let mut lines = text.split('\n').peekable();
    let mut previous_indented = false;
    let mut breaks = 0;
    while let Some(line) = lines.next() {
        if line.is_empty() && lines.peek().is_some() {
            breaks += 1;
            continue;
        }
        if !out.is_empty() || breaks > 0 {
            let extra = usize::from(!previous_indented && !is_indented(line));
            out.push_str(&"\n".repeat(breaks + extra));
        }
        out.push_str(line);
        previous_indented = is_indented(line);
        breaks = 1;
    }
    out
}
