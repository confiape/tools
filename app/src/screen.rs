//! Turns the screen of a tool into Slint models, changing only what is different
//! so that text inputs keep their cursor and focus.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use slint::{Model, ModelRc, SharedString, StyledText, VecModel};
use tools_core::js::head;
use tools_core::text::group;
use tools_core::ui::{Pick, Align, Block, BlockKind, Cell, DiffLine, Item, Kind, Layout, LineKind, Row, Section, Span, Tone, View};

use crate::platform::{self, TOUCH};
use crate::ui;

/// Bytes from which a text is shown as lines instead of in a text input, which
/// computes the place of every letter again with each change. The user can
/// still ask to edit it.
const LONG_RESULT: usize = 60_000;
const LONG_INPUT: usize = if TOUCH { 50_000 } else { 150_000 };
/// A line longer than this takes several rows of the list.
const LONG_LINE: usize = 400;

#[derive(Default)]
pub struct Screen {
    pub view: View,
    pub model: Rc<VecModel<ui::SectionData>>,
    items: Vec<Rc<VecModel<ui::ItemData>>>,
    /// Long texts that the user wants to edit anyway.
    editing: HashSet<String>,
}

impl Screen {
    /// Starts or stops editing a text whatever its size.
    pub fn edit_long(&mut self, id: &str, edit: bool) {
        if !edit {
            self.editing.remove(id);
            return;
        }
        self.editing.insert(id.to_owned());
        for (section, model) in self.view.sections.iter().zip(&self.items) {
            if let Some(at) = section.items.iter().position(|item| item.id == id) {
                model.set_row_data(at, item_data(&section.items[at], &self.editing));
            }
        }
    }

    /// Row that has a byte of a text shown as lines, or 0.
    pub fn row_at(&self, id: &str, at: usize) -> usize {
        let item = self.view.find(id).filter(|item| is_long(item, &self.editing));
        item.map_or(0, |item| Lines::new(item.text.clone()).row_at(at))
    }

    pub fn update(&mut self, new: View) {
        let old = std::mem::take(&mut self.view.sections);
        let old_keys: Vec<_> = old.iter().map(section_key).collect();
        let new_keys: Vec<_> = new.sections.iter().map(section_key).collect();
        let mut kept: Vec<Option<Section>> = old.into_iter().map(Some).collect();
        for change in changes(&old_keys, &new_keys) {
            match change {
                Change::Remove(at) => {
                    self.model.remove(at);
                    self.items.remove(at);
                    kept.remove(at);
                }
                Change::Insert(at) => {
                    let section = &new.sections[at];
                    let items = Rc::new(VecModel::from(section.items.iter().map(|item| item_data(item, &self.editing)).collect::<Vec<_>>()));
                    self.model.insert(at, ui::SectionData { layout: layout(section.layout), items: ModelRc::from(items.clone()) });
                    self.items.insert(at, items);
                    kept.insert(at, None);
                }
                Change::Keep(at) => {
                    if let Some(old) = &kept[at] {
                        update_items(&self.items[at], &old.items, &new.sections[at].items, &self.editing);
                    }
                }
            }
        }
        self.view = new;
    }
}

fn is_long(item: &Item, editing: &HashSet<String>) -> bool {
    let limit = if item.readonly { LONG_RESULT } else { LONG_INPUT };
    item.kind == Kind::Panel && item.text.len() > limit && !editing.contains(&item.id)
}

fn update_items(model: &VecModel<ui::ItemData>, old: &[Item], new: &[Item], editing: &HashSet<String>) {
    let key = |item: &Item| (item.kind, item.id.clone());
    let old_keys: Vec<_> = old.iter().map(key).collect();
    let new_keys: Vec<_> = new.iter().map(key).collect();
    let mut kept: Vec<Option<&Item>> = old.iter().map(Some).collect();
    for change in changes(&old_keys, &new_keys) {
        match change {
            Change::Remove(at) => {
                model.remove(at);
                kept.remove(at);
            }
            Change::Insert(at) => {
                model.insert(at, item_data(&new[at], editing));
                kept.insert(at, None);
            }
            Change::Keep(at) => {
                if let Some(old) = kept[at]
                    && *old != new[at]
                    && let Some(shown) = model.row_data(at)
                {
                    model.set_row_data(at, changed_item(&shown, old, &new[at], editing));
                }
            }
        }
    }
}

/// The new data of an item, with the lists it already has on the screen. What
/// did not change in them, such as the input with the cursor, stays as it is.
fn changed_item(shown: &ui::ItemData, old: &Item, new: &Item, editing: &HashSet<String>) -> ui::ItemData {
    let mut data = plain_data(new, editing);
    data.rows = update_list(&shown.rows, &old.rows, &new.rows, row_data, |shown, old, new| {
        let cells = update_list(&shown.cells, &old.cells, &new.cells, cell_data, |_, _, new| cell_data(new));
        ui::RowData { cells, ..row_frame(new) }
    });
    data.diff = update_list(&shown.diff, &old.diff, &new.diff, diff_data, |_, _, new| diff_data(new));
    data.blocks = update_list(&shown.blocks, &old.blocks, &new.blocks, block_data, |_, _, new| block_data(new));
    if old.file == new.file && shown.kind == data.kind {
        // Reading it again takes long.
        data.image = shown.image.clone();
        data.image_size = shown.image_size.clone();
    } else {
        show_image(&mut data, new);
    }
    if old.columns == new.columns {
        data.columns = shown.columns.clone();
    }
    if data.long && old.text == new.text {
        data.long_lines = shown.long_lines.clone();
    }
    if old.options == new.options {
        data.options = shown.options.clone();
    }
    data
}

/// Turns the list on the screen, made from `old`, into the one of `new`,
/// touching only what is between their equal start and end.
fn update_list<T: PartialEq, D: Clone + 'static>(shown: &ModelRc<D>, old: &[T], new: &[T], create: fn(&T) -> D, update: impl Fn(&D, &T, &T) -> D) -> ModelRc<D> {
    let Some(model) = shown.as_any().downcast_ref::<VecModel<D>>().filter(|model| model.row_count() == old.len()) else {
        return list(new, create);
    };
    let start = old.iter().zip(new).take_while(|(old, new)| old == new).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(old, new)| old == new).count();
    let (last_old, last_new) = (old.len() - end, new.len() - end);
    let common = last_old.min(last_new);
    for at in start..common {
        if old[at] != new[at]
            && let Some(current) = model.row_data(at)
        {
            model.set_row_data(at, update(&current, &old[at], &new[at]));
        }
    }
    for _ in common..last_old {
        model.remove(common);
    }
    for (at, item) in new.iter().enumerate().take(last_new).skip(common) {
        model.insert(at, create(item));
    }
    shown.clone()
}

fn list<T, D: Clone + 'static>(items: &[T], create: fn(&T) -> D) -> ModelRc<D> {
    if items.is_empty() {
        return ModelRc::default();
    }
    ModelRc::new(VecModel::from(items.iter().map(create).collect::<Vec<_>>()))
}

fn section_key(section: &Section) -> (Layout, Option<(Kind, String)>) {
    (section.layout, section.items.first().map(|item| (item.kind, item.id.clone())))
}

#[derive(Debug, PartialEq)]
enum Change {
    Remove(usize),
    Insert(usize),
    Keep(usize),
}

/// Steps that turn the list `old` into `new`, in order. An element that is in
/// both, in the same relative order, is kept.
fn changes<K: PartialEq>(old: &[K], new: &[K]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut from = 0;
    for (at, key) in new.iter().enumerate() {
        match old[from..].iter().position(|known| known == key) {
            Some(skipped) => {
                out.extend((0..skipped).map(|_| Change::Remove(at)));
                out.push(Change::Keep(at));
                from += skipped + 1;
            }
            None => out.push(Change::Insert(at)),
        }
    }
    out.extend((from..old.len()).map(|_| Change::Remove(new.len())));
    out
}

fn layout(layout: Layout) -> ui::Arrangement {
    match layout {
        Layout::Single => ui::Arrangement::Single,
        Layout::Flow => ui::Arrangement::Flow,
        Layout::Split => ui::Arrangement::Split,
    }
}

fn tone(tone: Tone) -> ui::Tone {
    match tone {
        Tone::Normal => ui::Tone::Normal,
        Tone::Muted => ui::Tone::Muted,
        Tone::Accent => ui::Tone::Accent,
        Tone::Danger => ui::Tone::Danger,
        Tone::Warning => ui::Tone::Warning,
    }
}

fn kind(kind: Kind) -> ui::Kind {
    match kind {
        Kind::Panel => ui::Kind::Panel,
        Kind::Field => ui::Kind::Field,
        Kind::Input => ui::Kind::Input,
        Kind::Query => ui::Kind::Query,
        Kind::Segmented => ui::Kind::Segmented,
        Kind::Check => ui::Kind::Check,
        Kind::Select => ui::Kind::Select,
        Kind::Button => ui::Kind::Button,
        Kind::Copy => ui::Kind::Copy,
        Kind::Paste => ui::Kind::Paste,
        Kind::Save => ui::Kind::Save,
        Kind::Error => ui::Kind::Error,
        Kind::Success => ui::Kind::Success,
        Kind::Warnings => ui::Kind::Warnings,
        Kind::Note => ui::Kind::Note,
        Kind::Status => ui::Kind::Status,
        Kind::Heading => ui::Kind::Heading,
        Kind::Table => ui::Kind::Table,
        Kind::FileDrop => ui::Kind::FileDrop,
        Kind::Image => ui::Kind::Image,
        Kind::Page => ui::Kind::Page,
        Kind::Progress => ui::Kind::Progress,
        Kind::Details => ui::Kind::Details,
        Kind::Bullets => ui::Kind::Bullets,
        Kind::Diff => ui::Kind::Diff,
        Kind::Markdown => ui::Kind::Markdown,
        Kind::Grid => ui::Kind::Grid,
        Kind::Sheet => ui::Kind::Sheet,
        Kind::Clocks => ui::Kind::Clocks,
        Kind::Month => ui::Kind::Month,
        Kind::BigTime => ui::Kind::BigTime,
    }
}

fn strings(items: &[String]) -> ModelRc<SharedString> {
    list(items, |text| text.into())
}

/// Longest text of a cell on the screen. Copying gives all of it.
const LONG_CELL: usize = 1_200;

fn cell_data(cell: &Cell) -> ui::CellData {
    let mut shown = head(&cell.text, LONG_CELL);
    if let Some((end, _)) = shown.match_indices('\n').nth(14) {
        shown = &shown[..end];
    }
    let text = if shown.len() < cell.text.len() { slint::format!("{shown}…") } else { shown.into() };
    ui::CellData {
        text,
        extra: (&cell.extra).into(),
        only_copy: cell.only_copy,
        note: (&cell.note).into(),
        tone: tone(cell.tone),
        mono: cell.mono,
        bold: cell.bold,
        is_right: cell.is_right,
        copy: cell.copy,
        button: (&cell.button).into(),
        has_check: cell.check.is_some(),
        checked: cell.check == Some(true),
        bar: cell.bar.unwrap_or(-1.0),
    }
}

fn row_data(row: &Row) -> ui::RowData {
    ui::RowData { cells: list(&row.cells, cell_data), ..row_frame(row) }
}

/// All but its cells.
fn row_frame(row: &Row) -> ui::RowData {
    ui::RowData { tone: tone(row.tone), action: (&row.action).into(), label: (&row.label).into(), ..Default::default() }
}

/// Stands for an argument in the Markdown of Slint.
const ARGUMENT: char = '\u{e541}';

/// Formats with the Markdown of Slint, whose text goes in the arguments so that
/// nothing in it is taken for a mark.
fn format_text(format: &str, arguments: &[StyledText]) -> StyledText {
    i_slint_core::styled_text::parse_markdown(format, arguments)
}

fn styled(spans: &[Span]) -> StyledText {
    let one = |span: &Span| {
        let mut text = StyledText::from_plain_text(&span.text);
        for (on, format) in [
            (span.code, "`\u{e541}`"),
            (span.bold || span.marked, "**\u{e541}**"),
            (span.italic, "*\u{e541}*"),
            (span.strike, "~~\u{e541}~~"),
            (span.marked, "<u>\u{e541}</u>"),
        ] {
            if on {
                text = format_text(format, &[text]);
            }
        }
        if !span.link.is_empty() {
            text = format_text("[\u{e541}](\u{e541})", &[text, StyledText::from_plain_text(&span.link)]);
        }
        text
    };
    match spans {
        [] => StyledText::default(),
        [span] => one(span),
        _ => format_text(&ARGUMENT.to_string().repeat(spans.len()), &spans.iter().map(one).collect::<Vec<_>>()),
    }
}

fn diff_data(line: &DiffLine) -> ui::DiffData {
    let number = |number: u32| if number == 0 { SharedString::default() } else { slint::format!("{number}") };
    let kind = match line.kind {
        LineKind::Same => ui::LineKind::Same,
        LineKind::Added => ui::LineKind::Added,
        LineKind::Removed => ui::LineKind::Removed,
        LineKind::Hidden => ui::LineKind::Hidden,
    };
    ui::DiffData { kind, left: number(line.left), right: number(line.right), text: styled(&line.spans) }
}

fn block_data(block: &Block) -> ui::BlockData {
    let mut data = ui::BlockData {
        text: styled(&block.spans),
        left: f32::from(block.left),
        top: f32::from(block.top),
        bars: list(&block.bars, |&bar| bar),
        marker: (&block.marker).into(),
        has_task: block.task.is_some(),
        done: block.task == Some(true),
        ..Default::default()
    };
    data.kind = match block.kind {
        BlockKind::Paragraph => ui::BlockKind::Paragraph,
        BlockKind::Heading(level) => {
            data.level = i32::from(level);
            // Headings are bold as a whole.
            data.text = format_text("**\u{e541}**", &[data.text]);
            ui::BlockKind::Heading
        }
        BlockKind::Code => ui::BlockKind::Code,
        BlockKind::Rule => ui::BlockKind::Rule,
        BlockKind::Table => {
            fill_table(&mut data, block);
            ui::BlockKind::Table
        }
        BlockKind::Image => {
            data.image = block.image.as_ref().and_then(|bytes| load_image(bytes, "")).unwrap_or_default();
            ui::BlockKind::Image
        }
    };
    data
}

fn fill_table(data: &mut ui::BlockData, block: &Block) {
    let align = |column: usize| match block.align.get(column) {
        Some(Align::Center) => i_slint_core::items::TextHorizontalAlignment::Center,
        Some(Align::Right) => i_slint_core::items::TextHorizontalAlignment::Right,
        _ => i_slint_core::items::TextHorizontalAlignment::Left,
    };
    let row = |cells: &Vec<Vec<Span>>| {
        let cells: Vec<_> = cells.iter().enumerate().map(|(column, spans)| ui::BlockCell { text: styled(spans), align: align(column) }).collect();
        ModelRc::new(VecModel::from(cells))
    };
    // Wider texts get more room, within reason.
    let length = |cells: &Vec<Vec<Span>>, column: usize| cells.get(column).map_or(0, |spans| spans.iter().map(|span| span.text.chars().count()).sum::<usize>());
    let width = |column: usize| block.rows.iter().map(|cells| length(cells, column)).max().unwrap_or(0).clamp(4, 40) as f32;
    let columns = block.rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<f32> = (0..columns).map(width).collect();
    data.shares = widths.iter().sum();
    data.columns = ModelRc::new(VecModel::from(widths));
    data.rows = ModelRc::new(VecModel::from(block.rows.iter().map(row).collect::<Vec<_>>()));
}

/// Without an extension, the format is the one of its first bytes.
fn load_image(bytes: &[u8], extension: &str) -> Option<slint::Image> {
    slint::Image::load_from_data(bytes, Some(extension).filter(|extension| !extension.is_empty())).ok()
}

fn item_data(item: &Item, editing: &HashSet<String>) -> ui::ItemData {
    let mut data = plain_data(item, editing);
    data.rows = list(&item.rows, row_data);
    data.diff = list(&item.diff, diff_data);
    data.blocks = list(&item.blocks, block_data);
    show_image(&mut data, item);
    data
}

/// All but the image and the lists that can change in part.
fn plain_data(item: &Item, editing: &HashSet<String>) -> ui::ItemData {
    let long = is_long(item, editing);
    let mut data = ui::ItemData {
        kind: kind(item.kind),
        id: (&item.id).into(),
        label: (&item.label).into(),
        text: if long { SharedString::default() } else { (&*item.text).into() },
        revision: item.revision as i32,
        note: (&item.note).into(),
        message: (&item.message).into(),
        options: strings(&item.options),
        selected: item.selected,
        checked: item.checked,
        disabled: item.disabled,
        readonly: item.readonly,
        invalid: item.invalid,
        show_label: item.show_label,
        lines: i32::from(item.lines),
        width: f32::from(item.width),
        tone: tone(item.tone),
        icon: item.icon.into(),
        progress: item.progress,
        zoom: item.zoom,
        offset: item.offset.map_or(-1, |offset| offset as i32),
        target: (&item.target).into(),
        has_file: item.file.is_some(),
        drop_hint: match item.pick {
            Pick::Files { several: true, .. } if item.label.contains(" las ") => " o suéltalas aquí".into(),
            Pick::Files { several: true, .. } => " o suéltalos aquí".into(),
            Pick::Folder => " o suéltala aquí".into(),
            _ => " o suéltalo aquí".into(),
        },
        empty: item.text.is_empty(),
        long,
        ..Default::default()
    };
    data.columns = list(&item.columns, |&column| column);
    data.fixed = item.columns.iter().filter(|&&column| column > 10.0).sum();
    data.buttons = item.columns.iter().filter(|&&column| column == 0.0).count() as i32;
    data.shares = item.columns.iter().filter(|&&column| column <= 10.0).sum::<f32>().max(1.0);
    if item.kind == Kind::Diff {
        // Its widest number, to make room for it.
        let widest = item.diff.iter().map(|line| line.left.max(line.right)).max().unwrap_or(0);
        data.note = slint::format!("{widest}");
    }
    if long {
        data.long_lines = ModelRc::new(Lines::new(item.text.clone()));
        let hint = if !item.readonly {
            ": se ve sin poder escribir, porque editarlo es lento"
        } else if item.text.len() < platform::MAX_COPY {
            ": se copia completo"
        } else {
            ""
        };
        data.note = slint::format!("Texto largo{hint} ({} caracteres).", group(item.text.chars().count() as u64));
    }
    data
}

fn show_image(data: &mut ui::ItemData, item: &Item) {
    if matches!(item.kind, Kind::Image | Kind::Page)
        && let Some(file) = &item.file
    {
        match load_image(file.content.bytes(), &file.name) {
            Some(image) => {
                let size = image.size();
                data.image_size = format!("{} × {} px", size.width, size.height).into();
                data.image = image;
            }
            None => {
                data.kind = ui::Kind::Error;
                data.offset = -1;
                data.text = "Los datos parecen una imagen, pero están dañados o el formato no es compatible".into();
            }
        }
    }
}

/// Lines of a long text, made when they are shown.
struct Lines {
    text: Arc<str>,
    starts: Vec<u32>,
    notify: slint::ModelNotify,
}

impl Lines {
    /// Row that has the byte `at`.
    fn row_at(&self, at: usize) -> usize {
        self.starts.partition_point(|&start| start as usize <= at) - 1
    }

    fn new(text: Arc<str>) -> Self {
        let mut starts = vec![0];
        let mut length = 0;
        for (at, c) in text.char_indices() {
            if c == '\n' {
                starts.push(at as u32 + 1);
                length = 0;
            } else if length == LONG_LINE {
                starts.push(at as u32);
                length = 1;
            } else {
                length += 1;
            }
        }
        Self { text, starts, notify: slint::ModelNotify::default() }
    }
}

impl Model for Lines {
    type Data = SharedString;

    fn row_count(&self) -> usize {
        self.starts.len()
    }

    fn row_data(&self, row: usize) -> Option<SharedString> {
        let start = *self.starts.get(row)? as usize;
        let end = self.starts.get(row + 1).map_or(self.text.len(), |&next| next as usize);
        let line = self.text[start..end].trim_end_matches(['\n', '\r']);
        // Tabs have no width here.
        Some(line.replace('\t', "    ").into())
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(old: &str, new: &str) -> (String, usize) {
        let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
        let mut list = old.clone();
        let mut kept = 0;
        for change in changes(&old, &new) {
            match change {
                Change::Remove(at) => {
                    list.remove(at);
                }
                Change::Insert(at) => list.insert(at, new[at]),
                Change::Keep(at) => {
                    assert_eq!(list[at], new[at]);
                    kept += 1;
                }
            }
        }
        (list.into_iter().collect(), kept)
    }

    #[test]
    fn keeps_the_elements_in_common() {
        for (old, new, kept) in [("abc", "abc", 3), ("ac", "abc", 2), ("abc", "ac", 2), ("", "ab", 0), ("ab", "", 0), ("abc", "xbz", 1)] {
            assert_eq!(apply(old, new), (new.to_owned(), kept), "{old} to {new}");
        }
    }

    #[test]
    fn changes_lists_in_place() {
        let create = |text: &char| *text;
        for (old, new) in [("abc", "abc"), ("ac", "abc"), ("abc", "ac"), ("", "ab"), ("ab", ""), ("abc", "xbz"), ("abab", "ab"), ("abcd", "axyd")] {
            let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
            let shown = ModelRc::new(VecModel::from(old.clone()));
            let result = update_list(&shown, &old, &new, create, |_, _, new| *new);
            assert_eq!(result.iter().collect::<Vec<_>>(), new);
            assert!(result == shown, "the same model");
        }
    }

    #[test]
    fn formats_text_without_reading_marks_in_it() {
        let bold = Span { bold: true, ..Span::new("**b** <i>") };
        let link = Span { link: "https://a.com/_x_(y)".into(), code: true, ..Span::new("`a`[") };
        let text = styled(&[Span::new("# a* "), bold, link]);
        assert_eq!(i_slint_core::styled_text::get_raw_text(&text), "# a* **b** <i>`a`[");
    }

    #[test]
    fn divides_long_lines() {
        let lines = Lines::new(format!("a\r\n{}\n", "ñ".repeat(LONG_LINE + 5)).into());
        assert_eq!(lines.row_count(), 4);
        assert_eq!((lines.row_at(0), lines.row_at(3), lines.row_at(4 + LONG_LINE * 2)), (0, 1, 2));
        assert_eq!(lines.row_data(0).unwrap(), "a");
        assert_eq!(lines.row_data(1).unwrap().chars().count(), LONG_LINE);
        assert_eq!(lines.row_data(2).unwrap(), "ñ".repeat(5));
        assert_eq!(lines.row_data(3).unwrap(), "");
        assert_eq!(lines.row_data(4), None);
    }
}
