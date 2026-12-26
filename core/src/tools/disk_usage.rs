//! Tells what takes the space of a folder, and sends to the trash what the user chooses.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::env::SavedFile;
use crate::error::Error;
use crate::files::usage::{self, File, Listing, Usage};
use crate::files::work::{Outcome, State as WorkState, Work};
use crate::files::{disk, trash};
use crate::tools::file_panel::{MAX_ROWS, count, show_progress, size};
use crate::ui::{Cell, PickedSource, Row, Tone, Ui};

const REFRESH: Duration = Duration::from_millis(50);
const KEPT: &str = "Van a la papelera del sistema. El espacio no se libera hasta que la vacíes.";

/// Something that another thread is finding out.
struct Pending<T> {
    work: Option<Work>,
    found: Arc<Mutex<Option<T>>>,
}

impl<T: Send + 'static> Pending<T> {
    /// `start` runs it, and gives what it finds to the function that it receives.
    fn new(start: impl FnOnce(Box<dyn FnOnce(T) + Send>) -> Work) -> Self {
        let found = Arc::new(Mutex::new(None));
        let own = found.clone();
        let work = start(Box::new(move |value| *own.lock().unwrap_or_else(PoisonError::into_inner) = Some(value)));
        Self { work: Some(work), found }
    }

    fn label(&self) -> (f32, String) {
        match self.work.as_ref().map(Work::state) {
            Some(WorkState::Running(part, label)) => (part, label),
            _ => (1.0, String::new()),
        }
    }

    /// What it found, once, or why it could not even start.
    fn take(pending: &mut Option<Self>) -> Option<Result<T, String>> {
        let this = pending.as_mut()?;
        let result = Work::take_result(&mut this.work)?;
        let found = this.found.lock().unwrap_or_else(PoisonError::into_inner).take();
        *pending = None;
        Some(match (found, result) {
            (Some(found), _) => Ok(found),
            (None, Err(error)) => Err(error),
            (None, Ok(_)) => Err("No terminó".into()),
        })
    }
}

#[derive(Clone)]
enum Place {
    Folder(usize),
    File(File),
}

/// Row of the list.
#[derive(Clone)]
struct Entry {
    place: Place,
    path: PathBuf,
    name: String,
    size: u64,
}

type Sent = Vec<(Entry, Result<(), String>)>;

#[derive(Default)]
struct State {
    root: Option<PathBuf>,
    measuring: Option<Pending<Result<Option<Usage>, String>>>,
    usage: Option<Usage>,
    /// Number of the folder that is shown.
    at: usize,
    shows_biggest: bool,
    reading: Option<Pending<Result<Listing, String>>>,
    entries: Vec<Entry>,
    /// Entries that are not in the list, and what they take.
    hidden: (u64, u64),
    marked: BTreeSet<usize>,
    is_confirming: bool,
    sending: Option<Pending<Sent>>,
    message: Option<String>,
    problems: Vec<String>,
    error: Option<String>,
}

impl State {
    fn measure(&mut self, root: PathBuf) {
        if root.is_file() {
            *self = Self { error: Some("Es un archivo. Elige una carpeta.".into()), ..Self::default() };
            return;
        }
        *self = Self { root: Some(root.clone()), ..Self::default() };
        self.measuring = Some(Pending::new(|give| {
            Work::watch(move |report, is_cancelled| {
                let progress = |files: u64, bytes: u64| report(-1.0, &format!("Midiendo: {}, {}", count(files as usize, "archivo", "archivos"), size(bytes)));
                give(Usage::measure(&root, &progress, is_cancelled).map_err(|error| disk::explain(&error)));
            })
        }));
    }

    /// Prepares the list again, after changing the folder or the view.
    fn load(&mut self) {
        self.entries.clear();
        self.marked.clear();
        self.hidden = (0, 0);
        self.is_confirming = false;
        self.reading = None;
        let Some(usage) = &self.usage else { return };
        if self.shows_biggest {
            self.entries = usage.biggest().iter().map(|file| file_entry(&usage.path(file.folder), file.clone())).collect();
            return;
        }
        let (path, at) = (usage.path(self.at), self.at);
        self.reading = Some(Pending::new(|give| Work::watch(move |_, is_cancelled| give(usage::list(&path, at, is_cancelled).map_err(|error| disk::explain(&error))))));
    }

    fn fill(&mut self, listing: Listing) {
        let Some(usage) = &self.usage else { return };
        let path = usage.path(self.at);
        let folders = usage.folders(self.at);
        let folders = folders.into_iter().map(|at| Entry { place: Place::Folder(at), path: path.join(usage.name(at)), name: usage.name(at).to_string_lossy().into_owned(), size: usage.size(at) });
        let (files, bytes) = (listing.count - listing.files.len() as u64, listing.size - listing.files.iter().map(|file| file.size).sum::<u64>());
        self.entries = folders.collect();
        self.entries.extend(listing.files.into_iter().map(|file| file_entry(&path, file)));
        self.entries.sort_by_key(|entry| std::cmp::Reverse(entry.size));
        let rest = self.entries.split_off(self.entries.len().min(MAX_ROWS));
        self.hidden = (files + rest.len() as u64, bytes + rest.iter().map(|entry| entry.size).sum::<u64>());
    }

    fn chosen(&self) -> Vec<Entry> {
        self.marked.iter().filter_map(|&at| self.entries.get(at)).cloned().collect()
    }

    fn send(&mut self, ui: &Ui) {
        let (env, chosen) = (ui.env.clone(), self.chosen());
        self.is_confirming = false;
        // It ends even if the tool is closed, but the result is only for who waits.
        self.sending = Some(Pending::new(|give| {
            Work::run(move |report| {
                let total = chosen.len() as f32;
                let send = |(at, entry): (usize, Entry)| {
                    report(at as f32 / total, "Enviando a la papelera");
                    let result = check(&entry).and_then(|()| env.trash(&entry.path));
                    (entry, result)
                };
                give(chosen.into_iter().enumerate().map(send).collect());
                Ok(Outcome::default())
            })
        }));
    }

    fn finish(&mut self, sent: Sent) {
        let Some(usage) = &mut self.usage else { return };
        let (mut done, mut bytes) = (0, 0);
        for (entry, result) in sent {
            if entry.path.symlink_metadata().is_err() {
                match &entry.place {
                    Place::Folder(at) => usage.remove_folder(*at),
                    Place::File(file) => usage.remove_file(file),
                }
            }
            match result {
                Ok(()) => {
                    done += 1;
                    bytes += entry.size;
                }
                Err(reason) => self.problems.push(format!("«{}»: {reason}", entry.name)),
            }
        }
        if done > 0 {
            self.message = Some(format!("{} a la papelera, {}. El espacio no se libera hasta que la vacíes.", count(done, "elemento enviado", "elementos enviados"), size(bytes)));
        }
        self.load();
    }

    /// Applies what the other threads found.
    fn poll(&mut self) {
        if let Some(result) = Pending::take(&mut self.measuring) {
            match result.and_then(|found| found) {
                Ok(Some(usage)) => {
                    self.usage = Some(usage);
                    self.load();
                }
                Ok(None) => {}
                Err(error) => self.error = Some(format!("No se pudo medir la carpeta: {error}")),
            }
        }
        if let Some(result) = Pending::take(&mut self.reading) {
            let listing = result.and_then(|found| found).unwrap_or_else(|error| {
                self.error = Some(format!("No se pudieron leer los archivos de la carpeta: {error}"));
                Listing::default()
            });
            self.fill(listing);
        }
        if let Some(result) = Pending::take(&mut self.sending) {
            match result {
                Ok(sent) => self.finish(sent),
                Err(error) => self.error = Some(error),
            }
        }
    }

    /// Applies the last event.
    fn update(&mut self, ui: &Ui) {
        if let Some(picked) = ui.picked("folder")
            && let Some(root) = picked.into_iter().find_map(|file| if let PickedSource::Path(path) = file.source { Some(path) } else { None })
        {
            return self.measure(root);
        }
        if ui.clicked("again")
            && let Some(root) = self.root.clone()
        {
            return self.measure(root);
        }
        if ui.clicked("cancel") && self.measuring.is_some() {
            *self = Self { message: Some("Medición cancelada.".into()), ..Self::default() };
            return;
        }
        let Some(usage) = &self.usage else { return };
        let entry = |prefix: &str| ui.clicked_with(prefix).and_then(|at| at.parse::<usize>().ok()).filter(|&at| at < self.entries.len());
        let mut folder = None;
        if self.is_confirming {
            if ui.clicked("send") {
                self.forget();
                self.send(ui);
            } else if ui.clicked("back") {
                self.is_confirming = false;
            }
        } else if ui.clicked("trash") && !self.marked.is_empty() {
            self.forget();
            self.is_confirming = true;
        } else if let Some(at) = entry("mark:") {
            if !self.marked.remove(&at) {
                self.marked.insert(at);
            }
        } else if let Some(at) = entry("show:") {
            let entry = &self.entries[at];
            let result = ui.env.show_saved(&SavedFile { name: entry.name.clone(), path: Some(entry.path.clone()), uri: None });
            self.error = result.err().map(|error| format!("No se pudo abrir: {error}"));
        } else if let Some(at) = entry("enter:") {
            folder = if let Place::Folder(at) = self.entries[at].place { Some(at) } else { None };
        } else if ui.clicked("up") {
            folder = usage.parent(self.at);
        } else if ui.changed("view") {
            self.shows_biggest = ui.choice("view") == 1;
            folder = Some(self.at);
        }
        if let Some(at) = folder {
            self.forget();
            self.at = at;
            self.load();
        }
    }

    /// The results of before are not about what comes now.
    fn forget(&mut self) {
        self.message = None;
        self.error = None;
        self.problems.clear();
    }
}

fn file_entry(folder: &Path, file: File) -> Entry {
    Entry { path: folder.join(&file.name), name: file.name.to_string_lossy().into_owned(), size: file.size, place: Place::File(file) }
}

/// It must still be what the user saw.
fn check(entry: &Entry) -> Result<(), String> {
    let info = entry.path.symlink_metadata().map_err(|error| disk::explain(&error))?;
    let is_same = match entry.place {
        Place::Folder(_) => info.is_dir(),
        Place::File(_) => !info.is_dir() && !info.is_symlink(),
    };
    if !is_same {
        return Err("Cambió desde que se midió".into());
    }
    if trash::is_inside(&entry.path) {
        return Err("Ya está en la papelera. Vacíala desde el sistema".into());
    }
    Ok(())
}

fn percent(part: f32) -> String {
    match part * 100.0 {
        value if value > 0.0 && value < 1.0 => "menos de 1 %".into(),
        value => format!("{value:.0} %"),
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    state.poll();
    state.update(ui);
    if state.is_confirming {
        show_confirmation(ui, &state);
    } else if let Some((part, label)) = state.measuring.as_ref().map(Pending::label) {
        show_progress(ui, part, if label.is_empty() { "Midiendo" } else { &label });
        ui.flow(|ui| {
            ui.button("cancel", "Cancelar", "close");
        });
    } else if let Some((part, label)) = state.sending.as_ref().map(Pending::label) {
        show_progress(ui, part, &label);
    } else {
        show_usage(ui, &state);
    }
    if state.measuring.is_some() || state.reading.is_some() || state.sending.is_some() {
        ui.refresh_after(REFRESH);
    }
    ui.keep(state);
}

fn show_results(ui: &mut Ui, state: &State) {
    if let Some(text) = &state.message {
        ui.success(text);
    }
    ui.warnings_titled("Siguen en su sitio", state.problems.clone());
    if let Some(error) = &state.error {
        ui.error(&Error::new(error.clone()), "");
    }
}

fn show_usage(ui: &mut Ui, state: &State) {
    let Some(usage) = &state.usage else {
        ui.folder_drop("folder", "Elige una carpeta");
        show_results(ui, state);
        ui.note("Mide una carpeta y muestra qué ocupa más. Solo lee nombres y tamaños, y no cambia nada hasta que envíes algo a la papelera.");
        return;
    };
    ui.flow(|ui| {
        ui.pick_folder("folder", "Cambiar carpeta");
        ui.button("again", "Medir otra vez", "swap");
        ui.segmented("view", "Ver", &["Carpetas", "Archivos más grandes"]);
    });
    let at = if state.shows_biggest { 0 } else { state.at };
    let total = usage.size(at);
    let path = usage.path(at);
    ui.heading(&path.display().to_string());
    let free = disk::free_space(&path).map(|free| format!(" Quedan {} libres en el disco.", size(free))).unwrap_or_default();
    ui.note(&format!("{} en {}.{free}", size(total), count(usage.files(at) as usize, "archivo", "archivos")));
    let marked = state.chosen();
    let bytes = marked.iter().map(|entry| entry.size).sum();
    ui.flow(|ui| {
        if !state.shows_biggest {
            ui.button("up", "Subir", "up").disabled(state.at == 0);
        }
        let label = if marked.is_empty() { "Enviar a la papelera".into() } else { format!("Enviar a la papelera ({}, {})", marked.len(), size(bytes)) };
        ui.button("trash", &label, "close").disabled(marked.is_empty());
    });
    show_results(ui, state);
    if state.reading.is_some() {
        ui.note("Leyendo la carpeta…");
    } else if state.entries.is_empty() {
        ui.note("No hay archivos ni carpetas.");
    } else {
        let rows = state.entries.iter().enumerate().map(|(at, entry)| row(at, entry, total, state));
        ui.table("list", &["", "Nombre", "Tamaño", ""], &[0.0, 1.6, 1.0, 0.0], rows.collect());
        if state.hidden.0 > 0 {
            ui.note(&format!("Y {} más, que ocupan {}.", state.hidden.0, size(state.hidden.1)));
        }
    }
    let unread = usage.unread.iter().map(|(path, reason)| format!("{}: {reason}", path.display()));
    ui.warnings_titled("No se contaron", unread.collect());
    if !usage.other_disks.is_empty() {
        let names: Vec<String> = usage.other_disks.iter().take(5).map(|path| path.display().to_string()).collect();
        let more = if usage.other_disks.len() > names.len() { "…" } else { "" };
        ui.note(&format!("Están en otro disco y no se contaron: {}{more}", names.join(", ")));
    }
}

fn row(at: usize, entry: &Entry, total: u64, state: &State) -> Row {
    let part = if total == 0 { 0.0 } else { (entry.size as f64 / total as f64).min(1.0) as f32 };
    let mut name = Cell::new(&entry.name);
    match &entry.place {
        Place::Folder(folder) => {
            name.bold = true;
            let files = state.usage.as_ref().map_or(0, |usage| usage.files(*folder));
            name.note = format!("Carpeta · {}", count(files as usize, "archivo", "archivos"));
        }
        Place::File(file) => {
            let place = if state.shows_biggest { entry.path.parent().map(|folder| folder.display().to_string()).unwrap_or_default() } else { String::new() };
            let link = if file.is_linked { "Tiene otros nombres: su espacio no se libera sin ellos" } else { "" };
            name.note = [place.as_str(), link].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · ");
        }
    }
    let show = Cell { button: format!("show:{at}"), ..Cell::new(format!("Mostrar dónde está {}", entry.name)).note("window") };
    let taken = Cell { bar: Some(part), ..Cell::new(size(entry.size)).note(percent(part)) };
    let mut row = Row::from(vec![Cell::check(format!("mark:{at}"), format!("Marcar {}", entry.name), state.marked.contains(&at)), name, taken, show]);
    if let Place::Folder(_) = entry.place {
        row.action = format!("enter:{at}");
        row.label = format!("Entrar en {}", entry.name);
    }
    if state.marked.contains(&at) {
        row.tone = Tone::Accent;
    }
    row
}

fn show_confirmation(ui: &mut Ui, state: &State) {
    let chosen = state.chosen();
    let what = count(chosen.len(), "elemento", "elementos");
    ui.heading(&format!("¿Enviar {what} a la papelera?"));
    ui.note(&format!("Ocupan {}. {KEPT}", size(chosen.iter().map(|entry| entry.size).sum())));
    ui.flow(|ui| {
        ui.button("send", &format!("Enviar {what}"), "check").main();
        ui.button("back", "Cancelar", "close");
    });
    let rows = chosen.iter().map(|entry| {
        let files = match (&entry.place, &state.usage) {
            (Place::Folder(at), Some(usage)) => count(usage.files(*at) as usize, "archivo", "archivos"),
            _ => String::new(),
        };
        Row::from(vec![Cell::new(entry.path.display().to_string()), Cell::new(size(entry.size)).note(files)])
    });
    ui.table("chosen", &["Se envía", "Tamaño"], &[1.6, 1.0], rows.collect());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::files::disk::tests::Scratch;
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::{Driver, Kind};

    /// Its trash is a folder, and it does not take what is called "fijo".
    struct Desk {
        trash: Scratch,
        shown: Mutex<Vec<PathBuf>>,
    }

    impl Env for Desk {
        fn setting(&self, _: &str) -> Option<String> {
            None
        }
        fn set_setting(&self, _: &str, _: &str) {}
        fn trash(&self, path: &Path) -> Result<(), String> {
            let name = path.file_name().unwrap();
            if name == "fijo" {
                return Err("No cabe".into());
            }
            std::fs::rename(path, self.trash.0.join(name)).map_err(|error| error.to_string())
        }
        fn show_saved(&self, file: &SavedFile) -> Result<(), String> {
            self.shown.lock().unwrap().push(file.path.clone().unwrap());
            Ok(())
        }
    }

    fn block(blocks: usize) -> Vec<u8> {
        vec![7; blocks * 65_536]
    }

    fn open(scratch: &Scratch) -> (Driver, Arc<Desk>) {
        let desk = Arc::new(Desk { trash: Scratch::new(), shown: Mutex::default() });
        let mut tool = Driver::with(desk.clone(), show);
        tool.send("folder", pick(&[&scratch.0]));
        settle(&mut tool);
        (tool, desk)
    }

    fn sample() -> Scratch {
        let scratch = Scratch::new();
        scratch.file("grande/dentro/a", block(6));
        scratch.file("grande/b", block(1));
        scratch.file("fijo", block(2));
        scratch.file("chico", block(1));
        scratch
    }

    fn rows(tool: &Driver) -> Vec<(String, String)> {
        tool.view.find("list").map(|table| table.rows.iter().map(|row| (row.cells[1].text.clone(), row.cells[2].note.clone())).collect()).unwrap_or_default()
    }

    fn names(tool: &Driver) -> Vec<String> {
        rows(tool).into_iter().map(|row| row.0).collect()
    }

    fn has(tool: &Driver, kind: Kind, text: &str) -> bool {
        tool.view.items().any(|item| item.kind == kind && format!("{} {} {:?}", item.label, item.text, item.options).contains(text))
    }

    #[test]
    fn enters_the_folders_and_goes_back() {
        let scratch = sample();
        let (mut tool, desk) = open(&scratch);
        assert_eq!(rows(&tool), [("grande".into(), "70 %".into()), ("fijo".into(), "20 %".into()), ("chico".into(), "10 %".into())]);
        tool.press("show:1");
        assert_eq!(*desk.shown.lock().unwrap(), [scratch.0.join("fijo")]);
        tool.press("enter:0");
        settle(&mut tool);
        assert_eq!(rows(&tool), [("dentro".into(), "86 %".into()), ("b".into(), "14 %".into())]);
        tool.click("up");
        settle(&mut tool);
        assert_eq!(names(&tool), ["grande", "fijo", "chico"]);
        tool.choose("view", 1);
        assert_eq!(names(&tool)[..2], ["a", "fijo"]);
    }

    #[test]
    fn sends_to_the_trash_only_after_confirming() {
        let scratch = sample();
        let (mut tool, desk) = open(&scratch);
        tool.press("mark:0");
        tool.press("mark:1");
        tool.click("trash");
        let chosen = tool.view.find("chosen").unwrap();
        assert_eq!(chosen.rows.len(), 2);
        assert!(tool.view.items().any(|item| format!("{} {}", item.label, item.text).contains("no se libera")), "{:?}", tool.view);
        tool.click("back");
        assert!(scratch.0.join("grande").exists());
        assert_eq!(names(&tool).len(), 3);
        // Without the question, nothing is sent.
        tool.press("send");
        assert!(scratch.0.join("grande").exists());

        tool.click("trash");
        tool.click("send");
        settle(&mut tool);
        assert!(!scratch.0.join("grande").exists() && desk.trash.0.join("grande/dentro/a").exists());
        assert!(scratch.0.join("fijo").exists());
        assert!(has(&tool, Kind::Success, "1 elemento enviado"), "{:?}", tool.view);
        assert!(has(&tool, Kind::Warnings, "«fijo»: No cabe"), "{:?}", tool.view);
        assert_eq!(rows(&tool), [("fijo".into(), "67 %".into()), ("chico".into(), "33 %".into())]);
        assert!(tool.view.find("trash").unwrap().disabled, "nothing is marked now");
    }

    #[test]
    fn what_changed_is_not_sent() {
        let scratch = sample();
        let (mut tool, desk) = open(&scratch);
        for id in ["mark:1", "mark:2", "trash"] {
            tool.press(id);
        }
        std::fs::remove_file(scratch.0.join("chico")).unwrap();
        std::fs::remove_file(scratch.0.join("fijo")).unwrap();
        std::fs::create_dir(scratch.0.join("fijo")).unwrap();
        tool.click("send");
        settle(&mut tool);
        assert!(desk.trash.list().is_empty());
        assert!(has(&tool, Kind::Warnings, "«chico»: No existe") && has(&tool, Kind::Warnings, "«fijo»: Cambió"), "{:?}", tool.view);
        assert!(!names(&tool).contains(&"chico".to_owned()));
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_an_error() {
        let scratch = Scratch::new();
        let gone = scratch.0.join("no existe");
        let mut tool = Driver::new(show);
        tool.send("folder", pick(&[&gone]));
        settle(&mut tool);
        assert!(tool.error().unwrap().contains("No existe"));
        tool.send("folder", pick(&[&scratch.file("archivo", "x")]));
        assert!(tool.error().unwrap().contains("Es un archivo"));
    }
}
