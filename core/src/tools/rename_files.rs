//! Changes the names of many files, seeing them before.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::Error;
use crate::files::names::natural_order;
use crate::files::rename::{self, Case, Change, Moves, Numbering, Position, Rules};
use crate::files::work::{Outcome, State as WorkState, Work};
use crate::tools::file_panel::{Accepts, Files, MAX_ROWS, count, number, show_progress};
use crate::ui::{Cell, Row, Tone, Ui};

const ACCEPTS: Accepts = Accepts { label: "Elige los archivos", extensions: &[], several: true, folders: false };
/// Beyond this, reviewing the names is not possible.
const MAX_FILES: usize = 20_000;

/// Renames that are running.
struct Running {
    work: Option<Work>,
    moves: Moves,
    /// Each file before and after, when it ends well.
    pairs: Pairs,
    is_undo: bool,
}

type Pairs = Vec<(PathBuf, PathBuf)>;

#[derive(Default)]
struct State {
    files: Files,
    running: Option<Running>,
    /// The last renames.
    undo: Option<(Moves, Pairs)>,
    /// What was just applied. A second click must not rename the same files again.
    applied: Option<Rules>,
    message: Option<Result<String, String>>,
}

impl State {
    fn paths(&self) -> Vec<PathBuf> {
        self.files.list.iter().filter_map(|file| file.path().map(PathBuf::from)).collect()
    }

    /// The list can have changed since the renames.
    fn follow(&mut self, pairs: &Pairs) {
        let new: HashMap<&Path, &Path> = pairs.iter().map(|(from, to)| (&**from, &**to)).collect();
        for file in &mut self.files.list {
            if let Some(path) = file.path().and_then(|path| new.get(path)) {
                file.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                file.place = crate::files::work::Origin::Path(path.to_path_buf());
            }
        }
    }

    fn start(&mut self, moves: Moves, pairs: Pairs, is_undo: bool) {
        self.message = None;
        let own = moves.clone();
        // It ends even if the tool is closed: half of the names would be worse.
        let work = Work::run(move |report| {
            let total = own.len() as f32;
            rename::apply(&own, &|at| report(at as f32 / total, "Renombrando"))?;
            Ok(Outcome::default())
        });
        self.running = Some(Running { work: Some(work), moves, pairs, is_undo });
    }

    /// Applies the end of the renames.
    fn poll(&mut self) {
        let Some(running) = &mut self.running else { return };
        let Some(result) = Work::take_result(&mut running.work) else { return };
        let running = self.running.take().expect("just checked");
        self.message = Some(match result {
            Ok(_) => {
                self.follow(&running.pairs);
                let changed = running.pairs.len();
                self.undo = (!running.is_undo).then_some((running.moves, running.pairs));
                Ok(match running.is_undo {
                    true => format!("Se deshizo: {} con su nombre anterior", count(changed, "archivo", "archivos")),
                    false => format!("{} con nombre nuevo", count(changed, "archivo", "archivos")),
                })
            }
            Err(error) => {
                self.applied = None;
                Err(error)
            }
        });
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    state.poll();
    if let Some(running) = &state.running {
        let (part, label) = match running.work.as_ref().map(Work::state) {
            Some(WorkState::Running(part, label)) => (part, label),
            _ => (1.0, String::new()),
        };
        show_progress(ui, part, &label);
        ui.refresh_after(Duration::from_millis(50));
        return ui.keep(state);
    }
    if state.files.update(ui, ACCEPTS) {
        state.message = None;
        state.applied = None;
        state.files.list.truncate(MAX_FILES);
    }
    if ui.clicked("undo")
        && let Some((moves, pairs)) = state.undo.take()
    {
        state.applied = None;
        state.start(rename::reversed(&moves), pairs.into_iter().map(|(from, to)| (to, from)).collect(), true);
        ui.refresh_after(Duration::from_millis(20));
        show_progress(ui, -1.0, "Deshaciendo");
        return ui.keep(state);
    }

    ui.files_drop("files", ACCEPTS.label, ACCEPTS.extensions, true);
    ui.flow(|ui| {
        ui.pick_folder("folder-files", "Añadir los de una carpeta");
        if !state.files.list.is_empty() {
            ui.button("remove-all", "Quitar todos", "close");
        }
    });
    if let Some(folders) = ui.picked("folder-files") {
        add_folder(ui, &mut state, &folders);
    }
    if state.files.list.is_empty() {
        show_message(ui, &state);
        ui.note("Cambia los nombres de los archivos originales. Verás cada nombre nuevo antes de confirmar.");
        return ui.keep(state);
    }

    let rules = rules(ui);
    ui.flow(|ui| {
        let order = ui.labelled("order", "Orden", &["Nombre", "Fecha", "Añadidos"]);
        sort(&mut state.files, order);
    });
    let paths = state.paths();
    let is_applied = state.applied.is_some() && rules.as_ref().ok() == state.applied.as_ref();
    if !is_applied {
        state.applied = None;
    }
    let rules = if is_applied { Ok(Rules::default()) } else { rules };
    let changes = match &rules {
        Ok(rules) => rename::plan(&paths, rules),
        Err(error) => {
            ui.error(error, "");
            Vec::new()
        }
    };
    let changed = changes.iter().filter(|change| change.is_needed()).count();
    let conflicts = changes.iter().filter(|change| change.problem.is_some()).count();
    let can_run = changed > 0 && conflicts == 0;
    if ui.clicked("run") && can_run {
        let pairs = changes.iter().filter(|change| change.is_needed()).map(|change| (change.from.clone(), change.to.clone())).collect();
        state.applied = rules.ok();
        state.start(rename::order(&changes), pairs, false);
        ui.refresh_after(Duration::from_millis(20));
    }

    // Before the list, which can be long.
    ui.flow(|ui| {
        ui.button("run", &format!("Renombrar {}", count(changed, "archivo", "archivos")), "check").main().disabled(!can_run);
        if state.undo.is_some() {
            ui.button("undo", "Deshacer el último cambio", "swap");
        }
    });
    show_message(ui, &state);
    if !changes.is_empty() {
        let mut only_conflicts = false;
        ui.flow(|ui| {
            ui.note(&match (changed, conflicts) {
                _ if is_applied => "Ya tienen su nombre nuevo. Cambia una opción para renombrarlos otra vez.".into(),
                (0, 0) => format!("{}. Ningún nombre cambia todavía.", count(changes.len(), "archivo", "archivos")),
                (_, 0) => format!("{changed} de {} cambian de nombre.", count(changes.len(), "archivo", "archivos")),
                _ => format!("{} sin resolver. No se renombra nada hasta que no quede ninguno.", count(conflicts, "conflicto", "conflictos")),
            });
            if conflicts > 0 {
                only_conflicts = ui.check("only-conflicts", "Ver solo los conflictos", false);
            }
        });
        let shown: Vec<(usize, &Change)> = changes.iter().enumerate().filter(|(_, change)| !only_conflicts || change.problem.is_some()).collect();
        let rows: Vec<Row> = shown.iter().take(MAX_ROWS).map(|&(at, change)| preview(at, change)).collect();
        ui.table("list", &["Ahora", "Después", ""], &[1.0, 1.0, 0.0], rows);
        if shown.len() > MAX_ROWS {
            ui.note(&format!("Se muestran {MAX_ROWS} de {}. Los demás también se revisaron.", shown.len()));
        }
    }
    ui.keep(state);
}

fn show_message(ui: &mut Ui, state: &State) {
    match &state.message {
        Some(Ok(text)) => ui.success(text),
        Some(Err(text)) => {
            ui.error(&Error::new(text.clone()), "");
        }
        None => {}
    }
}

fn preview(at: usize, change: &Change) -> Row {
    let name = |path: &PathBuf| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let after = match (change.problem, change.warning) {
        (Some(problem), _) => Cell::new(name(&change.to)).note(problem).tone(Tone::Danger),
        (None, Some(warning)) => Cell::new(name(&change.to)).note(format!("En Windows no valdría: {warning}")).tone(Tone::Warning),
        _ if change.is_needed() => Cell::new(name(&change.to)).tone(Tone::Accent),
        _ => Cell::new("Sin cambios").tone(Tone::Muted),
    };
    let old = name(&change.from);
    let remove = Cell { button: format!("remove:{at}"), ..Cell::new(format!("Quitar {old}")).note("close") };
    Row::from(vec![Cell::new(old), after, remove])
}

/// The files that are directly in a folder. The hidden ones are left out.
fn add_folder(ui: &mut Ui, state: &mut State, folders: &[crate::ui::Picked]) {
    let mut added = Vec::new();
    for folder in folders {
        let crate::ui::PickedSource::Path(path) = &folder.source else { continue };
        match std::fs::read_dir(path) {
            Ok(entries) => added.extend(entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file())).map(|entry| entry.path())),
            Err(error) => {
                ui.error(&Error::new(format!("No se pudo leer la carpeta: {}", crate::files::disk::explain(&error))), "");
            }
        }
    }
    for path in added {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let picked = crate::ui::Picked { name: name.clone(), mime: String::new(), source: crate::ui::PickedSource::Path(path) };
        if let Ok(source) = crate::files::work::Source::new(&picked)
            && !name.starts_with('.')
            && state.files.list.len() < MAX_FILES
            && !state.files.list.iter().any(|known| known.place == source.place)
        {
            state.files.list.push(source);
        }
    }
    state.message = None;
    state.undo = None;
}

fn sort(files: &mut Files, order: usize) {
    match order {
        0 => files.list.sort_by(|a, b| natural_order(&a.name, &b.name)),
        1 => files.list.sort_by_cached_key(|file| file.path().and_then(|path| path.metadata().ok()?.modified().ok())),
        _ => {}
    }
}

fn rules(ui: &mut Ui) -> Result<Rules, Error> {
    let mut rules = Rules::default();
    ui.flow(|ui| {
        ui.input("find", "Buscar", 170);
        ui.input("replace", "Cambiar por", 170).placeholder("Nada");
        rules.matches_case = ui.check("matches-case", "Distinguir mayúsculas", false);
    });
    ui.flow(|ui| {
        ui.input("prefix", "Antes", 130);
        ui.input("suffix", "Después", 130);
        ui.input("extension", "Extensión nueva", 90).placeholder("La misma");
    });
    let case = ui.select("case", "Mayúsculas", &["Sin cambiar mayúsculas", "todo en minúsculas", "TODO EN MAYÚSCULAS", "Cada Palabra Con Mayúscula", "Solo la primera letra"]);
    rules.case = [Case::Keep, Case::Lower, Case::Upper, Case::Words, Case::Sentence][case];
    rules.find = ui.text("find").to_string();
    rules.replace = ui.text("replace").to_string();
    rules.prefix = ui.text("prefix").to_string();
    rules.suffix = ui.text("suffix").to_string();
    rules.extension = ui.text("extension").to_string();
    if ui.check("numbers", "Numerar", false) {
        ui.default_text("start", "1");
        ui.default_text("digits", "2");
        ui.default_text("separator", " ");
        let start = number(ui, "start", "Empezar en", 0, 999_999_999);
        let digits = number(ui, "digits", "Cifras", 1, 9);
        let position = ui.segmented("position", "Lugar del número", &["Al final", "Al principio", "En lugar del nombre"]);
        ui.flow(|ui| {
            ui.input("start", "Empezar en", 80).invalid(start.is_err());
            ui.input("digits", "Cifras", 50).invalid(digits.is_err());
            if position < 2 {
                ui.input("separator", "Separador", 60);
            }
        });
        rules.numbering = Some(Numbering { start: start?, digits: digits? as usize, position: [Position::After, Position::Before, Position::Instead][position], separator: ui.text("separator").to_string() });
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::Driver;

    #[test]
    fn renames_and_undoes() {
        let scratch = Scratch::new();
        let paths: Vec<_> = ["IMG_10.JPG", "IMG_2.JPG", "IMG_1.JPG"].iter().map(|name| scratch.file(name, *name)).collect();
        let mut tool = Driver::new(show);
        tool.send("files", pick(&paths.iter().map(|path| &**path).collect::<Vec<_>>()));
        assert!(tool.view.find("run").unwrap().disabled);
        tool.type_in("find", "img_").type_in("replace", "Foto ").type_in("extension", "jpg").check("numbers", true).choose("position", 2).type_in("prefix", "Viaje ");
        let names = |tool: &Driver, column: usize| tool.view.find("list").unwrap().rows.iter().map(|row| row.cells[column].text.clone()).collect::<Vec<_>>();
        assert_eq!((names(&tool, 0), names(&tool, 1)), (vec!["IMG_1.JPG".to_owned(), "IMG_2.JPG".into(), "IMG_10.JPG".into()], vec!["Viaje 01.jpg".to_owned(), "Viaje 02.jpg".into(), "Viaje 03.jpg".into()]));
        assert_eq!(list(&scratch.0).len(), 3);
        assert_eq!(tool.view.find("run").unwrap().label, "Renombrar 3 archivos");
        tool.click("run");
        settle(&mut tool);
        assert_eq!(list(&scratch.0), ["Viaje 01.jpg", "Viaje 02.jpg", "Viaje 03.jpg"]);
        assert_eq!(std::fs::read_to_string(scratch.0.join("Viaje 03.jpg")).unwrap(), "IMG_10.JPG");
        assert_eq!(&*tool.view.find("success").unwrap().text, "3 archivos con nombre nuevo");
        // It would number them again.
        assert!(tool.view.find("run").unwrap().disabled);
        assert_eq!(names(&tool, 1), ["Sin cambios"; 3]);
        // Another option allows it, and the last ones can still be undone with another list.
        tool.type_in("suffix", "x");
        assert!(!tool.view.find("run").unwrap().disabled);
        tool.type_in("suffix", "").click("remove:0");
        tool.click("undo");
        settle(&mut tool);
        assert_eq!(list(&scratch.0), ["IMG_1.JPG", "IMG_10.JPG", "IMG_2.JPG"]);
        assert!(tool.view.find("undo").is_none());
        assert_eq!(names(&tool, 0), ["IMG_2.JPG", "IMG_10.JPG"]);
        assert!(!tool.view.find("run").unwrap().disabled);
    }

    #[test]
    fn a_conflict_stops_everything() {
        let scratch = Scratch::new();
        let paths: Vec<_> = ["a1", "a2", "b"].iter().map(|name| scratch.file(name, "")).collect();
        let mut tool = Driver::new(show);
        tool.send("folder-files", pick(&[&scratch.0]));
        assert_eq!(tool.view.find("list").unwrap().rows.len(), paths.len());
        tool.type_in("find", "a1").type_in("replace", "b");
        assert!(tool.view.find("run").unwrap().disabled);
        assert_eq!(tool.view.find("list").unwrap().rows[0].cells[1].note, "Otro de la lista queda con el mismo nombre");
        tool.check("only-conflicts", true);
        assert_eq!(tool.view.find("list").unwrap().rows.len(), 2);
        tool.click("remove:2");
        assert_eq!(tool.view.find("list").unwrap().rows[0].cells[1].note, "Ya hay un archivo con ese nombre");
        tool.type_in("replace", "").check("numbers", true).type_in("digits", "0");
        assert!(tool.error().unwrap().contains("Cifras"));
        assert_eq!(list(&scratch.0), ["a1", "a2", "b"]);
    }
}
