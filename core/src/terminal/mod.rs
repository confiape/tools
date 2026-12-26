//! Uses a tool without a window, for the program `tools`.
//!
//! Every control of the screen is an option with its id as name, so a new control is also a new
//! option. What the screen does not tell is in [`catalog`]. Scripts depend on the names of the
//! options and of their values: a test fails when one changes.

mod catalog;

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::Arc;

pub use catalog::{LEFT_OUT, TOOLS, find, missing};

use crate::env::NoEnv;
use crate::registry::Tool;
use crate::tools::slug::{self, slugify};
use crate::ui::{Event, Item, Kind, Picked, PickedSource, Ui, View};

pub struct Terminal {
    pub tool: Tool,
    input: Input,
    output: Output,
    /// Section to open and button that gives the result, in the tools that wait for one.
    run: Option<(&'static str, &'static str)>,
    /// Items that go to the error output, besides the errors and the warnings.
    notices: &'static [&'static str],
    /// Controls that only change what is seen on the screen.
    hidden: &'static [&'static str],
    /// Values of a control, when the ones that come from its labels are not good.
    names: &'static [(&'static str, &'static [&'static str])],
    /// Inputs that only take a number, with its most digits.
    numbers: &'static [(&'static str, usize)],
}

/// Items that take the content of the file or of the standard input.
enum Input {
    /// The first one on the screen, which depends on the options.
    First(&'static [&'static str]),
    /// Each one takes a file.
    Each(&'static [&'static str]),
    /// Every item shows the same content in its own way, and has a name for `--from` and `--to`.
    Views(&'static [(&'static str, &'static str)]),
}

enum Output {
    /// The first one on the screen, by the start of its id. A table brings the ones that follow.
    Items(&'static [&'static str]),
    /// A row of the tables, by its first cell.
    Rows { option: &'static str, label: &'static str },
}

const FROM: &str = "from";
const TO: &str = "to";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Setting {
    Choose(usize),
    Check(bool),
    Text(String),
}

impl Setting {
    fn event(&self) -> Event {
        match self {
            Self::Choose(value) => Event::Choose(*value),
            Self::Check(value) => Event::Check(*value),
            Self::Text(text) => Event::Text(text.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Takes {
    /// Names of the values, and the one it has if nothing is said.
    Choice(Vec<String>, Option<usize>),
    Check(bool),
    Text { default: String, digits: Option<usize>, is_input: bool },
}

/// Option of the command line.
#[derive(Debug, Clone)]
struct Control {
    id: String,
    /// They may depend on the other options.
    labels: Vec<String>,
    takes: Takes,
    /// Other options that make it appear.
    needs: String,
    /// Not on the screen: it says which part of it is the input or the result.
    is_own: bool,
}

impl Control {
    fn own(id: &str, label: &str, values: Vec<String>, default: Option<usize>) -> Self {
        Self { id: id.into(), labels: vec![label.into()], takes: Takes::Choice(values, default), needs: String::new(), is_own: true }
    }

    /// As it is written in the command line.
    fn written(&self, setting: &Setting) -> String {
        match (setting, &self.takes) {
            (Setting::Choose(at), Takes::Choice(values, _)) => format!("--{} {}", self.id, values[*at]),
            (Setting::Check(false), _) => format!("--no-{}", self.id),
            _ => format!("--{}", self.id),
        }
    }
}

/// The options that were given, with the id of their controls.
type Settings = Vec<(String, Setting)>;

#[derive(Debug)]
pub enum Command {
    Help,
    Run(Request),
}

/// What the command line asks for.
#[derive(Debug)]
pub struct Request {
    settings: Settings,
    files: Vec<OsString>,
}

/// Tool with its options, waiting for its content.
pub struct Session {
    terminal: &'static Terminal,
    ui: Ui,
    view: View,
    /// Items to fill, each with its file, or "-" for the standard input.
    sources: Vec<(String, OsString)>,
    /// Item of the input.
    from: String,
    /// Item or row with the result, when an option chooses it.
    to: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    /// None when it failed: the messages say why.
    pub output: Option<Vec<u8>>,
    pub messages: Vec<String>,
}

/// Name of a value: "Coma (,)" is `coma`.
fn value_name(label: &str) -> String {
    let label = label.split_once(" (").map_or(label, |(start, _)| start);
    slugify(label, slug::Options { separator: '-', lowercase: true, unicode: false, unique: false, max_length: 0 })
}

impl Terminal {
    /// The screen after opening the tool.
    fn open(&self) -> (Ui, View) {
        let mut ui = Ui::new(Arc::new(NoEnv));
        let mut view = ui.run(self.tool.show, "", Event::Tick);
        if let Some((section, _)) = self.run {
            view = ui.run(self.tool.show, section, Event::Check(true));
        }
        (ui, view)
    }

    fn inputs(&self) -> Vec<&'static str> {
        match self.input {
            Input::First(ids) | Input::Each(ids) => ids.to_vec(),
            Input::Views(views) => views.iter().map(|&(_, id)| id).collect(),
        }
    }

    fn control(&self, item: &Item) -> Option<Control> {
        let takes = match item.kind {
            Kind::Segmented | Kind::Select => {
                let names = match self.names.iter().find(|(id, _)| *id == item.id) {
                    Some((_, names)) => names.iter().map(|&name| name.to_owned()).collect(),
                    None => item.options.iter().map(|label| value_name(label)).collect(),
                };
                Takes::Choice(names, Some(item.selected as usize))
            }
            Kind::Check => Takes::Check(item.checked),
            Kind::Panel | Kind::Field | Kind::Input | Kind::Query if !item.readonly => Takes::Text {
                default: item.text.to_string(),
                digits: self.numbers.iter().find(|(id, _)| *id == item.id).map(|&(_, digits)| digits),
                is_input: self.inputs().contains(&item.id.as_str()),
            },
            _ => return None,
        };
        let is_hidden = self.hidden.contains(&item.id.as_str());
        (!is_hidden).then(|| Control { id: item.id.clone(), labels: vec![item.label.clone()], takes, needs: String::new(), is_own: false })
    }

    /// Every option. Some controls are only there with a value of another one, so it tries them all.
    fn controls(&self) -> Vec<Control> {
        let mut found = Vec::<Control>::new();
        if let Input::Views(views) = self.input {
            let names = || views.iter().map(|&(name, _)| name.to_owned()).collect();
            found.push(Control::own(FROM, "Qué es la entrada", names(), Some(0)));
            found.push(Control::own(TO, "Resultado; si falta, hex, o texto cuando la entrada no lo es", names(), None));
        }
        if let Output::Rows { option, label } = self.output {
            let (_, view) = self.open();
            let rows = view.items().flat_map(|item| &item.rows).map(|row| value_name(&row.cells[0].text)).collect();
            found.push(Control::own(option, label, rows, None));
        }
        let mut pending = vec![Settings::new()];
        while let Some(settings) = pending.pop() {
            let (mut ui, mut view) = self.open();
            for (id, setting) in &settings {
                view = ui.run(self.tool.show, id, setting.event());
            }
            let here: Vec<Control> = view.items().filter_map(|item| self.control(item)).collect();
            let mut is_new = settings.is_empty();
            for control in &here {
                if let Some(known) = found.iter_mut().find(|known| known.id == control.id) {
                    if !known.labels.contains(&control.labels[0]) {
                        known.labels.push(control.labels[0].clone());
                    }
                    continue;
                }
                is_new = true;
                let needs: Vec<String> =
                    settings.iter().filter_map(|(id, setting)| found.iter().find(|known| known.id == *id).map(|known| known.written(setting))).collect();
                found.push(Control { needs: needs.join(" "), ..control.clone() });
            }
            if !is_new {
                continue;
            }
            for control in here.iter().rev() {
                let others: Vec<Setting> = match &control.takes {
                    Takes::Choice(values, now) => (0..values.len()).filter(|at| Some(*at) != *now).map(Setting::Choose).rev().collect(),
                    Takes::Check(now) => vec![Setting::Check(!now)],
                    Takes::Text { .. } => continue,
                };
                for setting in others {
                    let mut next = settings.clone();
                    next.retain(|(id, _)| *id != control.id);
                    next.push((control.id.clone(), setting));
                    pending.push(next);
                }
            }
        }
        found
    }

    pub fn help(&self) -> String {
        let Tool { id, name, description, .. } = self.tool;
        let (files, input) = match self.input {
            Input::Each(_) => ("ORIGINAL NUEVO", "Uno de los dos puede ser -, que es la entrada estándar."),
            _ => ("[ARCHIVO]", "Sin ARCHIVO, o con -, lee la entrada estándar."),
        };
        let mut out = format!("{name}: {description}\n\nUso: tools {id} [opciones] {files}\n{input}\n\nOpciones:\n");
        let mut line = |option: &str, text: &str| out.push_str(&format!("  {option:<24} {text}\n"));
        for control in self.controls() {
            let label = control.labels.join(" / ");
            let needs = if control.needs.is_empty() { String::new() } else { format!(" (con {})", control.needs) };
            let id = &control.id;
            match &control.takes {
                Takes::Choice(values, default) => {
                    let values: Vec<String> =
                        values.iter().enumerate().map(|(at, value)| if Some(at) == *default { format!("{value} (por defecto)") } else { value.clone() }).collect();
                    line(&format!("--{id} VALOR"), &format!("{label}: {}{needs}", values.join(", ")));
                }
                Takes::Check(false) => line(&format!("--{id}"), &format!("{label}{needs}")),
                Takes::Check(true) => line(&format!("--no-{id}"), &format!("Sin «{label}», que viene activado{needs}")),
                Takes::Text { is_input: true, .. } => line(&format!("--{id} TEXTO"), &format!("{label}, en lugar de leer un archivo{needs}")),
                Takes::Text { default, digits, .. } => {
                    let default = if default.is_empty() { String::new() } else { format!(" (por defecto, {default})") };
                    line(&format!("--{id} {}", if digits.is_some() { "NÚMERO" } else { "TEXTO" }), &format!("{label}{default}{needs}"));
                }
            }
        }
        line("--help", "Esta ayuda");
        out
    }

    /// Understands what follows the name of the tool. The error is for whoever wrote it.
    pub fn parse(&self, arguments: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
        let controls = self.controls();
        let mut request = Request { settings: Vec::new(), files: Vec::new() };
        let mut only_files = false;
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            if only_files || argument == "-" || !argument.as_encoded_bytes().starts_with(b"-") {
                request.files.push(argument);
                continue;
            }
            if argument == "--" {
                only_files = true;
                continue;
            }
            let argument = into_text(argument)?;
            if argument == "--help" || argument == "-h" {
                return Ok(Command::Help);
            }
            let (option, value) = argument.split_once('=').map_or((argument.as_str(), None), |(option, value)| (option, Some(value.to_owned())));
            let name = option.strip_prefix("--").unwrap_or_default();
            let known = |id: &str| controls.iter().find(|control| control.id == id);
            let denied = name.strip_prefix("no-").and_then(known).filter(|control| matches!(control.takes, Takes::Check(_)));
            let control = known(name).or(denied).ok_or_else(|| format!("no existe la opción «{option}»"))?;
            if request.settings.iter().any(|(id, _)| *id == control.id) {
                return Err(format!("la opción «--{}» está repetida", control.id));
            }
            let setting = if let Takes::Check(_) = control.takes {
                if value.is_some() {
                    return Err(format!("«{option}» no lleva un valor. Existen «--{0}» y «--no-{0}»", control.id));
                }
                Setting::Check(known(name).is_some())
            } else {
                let value = match value {
                    Some(value) => value,
                    None => into_text(arguments.next().ok_or_else(|| format!("falta el valor de «{option}»"))?)?,
                };
                control.read(value)?
            };
            request.settings.push((control.id.clone(), setting));
        }
        Ok(Command::Run(request))
    }

    /// Puts the options in the screen. The error is for whoever wrote them.
    pub fn prepare(&'static self, request: Request) -> Result<Session, String> {
        let controls = self.controls();
        let control = |id: &str| controls.iter().find(|control| control.id == id).expect("it was found while parsing");
        let (own, mut pending): (Settings, Settings) = request.settings.into_iter().partition(|(id, _)| control(id).is_own);
        let choice = |id: &str| own.iter().find_map(|(known, setting)| if let Setting::Choose(at) = setting && known == id { Some(*at) } else { None });
        let given: Vec<String> = pending.iter().map(|(id, _)| id.clone()).collect();

        let (mut ui, mut view) = self.open();
        // One option can bring the control of another one, in any order.
        while let Some(at) = pending.iter().position(|(id, _)| is_enabled(&view, id)) {
            let (id, setting) = pending.remove(at);
            view = ui.run(self.tool.show, &id, setting.event());
        }
        if let Some(id) = given.iter().find(|id| !is_enabled(&view, id)) {
            let needs = &control(id).needs;
            let needs = if needs.is_empty() { String::new() } else { format!(". Necesita «{needs}»") };
            return Err(format!("«--{id}» no sirve con las demás opciones{needs}"));
        }

        let is_given = |id: &str| given.iter().any(|known| known == id);
        let mut to = None;
        let inputs = match self.input {
            Input::Each(ids) => ids.to_vec(),
            Input::First(ids) => ids.iter().copied().filter(|id| view.find(id).is_some()).take(1).collect(),
            Input::Views(views) => {
                let typed: Vec<usize> = (0..views.len()).filter(|&at| is_given(views[at].1)).collect();
                if typed.len() > 1 || (typed.len() == 1 && choice(FROM).is_some()) {
                    return Err("la entrada está dos veces en las opciones".into());
                }
                let from = typed.first().copied().or(choice(FROM)).unwrap_or(0);
                let result = choice(TO).unwrap_or(usize::from(from == 0));
                if result == from {
                    return Err(format!("la entrada y el resultado son lo mismo: {}", views[from].0));
                }
                to = Some(views[result].1.to_owned());
                vec![views[from].1]
            }
        };
        if let Output::Rows { option, .. } = self.output {
            let Takes::Choice(names, _) = &control(option).takes else { unreachable!("it is a choice") };
            let at = choice(option).ok_or_else(|| format!("falta «--{option}», que puede ser: {}", names.join(", ")))?;
            to = Some(names[at].clone());
        }

        let empty: Vec<&str> = inputs.iter().copied().filter(|id| !is_given(id)).collect();
        let mut files = request.files;
        if let Some(extra) = files.get(empty.len()) {
            return Err(format!("sobra «{}»", extra.display()));
        }
        if files.is_empty() && empty.len() == 1 {
            files.push("-".into());
        }
        if files.len() < empty.len() {
            return Err(format!("faltan archivos: son {}, y uno puede ser -, la entrada estándar", empty.len()));
        }
        if files.iter().filter(|file| *file == "-").count() > 1 {
            return Err("la entrada estándar solo se puede leer una vez".into());
        }
        let sources = empty.into_iter().map(str::to_owned).zip(files).collect();
        Ok(Session { terminal: self, ui, view, sources, from: inputs[0].to_owned(), to })
    }
}

impl Control {
    fn read(&self, value: String) -> Result<Setting, String> {
        match &self.takes {
            Takes::Choice(values, _) => match values.iter().position(|known| *known == value) {
                Some(at) => Ok(Setting::Choose(at)),
                None => Err(format!("«{value}» no es un valor de «--{}». Puede ser: {}", self.id, values.join(", "))),
            },
            Takes::Text { digits: Some(digits), .. } if value.is_empty() || value.len() > *digits || !value.bytes().all(|byte| byte.is_ascii_digit()) => {
                Err(format!("«{value}» no es un valor de «--{}». Es un número de hasta {digits} cifras", self.id))
            }
            _ => Ok(Setting::Text(value)),
        }
    }
}

fn is_enabled(view: &View, id: &str) -> bool {
    view.find(id).is_some_and(|item| !item.disabled)
}

fn into_text(argument: OsString) -> Result<String, String> {
    argument.into_string().map_err(|argument| format!("«{}» no es texto UTF-8", argument.display()))
}

impl Session {
    /// Files to read, in the order of [`Session::finish`]. "-" is the standard input.
    pub fn files(&self) -> impl Iterator<Item = &OsStr> {
        self.sources.iter().map(|(_, file)| file.as_os_str())
    }

    pub fn finish(mut self, contents: Vec<Vec<u8>>) -> Outcome {
        let show = self.terminal.tool.show;
        let failed = |message: String| Outcome { output: None, messages: vec![message] };
        for ((id, file), bytes) in std::mem::take(&mut self.sources).into_iter().zip(contents) {
            let event = if self.view.find(&id).is_some_and(|item| item.kind == Kind::FileDrop) {
                let name = Path::new(&file).file_name().unwrap_or(&file).to_string_lossy().into_owned();
                Event::File(Picked { name, mime: String::new(), source: PickedSource::Bytes(bytes.into()) })
            } else {
                match decode(bytes, self.terminal.tool.category == "encoding") {
                    Some(text) => Event::Text(text),
                    None if file == "-" => return failed("la entrada no es texto UTF-8".into()),
                    None => return failed(format!("«{}» no es texto UTF-8", file.display())),
                }
            };
            self.view = self.ui.run(show, &id, event);
        }
        if let Some((_, button)) = self.terminal.run {
            if !is_enabled(&self.view, button) {
                return failed("la entrada está vacía".into());
            }
            self.view = self.ui.run(show, button, Event::Click);
        }
        self.outcome()
    }

    fn outcome(&self) -> Outcome {
        let mut has_failed = false;
        let mut messages = Vec::new();
        for item in self.view.items() {
            match item.kind {
                Kind::Error if self.is_about_other_view() => {}
                Kind::Error => {
                    has_failed = true;
                    messages.push(item.text.to_string());
                }
                // It says what the input lacks.
                Kind::Note if item.invalid => {
                    has_failed = true;
                    messages.push(item.text.to_string());
                }
                Kind::Warnings => messages.extend(item.options.iter().map(|message| format!("aviso: {message}"))),
                _ if self.terminal.notices.contains(&item.id.as_str()) => {
                    messages.extend((!item.text.is_empty()).then(|| format!("aviso: {}", item.text)));
                    messages.extend(item.rows.iter().map(|row| row.cells.iter().map(|cell| cell.text.as_str()).collect::<Vec<_>>().join(" ")));
                }
                _ => {}
            }
        }
        Outcome { output: (!has_failed).then(|| self.output()), messages }
    }

    /// With several views, bytes that are not text only matter to whoever asks for text.
    fn is_about_other_view(&self) -> bool {
        matches!(self.terminal.input, Input::Views(_)) && self.to.as_deref() != Some("text") && self.view.find(&self.from).is_some_and(|item| !item.invalid)
    }

    fn output(&self) -> Vec<u8> {
        let items = match (&self.terminal.output, &self.to) {
            (Output::Rows { .. }, Some(name)) => {
                let mut rows = self.view.items().flat_map(|item| &item.rows);
                return line(rows.find(|row| value_name(&row.cells[0].text) == *name).map_or("", |row| &row.cells[1].text));
            }
            (_, Some(id)) => return line(self.view.find(id).map_or("", |item| &item.text)),
            (Output::Items(items), None) => *items,
            (Output::Rows { .. }, None) => unreachable!("the row was asked for"),
        };
        let Some(item) = items.iter().find_map(|start| self.view.items().find(|item| item.id.starts_with(start))) else {
            return Vec::new();
        };
        match (item.kind, &item.file) {
            (Kind::Save, Some(file)) => file.content.bytes().to_vec(),
            (Kind::Table, _) => line(&self.view.items().filter(|item| item.kind == Kind::Table).map(tabulate).collect::<Vec<_>>().join("\n")),
            _ => line(&item.text),
        }
    }
}

/// A result always ends its line, as other programs do.
fn line(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    out
}

/// One line per row, with tabs. The characters that would break it are escaped.
fn tabulate(table: &Item) -> String {
    let escape = |text: &str| text.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r");
    let header = table.options.iter().filter(|name| !name.is_empty()).map(|name| escape(name)).collect::<Vec<_>>();
    let rows = table.rows.iter().map(|row| {
        let shown = row.cells.iter().filter(|cell| !cell.only_copy);
        shown.flat_map(|cell| [&cell.text, &cell.note]).enumerate().filter(|(at, text)| at % 2 == 0 || !text.is_empty()).map(|(_, text)| escape(text)).collect()
    });
    let lines = (!header.is_empty()).then_some(header).into_iter().chain(rows);
    lines.map(|cells: Vec<String>| cells.join("\t") + "\n").collect()
}

/// In the tools that encode, every byte counts. The others also take what Windows writes: UTF-8 with
/// a mark at the start, and the UTF-16 of `>` in its old PowerShell.
fn decode(bytes: Vec<u8>, is_exact: bool) -> Option<String> {
    match bytes.as_slice() {
        [0xef, 0xbb, 0xbf, rest @ ..] if !is_exact => String::from_utf8(rest.to_vec()).ok(),
        [0xff, 0xfe, rest @ ..] if !is_exact => {
            let (pairs, rest) = rest.as_chunks::<2>();
            let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
            rest.is_empty().then(|| String::from_utf16(&units).ok()).flatten()
        }
        _ => String::from_utf8(bytes).ok(),
    }
}

#[cfg(test)]
mod tests;
