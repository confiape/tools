//! Description of a tool's screen, independent of the toolkit that draws it.
//!
//! A tool is a function that runs again after every event. It reads the value
//! of each control while adding it, computes the results and adds them too.
//! [`Ui`] keeps the values of the controls between runs.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::Error;
use crate::env::{Env, SavedFile};
use crate::tools::saved::Opener;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// Labelled multiline text, editable or not.
    #[default]
    Panel,
    /// One line with its label at the left, copy button and own error.
    Field,
    /// Short one-line input inside the options of a tool.
    Input,
    /// One-line input that takes the whole width, with its label above.
    Query,
    Segmented,
    Check,
    Select,
    Button,
    /// Button that copies `text`.
    Copy,
    /// Button that replaces the text of `target` with the clipboard.
    Paste,
    Save,
    Error,
    Success,
    Warnings,
    Note,
    Status,
    Heading,
    Table,
    FileDrop,
    Image,
    /// Page of a document in a frame with its own scrolling. It tells the pixels of
    /// its width with [`Event::Width`], and clicks "previous" and "next" with the keyboard.
    Page,
    Progress,
    /// Header that shows or hides the items that follow.
    Details,
    Bullets,
    Diff,
    Markdown,
    Grid,
    /// Cells of a sheet, only to read them. It has its own scrolling to the sides.
    Sheet,
    Clocks,
    /// Weeks of a month.
    Month,
    BigTime,
}

/// How the items of a section are placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// One item with the whole width.
    #[default]
    Single,
    /// One after another, wrapping.
    Flow,
    /// Columns of the same width, as many as fit.
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Normal,
    Muted,
    Accent,
    Danger,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    pub text: String,
    /// Text under the main one.
    pub note: String,
    /// Less important text under the note.
    pub extra: String,
    pub tone: Tone,
    pub mono: bool,
    pub bold: bool,
    /// At the right of its column, as numbers. Only in a [`Kind::Sheet`].
    pub is_right: bool,
    /// Offers a button that copies `text`.
    pub copy: bool,
    /// Shows only that button.
    pub only_copy: bool,
    /// Button instead of text: the id that its click reports.
    pub button: String,
    /// Check box instead of a button.
    pub check: Option<bool>,
    /// Bar under the text, from 0 to 1.
    pub bar: Option<f32>,
}

impl Cell {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    pub fn mono(text: impl Into<String>) -> Self {
        Self { mono: true, ..Self::new(text) }
    }

    pub fn bold(text: impl Into<String>) -> Self {
        Self { bold: true, ..Self::new(text) }
    }

    pub fn check(id: impl Into<String>, description: impl Into<String>, checked: bool) -> Self {
        Self { button: id.into(), check: Some(checked), ..Self::new(description) }
    }

    /// Only a button that copies `text`.
    pub fn copy(text: impl Into<String>) -> Self {
        Self { copy: true, only_copy: true, ..Self::new(text) }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Background of the whole row.
    pub tone: Tone,
    /// Id that pressing the row reports, or "".
    pub action: String,
    /// What pressing it does.
    pub label: String,
}

impl From<Vec<Cell>> for Row {
    fn from(cells: Vec<Cell>) -> Self {
        Self { cells, ..Self::default() }
    }
}

/// Piece of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// Highlighted, as the part of a line that changed.
    pub marked: bool,
    /// Address that a click opens, or "".
    pub link: String,
}

impl Span {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Added,
    Removed,
    /// Stands for several lines that are not shown.
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockKind {
    #[default]
    Paragraph,
    /// From 1 to 6.
    Heading(u8),
    Code,
    Rule,
    /// Its first row is the header.
    Table,
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Part of a formatted document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Block {
    pub kind: BlockKind,
    pub spans: Vec<Span>,
    /// Pixels from the left edge.
    pub left: u16,
    /// Pixels from the previous block.
    pub top: u16,
    /// Vertical bars of quotes, in pixels from the left edge.
    pub bars: Vec<f32>,
    /// Bullet or number at the left.
    pub marker: String,
    /// State of the task, when it is one.
    pub task: Option<bool>,
    pub rows: Vec<Vec<Vec<Span>>>,
    pub align: Vec<Align>,
    pub image: Option<Arc<[u8]>>,
}

/// Row of a comparison, with its numbers in each text; 0 when it is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub left: u32,
    pub right: u32,
    pub spans: Vec<Span>,
}

/// Content of a file to save, or of an image to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(Arc<str>),
    Bytes(Arc<[u8]>),
}

impl Content {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub name: String,
    pub content: Content,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub label: String,
    pub text: Arc<str>,
    /// Changes when `text` was replaced by the tool and not typed by the user.
    pub revision: u32,
    /// Placeholder, error or secondary text, depending on the kind.
    pub note: String,
    /// Result shown under a query, in the colour of `tone`.
    pub message: String,
    pub options: Vec<String>,
    pub selected: i32,
    pub checked: bool,
    pub disabled: bool,
    pub readonly: bool,
    pub invalid: bool,
    pub show_label: bool,
    /// Lines of a panel.
    pub lines: u16,
    /// Width of an input or of the labels, in pixels.
    pub width: u16,
    pub tone: Tone,
    pub icon: &'static str,
    /// From 0 to 1; negative when unknown.
    pub progress: f32,
    /// Width of a page, where 1 is the one of its frame.
    pub zoom: f32,
    /// Position of an error, in bytes, and the item that has the text. In a sheet, the column of the chosen cell.
    pub offset: Option<usize>,
    pub target: String,
    /// Columns of a table: up to 10, how they share the free width; more, a
    /// fixed width in pixels; zero, only what a button needs.
    pub columns: Vec<f32>,
    pub rows: Vec<Row>,
    pub diff: Vec<DiffLine>,
    pub blocks: Vec<Block>,
    pub file: Option<Arc<File>>,
    /// What the item asks the user for when it is pressed.
    pub pick: Pick,
}

/// Dialog of a button or of a place for files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pick {
    /// One file for a [`Kind::FileDrop`], and nothing for a button.
    #[default]
    Default,
    /// With these extensions. Without any, all of them.
    Files { extensions: &'static [&'static str], several: bool },
    Folder,
}

impl Item {
    pub fn placeholder(&mut self, text: &str) -> &mut Self {
        text.clone_into(&mut self.note);
        self
    }

    pub fn invalid(&mut self, invalid: bool) -> &mut Self {
        self.invalid = invalid;
        self
    }

    pub fn lines(&mut self, lines: u16) -> &mut Self {
        self.lines = lines;
        self
    }

    pub fn disabled(&mut self, disabled: bool) -> &mut Self {
        self.disabled = disabled;
        self
    }

    pub fn labelled(&mut self) -> &mut Self {
        self.show_label = true;
        self
    }

    pub fn message(&mut self, text: &str, tone: Tone) -> &mut Self {
        text.clone_into(&mut self.message);
        self.tone = tone;
        self
    }

    /// Marks the main button of a tool.
    pub fn main(&mut self) -> &mut Self {
        self.tone = Tone::Accent;
        self
    }

    pub fn width(&mut self, width: u16) -> &mut Self {
        self.width = width;
        self
    }

    /// Adds a button that saves the text of the panel.
    pub fn save(&mut self, name: &str) -> &mut Self {
        if !self.text.is_empty() {
            self.file = Some(Arc::new(File { name: name.into(), content: Content::Text(self.text.clone()) }));
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Section {
    pub layout: Layout,
    pub items: Vec<Item>,
}

/// Where the keyboard focus goes, with the bytes to select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    pub id: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct View {
    pub sections: Vec<Section>,
    pub focus: Option<Focus>,
    /// Run the tool again after this time even if nothing happens.
    pub refresh: Option<Duration>,
}

impl View {
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flat_map(|section| &section.items)
    }

    pub fn find(&self, id: &str) -> Option<&Item> {
        self.items().find(|item| item.id == id)
    }
}

/// File chosen or dropped by the user.
#[derive(Debug, Clone)]
pub struct Picked {
    pub name: String,
    /// Media type, or "" when unknown.
    pub mime: String,
    pub source: PickedSource,
}

#[derive(Debug, Clone)]
pub enum PickedSource {
    /// A file, or a folder that was dropped.
    Path(std::path::PathBuf),
    /// Address of a file of another Android application, and its size if known.
    Uri { uri: String, size: Option<u64> },
    Bytes(Arc<[u8]>),
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    Text(String),
    /// Text replaced by a button, such as paste or clear.
    Replace(String),
    /// Text that came from outside, such as another application. As
    /// [`Event::Replace`], but a tool must not start anything with it.
    Fill(String),
    Check(bool),
    Choose(usize),
    Click,
    File(Picked),
    /// For the items that take several files, or a folder.
    Files(Vec<Picked>),
    /// Pixels of the screen that the item has from side to side.
    Width(u32),
    /// Cell of a grid edited: row, column and text.
    Cell(usize, usize, String),
    /// Enter pressed in a cell: row and column.
    Enter(usize, usize),
    /// The file of the save button of this item was saved.
    Saved(SavedFile),
    /// Time to refresh, or the tool was just opened.
    Tick,
}

#[derive(Debug)]
enum Value {
    Text(Arc<str>, u32),
    Check(bool),
    Choice(usize),
}

pub struct Ui {
    pub env: Arc<dyn Env>,
    values: HashMap<String, Value>,
    state: Option<Box<dyn Any>>,
    event: Option<(String, Event)>,
    view: View,
    /// The items being added share a section.
    grouped: bool,
    /// What the last save button left, with the id of its item.
    saved: Option<(String, SavedFile, Opener)>,
}

/// Before the ids of the buttons for the file of a save button.
const SAVED: &str = "saved/";

/// What [`Ui::attempt`] gives to the rest of the tool.
pub type Attempt<T> = std::result::Result<T, Error>;

impl Ui {
    pub fn new(env: Arc<dyn Env>) -> Self {
        Self { env, values: HashMap::new(), state: None, event: None, view: View::default(), grouped: false, saved: None }
    }

    /// Runs the tool after an event and returns its new screen.
    pub fn run(&mut self, show: fn(&mut Ui), id: &str, event: Event) -> View {
        self.apply(id, &event);
        // The tools know nothing of the save buttons: for them, nothing happens.
        let is_own = match &event {
            Event::Saved(file) => {
                self.saved = Some((id.to_owned(), file.clone(), Opener::default()));
                true
            }
            Event::Click if id.starts_with(SAVED) => {
                self.event = Some((id[SAVED.len()..].to_owned(), Event::Click));
                if let Some((id, file, mut opener)) = self.saved.take() {
                    opener.update_with(self, std::slice::from_ref(&file));
                    self.saved = Some((id, file, opener));
                }
                true
            }
            Event::Tick => false,
            // The result is going to be another one.
            _ => {
                self.saved = None;
                false
            }
        };
        self.event = Some(if is_own { (String::new(), Event::Tick) } else { (id.to_owned(), event) });
        let mut view = self.show(show);
        if let Some((id, file, opener)) = &self.saved
            && let Some(at) = view.sections.iter().position(|section| section.items.iter().any(|item| item.id == *id && item.file.is_some()))
        {
            let mut own = Self::new(self.env.clone());
            opener.show_actions(&mut own, std::slice::from_ref(file), SAVED);
            view.sections.splice(at + 1..at + 1, own.view.sections);
        }
        view
    }

    /// Updates a control without computing the results.
    pub fn apply(&mut self, id: &str, event: &Event) {
        match event {
            Event::Text(text) => {
                let revision = self.revision(id);
                self.values.insert(id.to_owned(), Value::Text(text.as_str().into(), revision));
            }
            Event::Replace(text) | Event::Fill(text) => self.set_text(id, text),
            Event::Check(value) => {
                self.values.insert(id.to_owned(), Value::Check(*value));
            }
            Event::Choose(value) => {
                self.values.insert(id.to_owned(), Value::Choice(*value));
            }
            _ => {}
        }
    }

    fn show(&mut self, show: fn(&mut Ui)) -> View {
        show(self);
        self.event = None;
        std::mem::take(&mut self.view)
    }

    // Events and state.

    pub fn clicked(&self, id: &str) -> bool {
        matches!(&self.event, Some((at, Event::Click)) if at == id)
    }

    /// Rest of the id of a clicked button that starts with `prefix`.
    pub fn clicked_with(&self, prefix: &str) -> Option<String> {
        match &self.event {
            Some((id, Event::Click)) => id.strip_prefix(prefix).map(str::to_owned),
            _ => None,
        }
    }

    /// Text just typed by the user in this control.
    pub fn typed(&self, id: &str) -> Option<&str> {
        match &self.event {
            Some((at, Event::Text(text) | Event::Replace(text) | Event::Fill(text))) if at == id => Some(text),
            _ => None,
        }
    }

    pub fn event_of(&self, id: &str) -> Option<&Event> {
        self.event.as_ref().filter(|(at, _)| at == id).map(|(_, event)| event)
    }

    /// Whether the last event changed this control.
    pub fn changed(&self, id: &str) -> bool {
        self.event_of(id).is_some()
    }

    /// Own state of the tool. Give it back with [`Ui::keep`].
    pub fn state<T: Default + 'static>(&mut self) -> T {
        self.state.take().and_then(|state| state.downcast().ok()).map(|state| *state).unwrap_or_default()
    }

    pub fn keep<T: 'static>(&mut self, state: T) {
        self.state = Some(Box::new(state));
    }

    fn revision(&self, id: &str) -> u32 {
        match self.values.get(id) {
            Some(Value::Text(_, revision)) => *revision,
            _ => 0,
        }
    }

    pub fn text(&self, id: &str) -> Arc<str> {
        match self.values.get(id) {
            Some(Value::Text(text, _)) => text.clone(),
            _ => "".into(),
        }
    }

    /// Text of a control the first time it is shown.
    pub fn default_text(&mut self, id: &str, text: &str) {
        if !self.values.contains_key(id) {
            self.values.insert(id.to_owned(), Value::Text(text.into(), 0));
        }
    }

    /// Replaces what the user typed.
    pub fn set_text(&mut self, id: &str, text: &str) {
        let revision = self.revision(id) + 1;
        self.values.insert(id.to_owned(), Value::Text(text.into(), revision));
    }

    /// Option selected the first time a control is shown.
    pub fn default_choice(&mut self, id: &str, choice: usize) {
        if !self.values.contains_key(id) {
            self.set_choice(id, choice);
        }
    }

    pub fn set_choice(&mut self, id: &str, choice: usize) {
        self.values.insert(id.to_owned(), Value::Choice(choice));
    }

    /// Whether a control already has a value, from the user or the tool.
    pub fn has_value(&self, id: &str) -> bool {
        self.values.contains_key(id)
    }

    pub fn is_checked(&self, id: &str) -> bool {
        matches!(self.values.get(id), Some(Value::Check(true)))
    }

    pub fn set_check(&mut self, id: &str, value: bool) {
        self.values.insert(id.to_owned(), Value::Check(value));
    }

    pub fn choice(&self, id: &str) -> usize {
        match self.values.get(id) {
            Some(Value::Choice(choice)) => *choice,
            _ => 0,
        }
    }

    pub fn focus(&mut self, id: &str, start: usize, end: usize) {
        self.view.focus = Some(Focus { id: id.into(), start, end });
    }

    pub fn refresh_after(&mut self, time: Duration) {
        self.view.refresh = Some(self.view.refresh.map_or(time, |known| known.min(time)));
    }

    // Layout.

    pub fn add(&mut self, item: Item) -> &mut Item {
        if !self.grouped {
            self.view.sections.push(Section::default());
        }
        let section = self.view.sections.last_mut().expect("there is a section");
        section.items.push(item);
        section.items.last_mut().expect("just added")
    }

    pub fn group<R>(&mut self, layout: Layout, content: impl FnOnce(&mut Self) -> R) -> R {
        self.view.sections.push(Section { layout, items: Vec::new() });
        self.grouped = true;
        let result = content(self);
        self.grouped = false;
        if self.view.sections.last().is_some_and(|section| section.items.is_empty()) {
            self.view.sections.pop();
        }
        result
    }

    /// Options, one after another.
    pub fn flow<R>(&mut self, content: impl FnOnce(&mut Self) -> R) -> R {
        self.group(Layout::Flow, content)
    }

    /// Panels side by side when there is room.
    pub fn split<R>(&mut self, content: impl FnOnce(&mut Self) -> R) -> R {
        self.group(Layout::Split, content)
    }

    // Controls.

    pub fn segmented(&mut self, id: &str, label: &str, options: &[&str]) -> usize {
        self.segmented_item(id, label, options);
        self.choice(id)
    }

    /// Same, with the label visible.
    pub fn labelled(&mut self, id: &str, label: &str, options: &[&str]) -> usize {
        self.segmented_item(id, label, options).show_label = true;
        self.choice(id)
    }

    fn segmented_item(&mut self, id: &str, label: &str, options: &[&str]) -> &mut Item {
        let selected = self.choice(id) as i32;
        self.add(Item { kind: Kind::Segmented, id: id.into(), label: label.into(), options: strings(options), selected, ..Item::default() })
    }

    pub fn select(&mut self, id: &str, label: &str, options: &[&str]) -> usize {
        let selected = self.choice(id);
        self.add(Item { kind: Kind::Select, id: id.into(), label: label.into(), options: strings(options), selected: selected as i32, ..Item::default() });
        selected
    }

    pub fn check(&mut self, id: &str, label: &str, default: bool) -> bool {
        self.check_if(id, label, default, true)
    }

    pub fn check_if(&mut self, id: &str, label: &str, default: bool, enabled: bool) -> bool {
        let checked = match self.values.get(id) {
            Some(Value::Check(value)) => *value,
            _ => default,
        };
        self.add(Item { kind: Kind::Check, id: id.into(), label: label.into(), checked, disabled: !enabled, ..Item::default() });
        checked
    }

    pub fn button(&mut self, id: &str, label: &str, icon: &'static str) -> &mut Item {
        self.add(Item { kind: Kind::Button, id: id.into(), label: label.into(), icon, ..Item::default() })
    }

    fn typed_item(&self, kind: Kind, id: &str, label: &str) -> Item {
        Item { kind, id: id.into(), label: label.into(), text: self.text(id), revision: self.revision(id), lines: 10, ..Item::default() }
    }

    /// Editable multiline text.
    pub fn panel(&mut self, id: &str, label: &str) -> &mut Item {
        let item = self.typed_item(Kind::Panel, id, label);
        self.add(item)
    }

    pub fn output(&mut self, label: &str, text: impl Into<Arc<str>>) -> &mut Item {
        self.add(Item { kind: Kind::Panel, id: format!("out:{label}"), label: label.into(), text: text.into(), readonly: true, lines: 10, ..Item::default() })
    }

    pub fn field(&mut self, id: &str, label: &str, error: Option<&Error>) -> &mut Item {
        let mut item = self.typed_item(Kind::Field, id, label);
        item.note = error.map(|error| error.message.clone()).unwrap_or_default();
        item.invalid = error.is_some();
        self.add(item)
    }

    /// Short input with its label at the left. Without a width, it takes the whole line.
    pub fn input(&mut self, id: &str, label: &str, width: u16) -> &mut Item {
        let mut item = self.typed_item(Kind::Input, id, label);
        item.show_label = width > 0;
        item.width = width;
        self.add(item)
    }

    pub fn query(&mut self, id: &str, label: &str) -> &mut Item {
        let item = self.typed_item(Kind::Query, id, label);
        self.add(item)
    }

    // Messages.

    fn message(&mut self, kind: Kind, id: &str, text: &str) -> &mut Item {
        self.add(Item { kind, id: id.into(), text: text.into(), ..Item::default() })
    }

    /// Error box. With a position, offers a button that goes to it in `target`.
    pub fn error(&mut self, error: &Error, target: &str) -> &mut Item {
        let item = self.message(Kind::Error, "error", &error.message);
        if !target.is_empty() {
            item.offset = error.offset;
            item.target = target.into();
        }
        item
    }

    pub fn success(&mut self, text: &str) {
        self.message(Kind::Success, "success", text);
    }

    pub fn warnings(&mut self, messages: Vec<String>) {
        self.warnings_titled("Avisos", messages);
    }

    pub fn warnings_titled(&mut self, title: &str, mut messages: Vec<String>) {
        const LIMIT: usize = 20;
        if messages.is_empty() {
            return;
        }
        if messages.len() > LIMIT {
            let extra = messages.len() - LIMIT;
            messages.truncate(LIMIT);
            messages.push(format!("Y {extra} más."));
        }
        self.add(Item { kind: Kind::Warnings, id: format!("warnings:{title}"), label: title.into(), options: messages, ..Item::default() });
    }

    pub fn note(&mut self, text: &str) {
        if !text.is_empty() {
            self.message(Kind::Note, "note", text);
        }
    }

    pub fn status(&mut self, text: &str) {
        self.message(Kind::Status, "status", text);
    }

    pub fn heading(&mut self, text: &str) {
        self.message(Kind::Heading, text, text);
    }

    pub fn bullets(&mut self, items: &[&str]) {
        self.add(Item { kind: Kind::Bullets, id: "bullets".into(), options: strings(items), ..Item::default() });
    }

    /// Returns whether it is open. Add its content after it.
    pub fn details(&mut self, id: &str, label: &str) -> bool {
        let checked = self.is_checked(id);
        self.add(Item { kind: Kind::Details, id: id.into(), label: label.into(), checked, ..Item::default() });
        checked
    }

    pub fn table(&mut self, id: &str, header: &[&str], columns: &[f32], rows: Vec<Row>) -> &mut Item {
        self.add(Item { kind: Kind::Table, id: id.into(), options: strings(header), columns: columns.to_vec(), rows, ..Item::default() })
    }

    pub fn diff(&mut self, lines: Vec<DiffLine>) {
        self.add(Item { kind: Kind::Diff, id: "diff".into(), diff: lines, ..Item::default() });
    }

    /// Table with editable cells. Besides the events of its cells, it gives
    /// clicks of "remove-row:N" and "remove-column:N", and choices of "align:N".
    /// Change `revision` when the text of the cells does not come from the user.
    pub fn grid(&mut self, id: &str, rows: &[Vec<String>], options: &[&str], chosen: Vec<f32>, revision: u32) {
        let rows = rows.iter().map(|row| Row::from(row.iter().map(Cell::new).collect::<Vec<_>>())).collect();
        self.add(Item { kind: Kind::Grid, id: id.into(), rows, options: strings(options), columns: chosen, revision, ..Item::default() });
    }

    /// Cells with the letters of their columns above and the label of each row at its left. `widths` are
    /// pixels. Pressing a cell gives a click of its button. `chosen` is the row and the column of the one
    /// that is highlighted and has to be seen.
    pub fn sheet(&mut self, id: &str, label: &str, header: Vec<String>, widths: Vec<f32>, rows: Vec<Row>, chosen: Option<(usize, usize)>) {
        let (selected, offset) = (chosen.map_or(-1, |place| place.0 as i32), chosen.map(|place| place.1));
        self.add(Item { kind: Kind::Sheet, id: id.into(), label: label.into(), options: header, columns: widths, rows, selected, offset, ..Item::default() });
    }

    /// Formatted document. Links give clicks of "link:ADDRESS", and the focus
    /// goes to a block by its position.
    pub fn document(&mut self, id: &str, label: &str, blocks: Vec<Block>) {
        self.add(Item { kind: Kind::Markdown, id: id.into(), label: label.into(), blocks, ..Item::default() });
    }

    /// List with a place, a time and a button in each row.
    pub fn clocks(&mut self, id: &str, rows: Vec<Row>) {
        self.add(Item { kind: Kind::Clocks, id: id.into(), rows, ..Item::default() });
    }

    /// Month with a row per week. Its days have their whole description in the note, today is in
    /// bold and the holidays have a tone. The cells without text are out of the month.
    pub fn month(&mut self, id: &str, title: &str, days: &[&str], weeks: Vec<Row>) {
        self.add(Item { kind: Kind::Month, id: id.into(), label: title.into(), options: strings(days), rows: weeks, ..Item::default() });
    }

    /// Time in big digits.
    pub fn big_time(&mut self, label: &str, text: &str, tone: Tone) {
        self.add(Item { kind: Kind::BigTime, id: "time".into(), label: label.into(), text: text.into(), tone, ..Item::default() });
    }

    /// From 0 to 1; negative when unknown.
    pub fn progress(&mut self, label: &str, value: f32) {
        self.add(Item { kind: Kind::Progress, id: "progress".into(), label: label.into(), progress: value, ..Item::default() });
    }

    /// Button that copies a text.
    pub fn copy_button(&mut self, id: &str, label: &str, text: impl Into<Arc<str>>) {
        self.add(Item { kind: Kind::Copy, id: id.into(), label: label.into(), text: text.into(), ..Item::default() });
    }

    pub fn paste_button(&mut self, target: &str, label: &str) -> &mut Item {
        self.add(Item { kind: Kind::Paste, id: format!("paste:{target}"), label: label.into(), target: target.into(), ..Item::default() })
    }

    pub fn file_drop(&mut self, id: &str, label: &str) {
        self.add(Item { kind: Kind::FileDrop, id: id.into(), label: label.into(), ..Item::default() });
    }

    /// Place for files, which come as [`Event::Files`].
    pub fn files_drop(&mut self, id: &str, label: &str, extensions: &'static [&'static str], several: bool) {
        self.add(Item { kind: Kind::FileDrop, id: id.into(), label: label.into(), pick: Pick::Files { extensions, several }, ..Item::default() });
    }

    /// Place for a folder, which comes as [`Event::Files`].
    pub fn folder_drop(&mut self, id: &str, label: &str) {
        self.add(Item { kind: Kind::FileDrop, id: id.into(), label: label.into(), pick: Pick::Folder, ..Item::default() });
    }

    /// Button that asks for a folder, which comes as [`Event::Files`].
    pub fn pick_folder(&mut self, id: &str, label: &str) -> &mut Item {
        self.add(Item { kind: Kind::Button, id: id.into(), label: label.into(), icon: "folder", pick: Pick::Folder, ..Item::default() })
    }

    /// Files that were just chosen with an item.
    pub fn picked(&self, id: &str) -> Option<Vec<Picked>> {
        match self.event_of(id) {
            Some(Event::Files(files)) => Some(files.clone()),
            _ => None,
        }
    }

    pub fn save(&mut self, label: &str, name: &str, content: Content) -> &mut Item {
        let file = Some(Arc::new(File { name: name.into(), content }));
        self.add(Item { kind: Kind::Save, id: format!("save:{name}"), label: label.into(), file, ..Item::default() })
    }

    /// With a width, it takes at most that and does not tell its size.
    pub fn image(&mut self, extension: &str, bytes: Arc<[u8]>) -> &mut Item {
        let file = Some(Arc::new(File { name: extension.into(), content: Content::Bytes(bytes) }));
        self.add(Item { kind: Kind::Image, id: "image".into(), file, ..Item::default() })
    }

    /// Without an image yet, it shows the message of the item. Another `revision` goes to its start.
    pub fn page(&mut self, id: &str, label: &str, png: Option<Arc<[u8]>>, zoom: f32, revision: u32) -> &mut Item {
        let file = png.map(|bytes| Arc::new(File { name: "png".into(), content: Content::Bytes(bytes) }));
        self.add(Item { kind: Kind::Page, id: id.into(), label: label.into(), file, zoom, revision, ..Item::default() })
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|&item| item.to_owned()).collect()
}

/// Drives a tool without a user interface, for tests.
#[cfg(test)]
pub struct Driver {
    pub ui: Ui,
    show: fn(&mut Ui),
    pub view: View,
}

#[cfg(test)]
impl Driver {
    pub fn new(show: fn(&mut Ui)) -> Self {
        Self::with(Arc::new(crate::env::NoEnv), show)
    }

    pub fn with(env: Arc<dyn Env>, show: fn(&mut Ui)) -> Self {
        let mut ui = Ui::new(env);
        let view = ui.run(show, "", Event::Tick);
        Self { ui, show, view }
    }

    pub fn send(&mut self, id: &str, event: Event) -> &mut Self {
        assert!(id.is_empty() || self.has(id), "«{id}» is not on the screen");
        self.view = self.ui.run(self.show, id, event);
        self
    }

    fn has(&self, id: &str) -> bool {
        self.view.items().any(|item| item.id == id || item.rows.iter().flat_map(|row| &row.cells).any(|cell| cell.button == id))
    }

    pub fn type_in(&mut self, id: &str, text: &str) -> &mut Self {
        self.send(id, Event::Text(text.into()))
    }

    pub fn choose(&mut self, id: &str, choice: usize) -> &mut Self {
        self.send(id, Event::Choose(choice))
    }

    pub fn check(&mut self, id: &str, value: bool) -> &mut Self {
        self.send(id, Event::Check(value))
    }

    pub fn click(&mut self, id: &str) -> &mut Self {
        self.send(id, Event::Click)
    }

    /// Click in something that is not an item, such as a link of a document.
    pub fn press(&mut self, id: &str) -> &mut Self {
        self.view = self.ui.run(self.show, id, Event::Click);
        self
    }

    pub fn output(&self, label: &str) -> &str {
        &self.view.find(&format!("out:{label}")).unwrap_or_else(|| panic!("no output «{label}»")).text
    }

    pub fn error(&self) -> Option<&str> {
        self.view.find("error").map(|item| &*item.text)
    }
}
