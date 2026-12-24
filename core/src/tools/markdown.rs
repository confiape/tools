//! Preview of Markdown. The document is only text: nothing in it can run code,
//! load a file or open an address.

use std::sync::{Arc, LazyLock};

use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};
use regex::Regex;

use crate::text::group;
use crate::ui::{Align, Block, BlockKind, Span, Ui};
use crate::{encoding, js};

#[derive(Debug, Default)]
pub struct Preview {
    pub blocks: Vec<Block>,
    /// Images that were replaced by their description, because showing them would use the network.
    pub blocked_images: usize,
}

/// Room for the marker of a list item, and for the bar of a quote.
const ITEM: u16 = 24;
const QUOTE: u16 = 16;

enum Container {
    /// The number of its next item, in ordered lists.
    List(Option<u64>),
    Item,
    Quote,
}

#[derive(Default)]
struct Writer {
    preview: Preview,
    containers: Vec<Container>,
    spans: Vec<Span>,
    /// Marker of an item that has no block yet.
    marker: Option<String>,
    task: Option<bool>,
    is_tight: bool,
    /// Current style. Counters, because the same one can be nested.
    bold: u32,
    italic: u32,
    strike: u32,
    code: u32,
    links: Vec<String>,
    rows: Vec<Vec<Vec<Span>>>,
    /// Embedded images of the paragraph, which go after it.
    images: Vec<Arc<[u8]>>,
}

impl Writer {
    fn text(&mut self, text: &str) {
        let style = Span {
            text: String::new(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code: self.code > 0,
            marked: false,
            link: self.links.last().cloned().unwrap_or_default(),
        };
        if let Some(last) = self.spans.last_mut()
            && (Span { text: String::new(), ..last.clone() }) == style
        {
            last.text.push_str(text);
        } else if !text.is_empty() {
            self.spans.push(Span { text: text.into(), ..style });
        }
    }

    /// Text that may have addresses, which GitHub makes links.
    fn prose(&mut self, text: &str) {
        static ADDRESS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)\b(?:https?://|www\.)[^\s<]+|[a-z0-9.+_-]+@[a-z0-9_-]+(?:\.[a-z0-9_-]*[a-z0-9])+").unwrap());
        let mut last = 0;
        if self.links.is_empty() && self.code == 0 {
            for found in ADDRESS.find_iter(text) {
                let address = trim_address(found.as_str());
                let is_mail = !address.contains("://") && !address.to_ascii_lowercase().starts_with("www.");
                if !address.contains('.') && !address.contains("://") {
                    continue;
                }
                self.text(&text[last..found.start()]);
                self.links.push(match address {
                    address if is_mail => format!("mailto:{address}"),
                    address if address.contains("://") => address.into(),
                    address => format!("http://{address}"),
                });
                self.text(address);
                self.links.pop();
                last = found.start() + address.len();
            }
        }
        self.text(&text[last..]);
    }

    /// Adds what was written since the previous block.
    fn end_block(&mut self, kind: BlockKind) {
        let mut spans = std::mem::take(&mut self.spans);
        if kind != BlockKind::Code {
            if let Some(first) = spans.first_mut() {
                first.text = first.text.trim_start().into();
            }
            if let Some(last) = spans.last_mut() {
                last.text.truncate(last.text.trim_end().len());
            }
            spans.retain(|span| !span.text.is_empty());
        }
        if spans.is_empty() && kind == BlockKind::Paragraph && self.marker.is_none() {
            return;
        }
        self.push(Block { kind, spans, ..Block::default() });
    }

    fn push(&mut self, mut block: Block) {
        for container in &self.containers {
            match container {
                Container::List(_) => {}
                Container::Item => block.left += ITEM,
                Container::Quote => {
                    block.bars.push(f32::from(block.left));
                    block.left += QUOTE;
                }
            }
        }
        let is_item = self.marker.is_some();
        block.marker = self.marker.take().unwrap_or_default();
        block.task = self.task.take();
        block.top = match block.kind {
            _ if self.preview.blocks.is_empty() => 0,
            BlockKind::Heading(1 | 2) => 24,
            BlockKind::Heading(_) => 18,
            _ if self.is_tight && is_item => 4,
            _ => 12,
        };
        self.preview.blocks.push(block);
        for image in std::mem::take(&mut self.images) {
            self.push(Block { kind: BlockKind::Image, image: Some(image), ..Block::default() });
        }
    }

    fn image(&mut self, address: &str, description: &str) {
        static EMBEDDED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^data:image/(png|jpe?g|gif|webp|avif|bmp);base64,").unwrap());
        let embedded = EMBEDDED.captures(address).map(|found| (found[1].to_lowercase(), &address[found[0].len()..]));
        if let Some(("png" | "jpg" | "jpeg", data)) = embedded.as_ref().map(|(kind, data)| (&**kind, data))
            && let Ok(bytes) = encoding::from_base64(data)
        {
            self.images.push(bytes.into());
            return;
        }
        if embedded.is_none() {
            self.preview.blocked_images += 1;
        }
        let name = [description, if embedded.is_none() { address } else { "" }, "sin descripción"].into_iter().find(|name| !name.is_empty());
        self.italic += 1;
        self.text(&format!("[Imagen: {}]", name.unwrap_or_default()));
        self.italic -= 1;
    }

    /// Follows the tags that only change the style; the others are left out.
    fn html_tag(&mut self, tag: &str) {
        let is_end = tag.starts_with("</");
        let name = tag.trim_start_matches(['<', '/']);
        let name = name[..name.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(name.len())].to_ascii_lowercase();
        let counter = match &*name {
            "br" => return self.text("\n"),
            "b" | "strong" => &mut self.bold,
            "i" | "em" | "cite" | "var" | "dfn" => &mut self.italic,
            "s" | "del" | "strike" => &mut self.strike,
            "code" | "kbd" | "samp" => &mut self.code,
            _ => return,
        };
        *counter = if is_end { counter.saturating_sub(1) } else { *counter + 1 };
    }

    /// Text of a block of HTML, without its tags.
    fn html_block(&mut self, html: &str) {
        static HIDDEN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?is)<!--.*?(?:-->|$)|<(?:script\b.*?(?:</script\s*>|$)|style\b.*?(?:</style\s*>|$)|noscript\b.*?(?:</noscript\s*>|$))").unwrap()
        });
        static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)</?([a-zA-Z][a-zA-Z0-9-]*)(?:"[^"]*"|'[^']*'|[^'">])*>"#).unwrap());
        static BREAKS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)^(?:p|div|h[1-6]|li|ul|ol|table|tr|details|summary|blockquote|pre|section|article|center|hr|figure|figcaption)$").unwrap());
        let html = HIDDEN.replace_all(html, "");
        let mut last = 0;
        for found in TAG.captures_iter(&html) {
            let whole = found.get(0).map_or("", |found| found.as_str());
            let start = found.get(0).map_or(0, |found| found.start());
            self.html_text(&html[last..start]);
            last = start + whole.len();
            if BREAKS.is_match(&found[1]) {
                self.end_block(BlockKind::Paragraph);
            } else {
                self.html_tag(whole);
            }
        }
        self.html_text(&html[last..]);
        self.end_block(BlockKind::Paragraph);
        (self.bold, self.italic, self.strike, self.code) = (0, 0, 0, 0);
    }

    fn html_text(&mut self, text: &str) {
        let text = crate::tools::html_entities::decode(text);
        let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if joined.is_empty() {
            return;
        }
        let before = if text.starts_with(char::is_whitespace) { " " } else { "" };
        let after = if text.ends_with(char::is_whitespace) { " " } else { "" };
        self.text(&format!("{before}{joined}{after}"));
    }
}

/// GitHub leaves the punctuation after an address out of it.
fn trim_address(address: &str) -> &str {
    let mut address = address;
    loop {
        let shorter = address.trim_end_matches(['?', '!', '.', ',', ':', '*', '_', '~', '\'', '"', ';']);
        let shorter = match shorter.strip_suffix(')') {
            Some(inside) if shorter.matches(')').count() > shorter.matches('(').count() => inside,
            _ => shorter,
        };
        if shorter.len() == address.len() {
            return address;
        }
        address = shorter;
    }
}

/// Whether an address can be shown as a link. The others, such as javascript:, stay as text.
fn is_safe(address: &str) -> bool {
    const SCHEMES: [&str; 11] = ["http", "https", "ftp", "ftps", "mailto", "tel", "callto", "sms", "cid", "xmpp", "matrix"];
    let clean: String = address.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect();
    match clean.find([':', '/', '?', '#']) {
        Some(at) if clean[at..].starts_with(':') => SCHEMES.contains(&&*clean[..at].to_ascii_lowercase()),
        _ => !clean.is_empty(),
    }
}

pub fn render(markdown: &str) -> Preview {
    let mut writer = Writer::default();
    let mut image: Option<(String, String)> = None;
    let mut html = String::new();
    let mut align = Vec::new();
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in pulldown_cmark::TextMergeStream::new(Parser::new_ext(markdown, options)) {
        // The description of an image is only text.
        if let Some((address, description)) = &mut image {
            match event {
                Event::Text(text) | Event::Code(text) => description.push_str(&text),
                Event::SoftBreak | Event::HardBreak => description.push(' '),
                Event::End(TagEnd::Image) => {
                    writer.image(address, description);
                    image = None;
                }
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::BlockQuote(_) => {
                    writer.end_block_if_any();
                    writer.containers.push(Container::Quote);
                }
                Tag::List(start) => {
                    writer.end_block_if_any();
                    writer.containers.push(Container::List(start));
                }
                Tag::Item => {
                    let marker = match writer.containers.last_mut() {
                        Some(Container::List(Some(number))) => {
                            *number += 1;
                            format!("{}.", *number - 1)
                        }
                        _ => "•".into(),
                    };
                    writer.marker = Some(marker);
                    writer.is_tight = true;
                    writer.containers.push(Container::Item);
                }
                Tag::Paragraph => writer.is_tight = false,
                Tag::Strong => writer.bold += 1,
                Tag::Emphasis => writer.italic += 1,
                Tag::Strikethrough => writer.strike += 1,
                Tag::Link { dest_url, .. } => writer.links.push(if is_safe(&dest_url) { dest_url.into_string() } else { String::new() }),
                Tag::Image { dest_url, .. } => image = Some((dest_url.into_string(), String::new())),
                Tag::Table(columns) => {
                    writer.end_block_if_any();
                    let side = |column: &Alignment| match column {
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::Right,
                        _ => Align::Left,
                    };
                    align = columns.iter().map(side).collect();
                }
                Tag::TableHead => {
                    writer.rows.push(Vec::new());
                    writer.bold += 1;
                }
                Tag::TableRow => writer.rows.push(Vec::new()),
                Tag::CodeBlock(_) | Tag::Heading { .. } => writer.end_block_if_any(),
                Tag::HtmlBlock => {
                    writer.end_block_if_any();
                    html.clear();
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => writer.end_block(BlockKind::Paragraph),
                TagEnd::Heading(level) => writer.end_block(BlockKind::Heading(level as u8)),
                TagEnd::CodeBlock => {
                    if let Some(last) = writer.spans.last_mut() {
                        last.text.truncate(last.text.strip_suffix('\n').map_or(last.text.len(), str::len));
                    }
                    writer.end_block(BlockKind::Code);
                }
                TagEnd::HtmlBlock => writer.html_block(&html),
                TagEnd::Item => {
                    writer.end_block(BlockKind::Paragraph);
                    writer.containers.pop();
                    writer.is_tight = true;
                }
                TagEnd::List(_) | TagEnd::BlockQuote(_) => {
                    writer.containers.pop();
                    writer.is_tight = false;
                }
                TagEnd::Strong => writer.bold = writer.bold.saturating_sub(1),
                TagEnd::Emphasis => writer.italic = writer.italic.saturating_sub(1),
                TagEnd::Strikethrough => writer.strike = writer.strike.saturating_sub(1),
                TagEnd::Link => {
                    writer.links.pop();
                }
                TagEnd::TableCell => {
                    let cell = std::mem::take(&mut writer.spans);
                    if let Some(row) = writer.rows.last_mut() {
                        row.push(cell);
                    }
                }
                TagEnd::TableHead => writer.bold = writer.bold.saturating_sub(1),
                TagEnd::Table => {
                    let rows = std::mem::take(&mut writer.rows);
                    writer.push(Block { kind: BlockKind::Table, rows, align: std::mem::take(&mut align), ..Block::default() });
                }
                _ => {}
            },
            Event::Text(text) => writer.prose(&text),
            Event::Code(text) => {
                writer.code += 1;
                writer.text(&text);
                writer.code -= 1;
            }
            Event::Html(text) => html.push_str(&text),
            Event::InlineHtml(tag) => writer.html_tag(&tag),
            Event::SoftBreak => writer.text(" "),
            Event::HardBreak => writer.text("\n"),
            Event::Rule => writer.push(Block { kind: BlockKind::Rule, ..Block::default() }),
            Event::TaskListMarker(done) => writer.task = Some(done),
            _ => {}
        }
    }
    writer.preview
}

impl Writer {
    /// The text of a tight item has no paragraph of its own.
    fn end_block_if_any(&mut self) {
        if !self.spans.is_empty() || !self.images.is_empty() {
            self.end_block(BlockKind::Paragraph);
        }
    }
}

/// GitHub-like name of a heading, used by links to "#section".
pub fn heading_slug(text: &str) -> String {
    static LEFT_OUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}\s_-]").unwrap());
    let text = js::trim(text).to_lowercase();
    LEFT_OUT.replace_all(&text, "").chars().map(|c| if c.is_whitespace() { '-' } else { c }).collect()
}

fn position_of(blocks: &[Block], section: &str) -> Option<usize> {
    let name = encoding::percent_decode(section).unwrap_or_else(|| section.into()).to_lowercase();
    blocks.iter().position(|block| {
        let text: String = block.spans.iter().map(|span| &*span.text).collect();
        matches!(block.kind, BlockKind::Heading(_)) && heading_slug(&text) == name
    })
}

/// Blocks drawn at once.
const PAGE: usize = 400;

#[derive(Default)]
struct State {
    limit: usize,
    link: Option<String>,
}

pub fn show(ui: &mut Ui) {
    let mut state = ui.state::<State>();
    let source = ui.text("source");
    let mut preview = render(&source);
    if ui.changed("source") || ui.clicked("close-link") {
        state.link = None;
    }
    if ui.clicked("more") {
        state.limit += PAGE * 3;
    } else if ui.changed("source") {
        state.limit = 0;
    }
    if let Some(link) = ui.clicked_with("link:") {
        match link.strip_prefix('#') {
            Some(section) => {
                if let Some(at) = position_of(&preview.blocks, section) {
                    state.limit = state.limit.max((at + 1).saturating_sub(PAGE));
                    ui.focus("preview", at, at);
                }
            }
            None => state.link = Some(link),
        }
    }
    let is_editing = ui.flow(|ui| {
        let is_editing = ui.segmented("view", "Mostrar", &["Editar", "Solo vista previa"]) == 0;
        match preview.blocked_images {
            0 => {}
            1 => ui.note("1 imagen no se carga: la app no usa la red."),
            count => ui.note(&format!("{count} imágenes no se cargan: la app no usa la red.")),
        }
        is_editing
    });
    if let Some(link) = &state.link {
        ui.flow(|ui| {
            ui.status(&format!("Enlace: {link}"));
            ui.copy_button("copy-link", "Copiar enlace", link.as_str());
            ui.button("close-link", "Cerrar", "");
        });
    }
    let total = preview.blocks.len();
    let limit = PAGE + state.limit;
    preview.blocks.truncate(limit);
    ui.split(|ui| {
        if is_editing {
            ui.panel("source", "Markdown").lines(20).placeholder("# Título\n\n- **negrita** y `código`\n- [enlace](https://ejemplo.com)");
        }
        ui.document("preview", "Vista previa", preview.blocks);
    });
    if total > limit {
        ui.flow(|ui| {
            ui.button("more", "Mostrar más", "");
            ui.note(&format!("Se ven {} de {} bloques.", group(limit as u64), group(total as u64)));
        });
    }
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    /// One line per block, with a mark for each style.
    fn outline(markdown: &str) -> Vec<String> {
        let spans = |spans: &[Span]| -> String {
            let one = |span: &Span| {
                let mut text = span.text.clone();
                for (on, mark) in [(span.bold, "**"), (span.italic, "*"), (span.strike, "~~"), (span.code, "`")] {
                    if on {
                        text = format!("{mark}{text}{mark}");
                    }
                }
                if span.link.is_empty() { text } else { format!("[{text}]({})", span.link) }
            };
            spans.iter().map(one).collect()
        };
        let block = |block: &Block| {
            let kind = match block.kind {
                BlockKind::Paragraph => String::new(),
                BlockKind::Heading(level) => format!("h{level} "),
                BlockKind::Table => format!("{:?} {:?}", block.align, block.rows.iter().map(|row| row.iter().map(|cell| spans(cell)).collect::<Vec<_>>().join("|")).collect::<Vec<_>>()),
                kind => format!("{kind:?} "),
            };
            let bars = "|".repeat(block.bars.len());
            let task = block.task.map(|done| if done { "[x] " } else { "[ ] " }).unwrap_or_default();
            format!("{}{bars}{}{task}{kind}{}", " ".repeat(usize::from(block.left) / 8), block.marker, spans(&block.spans))
        };
        render(markdown).blocks.iter().map(block).collect()
    }

    #[test]
    fn renders_github_markdown() {
        let source = "# T\n\n- [x] a\n- [ ] b\n\n| a | b |\n|:-:|--:|\n| 1 | `x\\|` |\n\n~~no~~ **si**\n\n```js\nlet a = '<b>';\n```\n\n<details open><summary>s</summary>x</details>";
        assert_eq!(
            outline(source),
            ["h1 T", "   •[x] a", "   •[ ] b", r#"[Center, Right] ["**a**|**b**", "1|`x|`"]"#, "~~no~~ **si**", "Code let a = '<b>';", "s", "x"]
        );
    }

    #[test]
    fn places_nested_lists_and_quotes() {
        let source = "1. a\n   - b\n     > c\n     >\n     > d\n2. e\n\n   f\n\n> g\n> > h\n\n---\n5. x\n-";
        assert_eq!(outline(source), ["   1.a", "      •b", "        |c", "        |d", "   2.e", "   f", "  |g", "    ||h", "Rule ", "   5.x", "   •"]);
        let blocks = render("> - a\n>   - b").blocks;
        assert_eq!((blocks[1].left, &*blocks[1].bars), (QUOTE + 2 * ITEM, &[0.0][..]));
    }

    #[test]
    fn joins_and_separates_lines() {
        assert_eq!(outline("a\nb  \nc<br>d"), ["a b\nc\nd"]);
        assert_eq!(outline("a <b>b</b> <u>c</u> <kbd>d</kbd>"), ["a **b** c `d`"]);
    }

    #[test]
    fn leaves_nothing_active() {
        for source in [
            "<script>x()</script>",
            "<img src=x onerror=x()>",
            "<a href='javascript:x()' onclick=x()>a</a>",
            "[a](javascript:x())",
            "[a](JaVaScRiPt&colon;x())",
            "[a](java\tscript:x())",
            "[a](data:text/html,<script>x()</script>)",
            "<style>@import 'https://a.com';</style>",
            "<p title='</noscript><img src=x onerror=x()>'>",
            "![x](//a.com/x.png)",
            "![x](file:///etc/passwd)",
            "![x](data:image/svg+xml;base64,PHN2Zy8+)",
        ] {
            for block in render(source).blocks {
                assert!(block.spans.iter().all(|span| span.link.is_empty()), "{source}: {block:?}");
                assert!(block.image.is_none());
            }
        }
        assert_eq!(outline("<script>x()</script>\n\n<style>a{}</style>"), [""; 0]);
    }

    #[test]
    fn keeps_the_address_of_links() {
        assert_eq!(outline("[web](https://a.com \"t\") <https://b.com> [s](#parte)"), ["[web](https://a.com) [https://b.com](https://b.com) [s](#parte)"]);
        assert_eq!(
            outline("ve a https://a.com/x_y_(z). o (www.b.com) y ana@c.com, `https://d.com`"),
            ["ve a [https://a.com/x_y_(z)](https://a.com/x_y_(z)). o ([www.b.com](http://www.b.com)) y [ana@c.com](mailto:ana@c.com), `https://d.com`"]
        );
    }

    #[test]
    fn replaces_images_that_need_the_network_and_keeps_embedded_ones() {
        let preview = render("![logo](https://a.com/x.png) ![p](data:image/png;base64,iVBORw0KGgo=)");
        assert_eq!(preview.blocked_images, 1);
        assert_eq!(preview.blocks[0].spans[0].text, "[Imagen: logo]");
        assert_eq!(preview.blocks[1].image.as_deref(), Some(&b"\x89PNG\r\n\x1a\n"[..]));
    }

    #[test]
    fn names_headings_like_github() {
        assert_eq!(heading_slug("Qué es, ¿y cómo?"), "qué-es-y-cómo");
    }

    #[test]
    fn follows_links() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "[a](https://a.com) [b](#Dos-%C3%B1)\n\n## Dos ñ");
        tool.send("", crate::ui::Event::Tick);
        tool.press("link:https://a.com");
        assert_eq!(&*tool.view.find("status").unwrap().text, "Enlace: https://a.com");
        tool.click("close-link").press("link:#Dos-%C3%B1");
        assert_eq!(tool.view.focus.as_ref().unwrap().start, 1);
        assert!(tool.view.find("status").is_none());
    }

    #[test]
    fn shows_long_documents_in_parts() {
        let mut tool = Driver::new(show);
        tool.type_in("source", &"a\n\n".repeat(1000));
        assert_eq!(tool.view.find("preview").unwrap().blocks.len(), PAGE);
        tool.click("more");
        assert_eq!(tool.view.find("preview").unwrap().blocks.len(), 1000);
    }
}
