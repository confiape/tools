//! What the tools for files share: the list of files, where the results go,
//! the progress and the result.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::Error;
use crate::files::work::{Origin, Outcome, Source, State, Target, Work};
use crate::files::{Found, Made, Task};
use crate::tools::saved::{Opener, openable};
use crate::tools::video_download::format_size;
use crate::ui::{Cell, Row, Tone, Ui};

/// Rows of a list on the screen. The rest is only counted.
pub const MAX_ROWS: usize = 200;
const REFRESH: Duration = Duration::from_millis(100);

pub const IMAGES: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "ico", "heic", "heif", "avif"];
pub const IMAGES_AND_SVG: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff", "ico", "heic", "heif", "avif", "svg", "svgz"];
pub const PDF: &[&str] = &["pdf"];
pub const DOCUMENTS: &[&str] = &["docx"];
/// What can become a PDF.
pub const OFFICE: &[&str] = &["docx", "xlsx"];
pub const SHEETS: &[&str] = &["xlsx", "xlsm"];

pub fn size(bytes: u64) -> String {
    format_size(bytes as f64)
}

/// How much smaller it is, such as "−35 %".
pub fn saving(before: u64, after: u64) -> String {
    if before == 0 {
        return String::new();
    }
    let change = (after as f64 / before as f64 - 1.0) * 100.0;
    match change.round() as i64 {
        0 => "igual".into(),
        change if change < 0 => format!("−{} %", -change),
        change => format!("+{change} %"),
    }
}

/// "1 archivo" or "3 archivos".
pub fn count(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The number that the user typed, or an error for the field.
pub fn number(ui: &Ui, id: &str, name: &str, from: u64, to: u64) -> Result<u64, Error> {
    let text = ui.text(id);
    text.trim().parse().ok().filter(|value| (from..=to).contains(value)).ok_or_else(|| Error::new(format!("{name}: escribe un número de {from} a {to}")))
}

/// Where nothing can be saved, says so and what it means for the tool. Tells whether it can.
pub fn check_can_save(ui: &mut Ui, consequence: &str) -> bool {
    let can_save = ui.env.can_save();
    if !can_save {
        ui.warnings_titled("Este Android no deja guardar en Descargas", vec![format!("Hace falta Android 10 o posterior. {consequence}")]);
    }
    can_save
}

/// Files chosen for a tool.
#[derive(Default)]
pub struct Files {
    pub list: Vec<Source>,
    /// Those that could not be added, and why.
    rejected: Vec<String>,
}

/// What the list accepts.
#[derive(Clone, Copy)]
pub struct Accepts {
    pub label: &'static str,
    pub extensions: &'static [&'static str],
    pub several: bool,
    pub folders: bool,
}

impl Files {
    /// Applies the last event, and tells whether the list changed.
    pub fn update(&mut self, ui: &Ui, accepts: Accepts) -> bool {
        if let Some(picked) = ui.picked("files").or_else(|| ui.picked("folder")) {
            self.rejected.clear();
            let mut added = Vec::new();
            for file in &picked {
                match Source::new(file) {
                    Ok(source) if !accepts.folders && source.path().is_some_and(std::path::Path::is_dir) => self.rejected.push(format!("«{}» es una carpeta", source.name)),
                    Ok(source) => added.push(source),
                    Err(reason) => self.rejected.push(format!("«{}»: {reason}", file.name)),
                }
            }
            if !accepts.several {
                if added.len() > 1 {
                    self.rejected.push(format!("Solo se usa uno a la vez: «{}»", added[0].name));
                    added.truncate(1);
                }
                if added.is_empty() {
                    return false;
                }
                self.list.clear();
            }
            let before = self.list.len();
            for source in added {
                if !self.list.iter().any(|known| known.place == source.place) {
                    self.list.push(source);
                }
            }
            return self.list.len() != before || !accepts.several;
        }
        let at = |prefix: &str| ui.clicked_with(prefix).and_then(|at| at.parse::<usize>().ok()).filter(|&at| at < self.list.len());
        if let Some(at) = at("up:").filter(|&at| at > 0) {
            self.list.swap(at, at - 1);
        } else if let Some(at) = at("down:").filter(|&at| at + 1 < self.list.len()) {
            self.list.swap(at, at + 1);
        } else if let Some(at) = at("remove:") {
            self.list.remove(at);
        } else if ui.clicked("remove-all") {
            self.list.clear();
        } else {
            return false;
        }
        self.rejected.clear();
        true
    }

    /// Place to drop them, and the list with what `note` says of each one.
    pub fn show(&self, ui: &mut Ui, accepts: Accepts, ordered: bool, note: &dyn Fn(&Source) -> Option<(String, Tone)>) {
        ui.files_drop("files", accepts.label, accepts.extensions, accepts.several);
        ui.warnings_titled("No se añadieron", self.rejected.clone());
        if self.list.is_empty() {
            return;
        }
        let rows = self.list.iter().take(MAX_ROWS).enumerate().map(|(at, source)| {
            let kind = if source.path().is_some_and(std::path::Path::is_dir) { "Carpeta".into() } else { source.size.map(size).unwrap_or_default() };
            let mut cell = Cell::new(&source.name).note(kind);
            if let Some((text, tone)) = note(source) {
                if tone == Tone::Danger {
                    // Its name is already there.
                    let text = match text.strip_prefix(&format!("«{}» ", source.name)) {
                        Some(rest) => rest[..1].to_uppercase() + &rest[1..],
                        None => text,
                    };
                    cell = Cell::new(&source.name).note(text).tone(tone);
                } else {
                    cell.note = [cell.note, text].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                }
            }
            let mut cells = vec![cell];
            let button = |id: &str, icon: &str, label: &str, enabled: bool| {
                if enabled { Cell { button: format!("{id}:{at}"), ..Cell::new(format!("{label} {}", source.name)).note(icon) } } else { Cell::default() }
            };
            if ordered && self.list.len() > 1 {
                cells.push(button("up", "up", "Subir", at > 0));
                cells.push(button("down", "down", "Bajar", at + 1 < self.list.len()));
            }
            cells.push(button("remove", "close", "Quitar", true));
            Row::from(cells)
        });
        let rows: Vec<Row> = rows.collect();
        let columns = vec![0.0; rows[0].cells.len() - 1];
        ui.table("list", &[], &[&[1.0][..], &columns].concat(), rows);
        if self.list.len() > 1 {
            let total: u64 = self.list.iter().filter_map(|source| source.size).sum();
            ui.flow(|ui| {
                ui.note(&format!("{}, {}", count(self.list.len(), "archivo", "archivos"), size(total)));
                ui.button("remove-all", "Quitar todos", "close");
            });
        }
        if self.list.len() > MAX_ROWS {
            ui.note(&format!("Se muestran los primeros {MAX_ROWS}."));
        }
    }
}

/// What the worker finds in each file, asked once.
#[derive(Default)]
pub struct Findings {
    known: HashMap<Origin, Result<Found, String>>,
    asked: Vec<Origin>,
    work: Option<Work>,
}

impl Findings {
    /// Asks for the files that are new.
    pub fn update(&mut self, ui: &mut Ui, files: &[Source], task: impl Fn() -> Task) {
        if let Some(result) = Work::take_result(&mut self.work) {
            let items = match result {
                Ok(outcome) => outcome.items,
                Err(error) => vec![Err(error); self.asked.len()],
            };
            self.known.extend(self.asked.drain(..).zip(items));
        }
        self.known.retain(|place, _| files.iter().any(|file| file.place == *place));
        if self.work.is_none() {
            let new: Vec<Source> = files.iter().filter(|file| !self.known.contains_key(&file.place)).cloned().collect();
            if !new.is_empty() {
                self.asked = new.iter().map(|file| file.place.clone()).collect();
                self.work = Some(Work::start(&ui.env, task(), new, None));
            }
        }
        if self.is_busy() {
            ui.refresh_after(REFRESH);
        }
    }

    pub fn is_busy(&self) -> bool {
        self.work.is_some()
    }

    pub fn get(&self, file: &Source) -> Option<&Result<Found, String>> {
        self.known.get(&file.place)
    }

    /// Part done and what it is doing.
    pub fn progress(&self) -> Option<(f32, String)> {
        match self.work.as_ref()?.state() {
            State::Running(part, label) => Some((part, label)),
            State::Finished(_) => None,
        }
    }
}

/// A task that makes files, from its button to its result.
#[derive(Default)]
pub struct Output {
    /// Chosen by the user. Otherwise, the folder of the first file.
    folder: Option<PathBuf>,
    work: Option<Work>,
    names: Vec<String>,
    result: Option<Result<Outcome, String>>,
    opener: Opener,
}

impl Output {
    /// Applies the last event, and warns if nothing can be saved. Call it before drawing.
    pub fn update(&mut self, ui: &mut Ui) {
        check_can_save(ui, "Aquí esta herramienta no puede guardar su resultado.");
        if let Some(result) = Work::take_result(&mut self.work) {
            self.result = Some(result);
        }
        if ui.clicked("cancel") {
            // Dropping it stops it and deletes what it had written.
            self.work = None;
            self.result = Some(Err("Cancelado. No se guardó nada.".into()));
        }
        if let Some(PickedPath(folder)) = ui.picked("target").and_then(PickedPath::first) {
            self.folder = Some(folder);
        }
        let outcome = self.result.as_ref().and_then(|result| result.as_ref().ok());
        self.opener.update(
            ui,
            |at| outcome.and_then(|outcome| at.map_or(outcome.saved.as_ref(), |at| outcome.files.get(at))).cloned(),
            || outcome.map(|outcome| outcome.reachable().to_vec()).unwrap_or_default(),
        );
    }

    pub fn is_busy(&self) -> bool {
        self.work.is_some()
    }

    pub fn result(&self) -> Option<&Result<Outcome, String>> {
        self.result.as_ref()
    }

    /// The files are other ones, so the last result says nothing about them.
    pub fn clear(&mut self) {
        self.result = None;
    }

    fn folder(&self, files: &[Source]) -> Option<PathBuf> {
        self.folder.clone().or_else(|| files.iter().find_map(|file| file.path()?.parent()).map(PathBuf::from))
    }

    /// `name` is for the folder of the results when there are several.
    pub fn start(&mut self, ui: &mut Ui, task: Task, files: &[Source], name: &str, always_folder: bool) {
        if self.is_busy() || files.is_empty() || !ui.env.can_save() {
            return;
        }
        let folder = if ui.env.has_folders() { self.folder(files) } else { None };
        let target = Target { folder, name: name.to_owned(), always_folder };
        self.names = files.iter().map(|file| file.name.clone()).collect();
        self.result = None;
        self.work = Some(Work::start(&ui.env, task, files.to_vec(), Some(target)));
    }

    /// Where the results go, with a button to change it.
    pub fn show_folder(&self, ui: &mut Ui, files: &[Source]) {
        if !ui.env.can_save() {
            return;
        }
        if !ui.env.has_folders() {
            ui.note("Se guarda en Descargas. El original no cambia.");
            return;
        }
        let Some(folder) = self.folder(files) else { return };
        ui.flow(|ui| {
            ui.note(&format!("Se guarda en {}", folder.display()));
            ui.pick_folder("target", "Cambiar carpeta");
        });
    }

    /// The main button, or the progress, and then the result.
    pub fn show(&self, ui: &mut Ui, id: &str, label: &str, enabled: bool) {
        let enabled = enabled && ui.env.can_save();
        match self.work.as_ref().map(Work::state) {
            None => {
                ui.flow(|ui| {
                    ui.button(id, label, "save").disabled(!enabled).main();
                });
            }
            Some(state) => {
                let (part, label) = if let State::Running(part, label) = state { (part, label) } else { (1.0, String::new()) };
                show_progress(ui, part, &label);
                ui.flow(|ui| {
                    ui.button("cancel", "Cancelar", "close");
                });
                ui.refresh_after(REFRESH);
            }
        }
        self.show_result(ui);
    }

    pub fn show_result(&self, ui: &mut Ui) {
        let Some(result) = &self.result else { return };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                ui.error(&Error::new(error.clone()), "");
                return;
            }
        };
        let is_single = outcome.items.len() == 1;
        if is_single && let Err(error) = &outcome.items[0] {
            ui.error(&Error::new(error.clone()), "");
        }
        if let Some(saved) = &outcome.saved {
            let made = outcome.items.iter().filter_map(|item| if let Ok(Found::Made(made)) = item { Some(made) } else { None });
            let made: Made = made.fold(Made::default(), |sum, made| Made { count: sum.count + made.count, before: sum.before + made.before, after: sum.after + made.after, notes: made.notes.clone(), ..sum });
            let what = if made.count > 1 { format!(" ({})", count(made.count, "archivo", "archivos")) } else { String::new() };
            let place = if ui.env.has_folders() { "Guardado" } else { "Guardado en Descargas" };
            ui.success(&format!("{place}: {}{what}, {}", saved.name, size(made.after)));
            self.opener.show_actions(ui, outcome.reachable(), "");
            if is_single && !made.notes.is_empty() {
                ui.note(&made.notes.join("\n"));
            }
        }
        if !is_single {
            self.show_items(ui, outcome);
        } else if outcome.files.len() > 1 {
            self.opener.show_files(ui, &outcome.files);
        }
    }

    /// Size before and after of each file, or its error.
    fn show_items(&self, ui: &mut Ui, outcome: &Outcome) {
        let items = &outcome.items;
        let failed = items.iter().filter(|item| item.is_err()).count();
        if failed > 0 {
            ui.error(&Error::new(format!("{} sin procesar. El motivo está en la lista.", count(failed, "archivo", "archivos"))), "");
        }
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&at| items[at].is_ok());
        let rows = order.into_iter().take(MAX_ROWS).map(|at| {
            let name = self.names.get(at).map_or("", String::as_str);
            let made = |name: &str| outcome.files.iter().position(|file| file.name == name);
            let row = Row::from(match &items[at] {
                Ok(Found::Made(made)) => vec![Cell::new(name).note(made.notes.join(" · ")), Cell::new(format!("{} → {}", size(made.before), size(made.after))).note(saving(made.before, made.after))],
                Ok(_) => vec![Cell::new(name), Cell::default()],
                Err(error) => vec![Cell::new(name).note(error.clone()).tone(Tone::Danger), Cell::default()],
            });
            match &items[at] {
                // By the name of the new one, which is unique in its folder.
                Ok(Found::Made(new)) if new.count == 1 => made(&new.name).map_or(row.clone(), |at| openable(row, &outcome.files[at], at)),
                _ => row,
            }
        });
        let rows = rows.collect();
        ui.table("results", &["Archivo (púlsalo para abrir el nuevo)", "Tamaño"], &[1.6, 1.0], rows);
    }
}

pub fn show_progress(ui: &mut Ui, part: f32, label: &str) {
    let label = if label.is_empty() { "Trabajando" } else { label };
    let percent = if part >= 0.0 { format!(" {} %", (part * 100.0) as u32) } else { String::new() };
    ui.progress(&format!("{label}…{percent}"), part);
}

struct PickedPath(PathBuf);

impl PickedPath {
    fn first(files: Vec<crate::ui::Picked>) -> Option<Self> {
        files.into_iter().find_map(|file| if let crate::ui::PickedSource::Path(path) = file.source { Some(Self(path)) } else { None })
    }
}

#[cfg(test)]
pub mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::*;
    use crate::env::Env;
    use crate::files::disk::tests::Scratch;
    use crate::files::pdf::tests::sample_pdf;
    use crate::files::picture::container::tests::camera_jpeg;
    use crate::ui::{Driver, Event, Picked, PickedSource};

    pub fn pick(paths: &[&std::path::Path]) -> Event {
        Event::Files(paths.iter().map(|path| Picked { name: path.file_name().unwrap().to_string_lossy().into(), mime: String::new(), source: PickedSource::Path(path.to_path_buf()) }).collect())
    }

    /// Waits until nothing is running.
    pub fn settle(tool: &mut Driver) {
        for _ in 0..2000 {
            if tool.view.refresh.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
            tool.send("", Event::Tick);
        }
        panic!("it does not end");
    }

    /// An Android phone, where the results go to Downloads.
    pub struct Phone {
        /// From Android 10.
        pub can_save: bool,
    }

    impl Env for Phone {
        fn setting(&self, _: &str) -> Option<String> {
            None
        }

        fn set_setting(&self, _: &str, _: &str) {}

        fn has_folders(&self) -> bool {
            false
        }

        fn can_save(&self) -> bool {
            self.can_save
        }
    }

    /// Everything that is written on the screen.
    pub fn screen(tool: &Driver) -> String {
        tool.view.items().flat_map(|item| [item.label.to_string(), item.text.to_string(), item.options.join("\n")]).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn says_before_any_work_that_nothing_can_be_saved() {
        use crate::tools::{archive, images, media_files, pdf_files};
        const CLIP: &[u8] = include_bytes!("../../data/test/clip.mp4");
        let scratch = Scratch::new();
        let zip = scratch.file("a.zip", [b"PK\x05\x06".as_slice(), &[0; 18]].concat());
        let pdf = scratch.file("a.pdf", sample_pdf(2));
        let other = scratch.file("b.pdf", sample_pdf(1));
        let photo = scratch.file("a.jpg", camera_jpeg(1));
        let clip = scratch.file("a.mp4", CLIP);
        // Each tool, what to set before its files, and its files.
        type Case<'a> = (fn(&mut Ui), Option<(&'a str, usize)>, &'a [&'a Path]);
        let cases: [Case; 12] = [
            (archive::show, None, &[&zip]),
            (archive::show, Some(("mode", 1)), &[&photo]),
            (images::convert, None, &[&photo]),
            (images::metadata, None, &[&photo]),
            (media_files::gif, None, &[&clip]),
            (media_files::cut, None, &[&clip]),
            (media_files::audio, None, &[&clip]),
            (pdf_files::merge, None, &[&pdf, &other]),
            (pdf_files::pages, Some(("", 0)), &[&pdf]),
            (pdf_files::from_images, None, &[&photo]),
            (pdf_files::to_images, None, &[&pdf]),
            (pdf_files::compress, None, &[&pdf]),
        ];
        for (at, (show, before, files)) in cases.into_iter().enumerate() {
            for can_save in [false, true] {
                let mut tool = Driver::with(Arc::new(Phone { can_save }), show);
                assert_eq!(screen(&tool).contains("Android 10"), !can_save, "{at}: when it opens");
                if let Some((id, choice)) = before.filter(|(id, _)| !id.is_empty()) {
                    tool.choose(id, choice);
                }
                tool.send("files", pick(files));
                settle(&mut tool);
                if before.is_some_and(|(id, _)| id.is_empty()) {
                    tool.type_in("pages", "1");
                }
                let text = screen(&tool);
                assert_eq!((text.contains("Android 10"), text.contains("Se guarda en Descargas")), (!can_save, can_save), "{at}: {text}");
                let is_empty = at == 0; // There is nothing to extract from that one.
                assert_eq!(tool.view.find("run").unwrap().disabled, !can_save || is_empty, "{at}: {text}");
                tool.click("run");
                assert_eq!(tool.view.find("cancel").is_some(), can_save && !is_empty, "{at}: it starts");
            }
        }
    }

    #[test]
    fn tells_how_much_is_saved() {
        assert_eq!([(100, 65), (100, 120), (1000, 1001), (0, 5)].map(|(before, after)| saving(before, after)), ["−35 %", "+20 %", "igual", ""]);
    }
}
