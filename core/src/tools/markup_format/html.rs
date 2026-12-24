//! HTML indenter that keeps what the browser shows.
//!
//! It never repairs or reorders anything, and only changes white space where it
//! does not count: next to block tags, and inside runs that already have some.
//! Between inline tags and text it neither adds nor removes a space.

use crate::{Error, Result};

const VOID: &str = "area base br col embed hr img input link meta param source track wbr";
/// Their content is copied without looking at it.
const RAW: &str = "pre textarea script style title";
const BLOCK: &str = "html head body title address article aside blockquote center dd details dialog dir div dl dt fieldset figcaption figure footer form frameset h1 h2 h3 h4 h5 h6 header hgroup hr legend li main menu nav noframes ol optgroup option p pre search section summary table caption colgroup col tbody td tfoot th thead tr ul";
/// Nothing on screen, so blanks next to them are as harmless as those of their neighbors.
const HIDDEN: &str = "script style link meta base template";

fn is_in(list: &str, name: &str) -> bool {
    !name.is_empty() && list.split(' ').any(|word| word == name)
}

/// Tags whose end may be omitted, with the ones that close them.
fn closed_by(name: &str) -> &'static str {
    match name {
        "li" => "li",
        "dt" | "dd" => "dt dd",
        "option" => "option optgroup",
        "optgroup" => "optgroup",
        "tr" => "tr tbody tfoot",
        "td" | "th" => "td th tr tbody tfoot",
        "thead" | "tbody" => "tbody tfoot",
        "head" => "body",
        "p" => {
            "address article aside blockquote center details dialog dir div dl fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr main menu nav ol p pre search section table ul"
        }
        _ => "",
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Open,
    Close,
    Block,
    Hidden,
    Inline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    None,
    Space,
    Line,
}

/// A piece that is written as is, and the blank that the source had before it.
struct Atom {
    text: String,
    kind: Kind,
    /// Tag name, for open and close tags.
    name: String,
    gap: Gap,
}

impl Atom {
    fn is_block(&self) -> bool {
        matches!(self.kind, Kind::Open | Kind::Close | Kind::Block)
    }
}

/// Position after `close`, which is looked for from `from`.
fn end_of(source: &str, pos: usize, close: &str, from: usize, what: &str) -> Result<usize> {
    match source.get(from..).and_then(|rest| rest.find(close)) {
        Some(at) => Ok(from + at + close.len()),
        None => Err(Error::at(format!("{what} sin cerrar: falta «{close}»"), source, pos)),
    }
}

fn read_atoms(source: &str) -> Result<Vec<Atom>> {
    let bytes = source.as_bytes();
    let mut atoms = Vec::new();
    let mut pos = 0;
    let mut gap = Gap::None;
    while pos < bytes.len() {
        let start = pos;
        if is_space(bytes[pos]) {
            while pos < bytes.len() && is_space(bytes[pos]) {
                pos += 1;
            }
            gap = if source[start..pos].contains(['\n', '\r']) { Gap::Line } else { Gap::Space };
            continue;
        }
        let rest = &bytes[pos..];
        let letter = |at: usize| rest.get(at).is_some_and(u8::is_ascii_alphabetic);
        let (kind, text, name);
        if rest.starts_with(b"<!--") {
            pos = end_of(source, pos, "-->", pos + 4, "comentario")?;
            (kind, text, name) = (Kind::Hidden, source[start..pos].to_owned(), String::new());
        } else if rest.starts_with(b"<![CDATA[") {
            pos = end_of(source, pos, "]]>", pos, "CDATA")?;
            (kind, text, name) = (Kind::Inline, source[start..pos].to_owned(), String::new());
        } else if rest.starts_with(b"<!") || rest.starts_with(b"<?") {
            pos = end_of(source, pos, ">", pos, "declaración")?;
            (kind, text, name) = (Kind::Block, source[start..pos].to_owned(), String::new());
        } else if rest.starts_with(b"</") && letter(2) {
            pos = end_of(source, pos, ">", pos, "etiqueta")?;
            let inside = source[start..pos - 1].trim_end_matches(crate::js::is_space);
            text = format!("{inside}>");
            let end = inside[2..].find(|c| c == '/' || crate::js::is_space(c)).unwrap_or(inside.len() - 2);
            name = inside[2..2 + end].to_lowercase();
            kind = if is_in(BLOCK, &name) {
                Kind::Close
            } else if is_in(HIDDEN, &name) {
                Kind::Hidden
            } else {
                Kind::Inline
            };
        } else if rest[0] == b'<' && letter(1) {
            let tag = read_tag(source, pos)?;
            pos = tag.end;
            let mut whole = tag.text;
            let is_raw = is_in(RAW, &tag.name) && !tag.empty;
            if is_raw {
                let Some(end) = end_of_raw(source, pos, &tag.name) else {
                    return Err(Error::at(format!("<{}> no se cierra", tag.name), source, start));
                };
                whole.push_str(&source[pos..end]);
                pos = end;
            }
            kind = if is_in(HIDDEN, &tag.name) {
                Kind::Hidden
            } else if !is_in(BLOCK, &tag.name) {
                Kind::Inline
            } else if is_raw || tag.empty {
                Kind::Block
            } else {
                Kind::Open
            };
            (text, name) = (whole, tag.name);
        } else {
            // Text up to the next blank or tag. A "<" that starts no tag is text.
            let starts_tag = |at: usize| bytes[at] == b'<' && bytes.get(at + 1).is_some_and(|next| next.is_ascii_alphabetic() || b"!?/".contains(next));
            pos += 1;
            while pos < bytes.len() && !is_space(bytes[pos]) && !starts_tag(pos) {
                pos += 1;
            }
            (kind, text, name) = (Kind::Inline, source[start..pos].to_owned(), String::new());
        }
        atoms.push(Atom { text, kind, name, gap });
        gap = Gap::None;
    }
    Ok(atoms)
}

/// End of the closing tag of `name`, looked for from `from`.
fn end_of_raw(source: &str, from: usize, name: &str) -> Option<usize> {
    let mut at = from;
    loop {
        at += source[at..].find("</")? + 2;
        let after = at + name.len();
        let matches = source.get(at..after).is_some_and(|found| found.eq_ignore_ascii_case(name));
        if matches && source[after..].starts_with(|c| c == '/' || c == '>' || crate::js::is_space(c)) {
            return Some(after + source[after..].find('>')? + 1);
        }
    }
}

struct Tag {
    name: String,
    text: String,
    end: usize,
    empty: bool,
}

/// Reads a start tag as a browser does, leaving one space between attributes.
fn read_tag(source: &str, start: usize) -> Result<Tag> {
    let bytes = source.as_bytes();
    let length = source[start..].find(|c| c == '/' || c == '>' || crate::js::is_space(c)).unwrap_or(source.len() - start);
    let mut text = source[start..start + length].to_owned();
    let name = text[1..].to_lowercase();
    let mut pos = start + length;
    let skip = |pos: &mut usize| {
        while bytes.get(*pos).is_some_and(|&byte| is_space(byte)) {
            *pos += 1;
        }
    };
    loop {
        skip(&mut pos);
        let Some(&byte) = bytes.get(pos) else {
            return Err(Error::at(format!("<{name}> sin cerrar: falta «>» o unas comillas"), source, start));
        };
        let empty = is_in(VOID, &name);
        if byte == b'>' {
            return Ok(Tag { name, text: text + ">", end: pos + 1, empty });
        }
        if bytes[pos..].starts_with(b"/>") {
            return Ok(Tag { name, text: text + " />", end: pos + 2, empty });
        }
        if byte == b'/' {
            pos += 1;
            continue;
        }
        let at = pos;
        pos += 1;
        while pos < bytes.len() && !is_space(bytes[pos]) && !b"/>=".contains(&bytes[pos]) {
            pos += 1;
        }
        text.push(' ');
        text.push_str(&source[at..pos]);
        let after_name = pos;
        skip(&mut pos);
        if bytes.get(pos) != Some(&b'=') {
            pos = after_name;
            continue;
        }
        pos += 1;
        skip(&mut pos);
        let value = pos;
        match bytes.get(pos) {
            Some(&quote @ (b'"' | b'\'')) => match source[pos + 1..].find(quote as char) {
                Some(length) => pos += length + 2,
                None => return Err(Error::at("comillas sin cerrar en un atributo", source, pos)),
            },
            _ => {
                while pos < bytes.len() && !is_space(bytes[pos]) && bytes[pos] != b'>' {
                    pos += 1;
                }
            }
        }
        text.push('=');
        text.push_str(&source[value..pos]);
    }
}

/// For each atom, whether the blank before it can be changed freely.
fn free_gaps(atoms: &[Atom]) -> Vec<bool> {
    // Blanks at the start and at the end of a block do not show, even with hidden tags in between.
    let mut edge = true;
    let mut free = Vec::with_capacity(atoms.len());
    for atom in atoms {
        free.push(edge || atom.is_block());
        edge = atom.is_block() || (edge && atom.kind == Kind::Hidden);
    }
    edge = true;
    for (atom, free) in atoms.iter().zip(&mut free).rev() {
        edge = atom.is_block() || (edge && atom.kind == Kind::Hidden);
        *free |= edge;
    }
    free
}

struct Line<'a> {
    text: String,
    depth: usize,
    /// The only atom of the line, when it is a block tag.
    tag: Option<(Kind, &'a str)>,
}

pub fn format_html(source: &str, unit: &str) -> Result<String> {
    let atoms = read_atoms(source)?;
    let free = free_gaps(&atoms);
    let mut lines: Vec<Line> = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for (i, atom) in atoms.iter().enumerate() {
        let is_special = |atom: &Atom| atom.is_block() || atom.kind == Kind::Hidden;
        let previous = i.checked_sub(1).map(|i| &atoms[i]);
        let special = is_special(atom) || previous.is_some_and(is_special);
        let breaks = previous.is_none() || atom.gap == Gap::Line || (special && (free[i] || atom.gap == Gap::Space));
        if let Some(line) = lines.last_mut().filter(|_| !breaks) {
            if atom.gap == Gap::Space {
                line.text.push(' ');
            }
            line.text.push_str(&atom.text);
            continue;
        }
        if atom.kind == Kind::Close {
            let at = open.iter().rposition(|name| *name == atom.name);
            if let Some(at) = at {
                open.truncate(at);
            }
            // A block with a single line of content fits on that line.
            let last_is_content = lines.last().is_some_and(|line| line.tag.is_none());
            let start = lines.len().checked_sub(if last_is_content { 2 } else { 1 }).map(|at| &lines[at]);
            if at.is_some() && start.is_some_and(|start| start.tag == Some((Kind::Open, &atom.name)) && Some(start.depth) == at) {
                let content = if last_is_content { lines.pop() } else { None };
                if let Some(start) = lines.last_mut() {
                    start.text.push_str(&content.map(|line| line.text).unwrap_or_default());
                    start.text.push_str(&atom.text);
                    start.tag = Some((Kind::Block, &atom.name));
                }
                continue;
            }
        } else if matches!(atom.kind, Kind::Open | Kind::Block) {
            while open.last().is_some_and(|last| is_in(closed_by(last), &atom.name)) {
                open.pop();
            }
        }
        lines.push(Line { text: atom.text.clone(), depth: open.len(), tag: atom.is_block().then_some((atom.kind, &*atom.name)) });
        if atom.kind == Kind::Open {
            open.push(&atom.name);
        }
    }
    Ok(lines.iter().map(|line| format!("{}{}\n", unit.repeat(line.depth), line.text)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(source: &str) -> String {
        format_html(source, "  ").unwrap()
    }

    /// The Tauri version checks in a browser DOM that these show the same after
    /// formatting; here the results are compared with the ones it gives.
    const SAMPLES: [(&str, &str); 13] = [
        (
            r##"<!DOCTYPE html><html lang=es><head><meta charset="utf-8"><title> A  b </title><script>if (a < b) { x("</div>") }</script><style>a{ }
 b{}</style></head><body><h1>Hola</h1><p>uno <b>dos</b><i>tres</i> , cuatro</p></body></html>"##,
            r##"<!DOCTYPE html>
<html lang=es>
  <head>
    <meta charset="utf-8">
    <title> A  b </title>
    <script>if (a < b) { x("</div>") }</script>
    <style>a{ }
 b{}</style>
  </head>
  <body>
    <h1>Hola</h1>
    <p>uno <b>dos</b><i>tres</i> , cuatro</p>
  </body>
</html>
"##,
        ),
        (
            r##"<ul><li>a<li>b <a href=x>c</a>d<ul><li>e</ul><li>f</ul><p>x<p>y<div>z</div>"##,
            r##"<ul>
  <li>
    a
  <li>
    b <a href=x>c</a>d
    <ul>
      <li>
        e
    </ul>
  <li>
    f
</ul>
<p>
  x
<p>
  y
<div>z</div>
"##,
        ),
        (
            r##"<div>a<!-- c -->b <!-- d --> c</div><div><!-- e -->x</div>"##,
            r##"<div>
  a<!-- c -->b
  <!-- d -->
  c
</div>
<div>
  <!-- e -->
  x
</div>
"##,
        ),
        (
            r##"<p>a<span> b </span>c<br>d<img src=a.png>e <button> ok </button></p>"##,
            r##"<p>a<span> b </span>c<br>d<img src=a.png>e <button> ok </button></p>
"##,
        ),
        (
            r##"<pre>
  a
    b <b>c</b>
</pre><textarea>
 x </textarea><div> y </div>"##,
            r##"<pre>
  a
    b <b>c</b>
</pre>
<textarea>
 x </textarea>
<div>y</div>
"##,
        ),
        (
            r##"<table><thead><tr><th>a<th>b<tbody><tr><td>1<td>2</table>"##,
            r##"<table>
  <thead>
    <tr>
      <th>
        a
      <th>
        b
  <tbody>
    <tr>
      <td>
        1
      <td>
        2
</table>
"##,
        ),
        (
            r##"<select><option value="1">uno<option selected>dos</select>"##,
            r##"<select>
<option value="1">
  uno
<option selected>
  dos</select>
"##,
        ),
        (
            r##"<div>1 < 2 && 3 > 2 &nbsp; &lt;b&gt;</div>"##,
            r##"<div>1 < 2 && 3 > 2 &nbsp; &lt;b&gt;</div>
"##,
        ),
        (
            r##"a<script>1</script>b <script>2</script> c<div>d</div><script>3</script><script>4</script>"##,
            r##"a<script>1</script>b
<script>2</script>
c
<div>d</div>
<script>3</script>
<script>4</script>
"##,
        ),
        (
            r##"<a href="x"
   title='a > b'  data-x>t</a><input disabled value=a/b/>"##,
            r##"<a href="x" title='a > b' data-x>t</a><input disabled value=a/b/>
"##,
        ),
        (
            r##"<div>

  texto largo
  en varias líneas <em>con
 énfasis</em>.

</div>"##,
            r##"<div>
  texto largo
  en varias líneas <em>con
  énfasis</em>.
</div>
"##,
        ),
        (
            r##"</p>suelto</div><section><div>sin cerrar"##,
            r##"</p>
suelto
</div>
<section>
  <div>
    sin cerrar
"##,
        ),
        (
            r##"<svg viewBox="0 0 1 1"><path d="M0 0"/><g><text>a b</text></g></svg><my-tag>x</my-tag><my-tag>y</my-tag>"##,
            r##"<svg viewBox="0 0 1 1"><path d="M0 0" /><g><text>a b</text></g></svg><my-tag>x</my-tag><my-tag>y</my-tag>
"##,
        ),
    ];

    #[test]
    fn gives_results_known_to_look_the_same_and_is_stable() {
        for (source, expected) in SAMPLES {
            assert_eq!(html(source), expected);
            assert_eq!(html(expected), expected, "{source}");
        }
    }

    #[test]
    fn never_joins_or_splits_words_around_inline_tags() {
        assert_eq!(html("<p>a<b>b</b> <i>c</i></p>"), "<p>a<b>b</b> <i>c</i></p>\n");
    }

    #[test]
    fn reports_what_cannot_be_read() {
        for (source, message) in [
            ("<div\nclass='a>", "Línea 2, columna 7: comillas sin cerrar"),
            ("<!-- x", "comentario sin cerrar"),
            ("<script>1", "no se cierra"),
            ("<a b", "sin cerrar"),
        ] {
            assert!(format_html(source, "  ").unwrap_err().message.contains(message));
        }
    }
}
