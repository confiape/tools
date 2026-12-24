//! Opens and makes ZIP, TAR and 7z archives.

use std::collections::HashSet;

use crate::error::Error;
use crate::files::archive::{Entry, Format, Listing, Task};
use crate::files::{Found, Task as Work, names};
use crate::fuzzy;
use crate::tools::file_panel::{Accepts, Files, Findings, MAX_ROWS, Output, count, saving, show_progress, size};
use crate::ui::{Cell, Row, Tone, Ui};

const OPEN: Accepts = Accepts { label: "Elige un archivo comprimido", extensions: &[], several: false, folders: false };
const CREATE: Accepts = Accepts { label: "Elige los archivos", extensions: &[], several: true, folders: true };

#[derive(Default)]
struct Side {
    files: Files,
    findings: Findings,
    output: Output,
}

#[derive(Default)]
struct State {
    open: Side,
    create: Side,
    /// Paths that the user marked.
    chosen: HashSet<String>,
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    let is_busy = state.open.output.is_busy() || state.create.output.is_busy();
    if ui.changed("mode") && is_busy {
        // The screen would hide what is running.
        ui.set_choice("mode", usize::from(state.create.output.is_busy()));
    }
    if ui.segmented("mode", "Qué hacer", &["Abrir", "Crear"]) == 0 {
        open(ui, &mut state);
    } else {
        create(ui, &mut state.create);
    }
    ui.keep(state);
}

fn open(ui: &mut Ui, state: &mut State) {
    let side = &mut state.open;
    side.output.update(ui);
    if side.files.update(ui, OPEN) {
        side.output.clear();
        state.chosen.clear();
        ui.set_text("filter", "");
    }
    side.findings.update(ui, &side.files.list, || Work::Archive(Task::List));
    side.files.show(ui, OPEN, false, &|_| None);
    let Some(file) = side.files.list.first().cloned() else {
        ui.note("Abre ZIP, 7z, TAR, TAR.GZ, TAR.BZ2, TAR.XZ y GZ. También los que son un ZIP con otro nombre, como DOCX, EPUB o APK.");
        return;
    };
    if let Some((part, label)) = side.findings.progress() {
        return show_progress(ui, part, if label.is_empty() { "Leyendo el contenido" } else { &label });
    }
    let listing = match side.findings.get(&file) {
        Some(Ok(Found::Archive(listing))) => listing,
        Some(Err(error)) => {
            ui.error(&Error::new(error.clone()), "");
            return;
        }
        _ => return,
    };
    ui.note(&describe(listing));
    let blocked = listing.entries.iter().filter(|entry| entry.problem.is_some()).count();
    if blocked > 0 {
        ui.warnings(vec![if blocked == 1 { "Un elemento no se extraerá. La lista dice por qué.".into() } else { format!("{blocked} elementos no se extraerán. La lista dice por qué.") }]);
    }

    let filter = fuzzy::normalize(ui.text("filter").trim());
    let found: Vec<&Entry> = listing.entries.iter().filter(|entry| filter.is_empty() || fuzzy::normalize(&entry.path).contains(&filter)).collect();
    if let Some(at) = ui.clicked_with("entry:").and_then(|at| at.parse::<usize>().ok())
        && let Some(entry) = listing.entries.get(at)
    {
        toggle(&mut state.chosen, listing, entry);
    }
    let files_found = || found.iter().filter(|entry| entry.problem.is_none());
    if ui.clicked("choose-all") {
        state.chosen.extend(files_found().map(|entry| entry.path.clone()));
    } else if ui.clicked("choose-none") {
        state.chosen.clear();
    }

    // Before the list, which can be long.
    side.output.show_folder(ui, &side.files.list);
    let can_extract = listing.entries.iter().any(|entry| entry.problem.is_none());
    if ui.clicked("run") && can_extract {
        let only = (!state.chosen.is_empty()).then(|| state.chosen.clone());
        let name = names::stem(&file.name);
        let name = if names::extension(name) == "tar" { names::stem(name) } else { name };
        side.output.start(ui, Work::Archive(Task::Extract(only)), std::slice::from_ref(&file), name, true);
    }
    let label = if state.chosen.is_empty() { "Extraer todo".into() } else { format!("Extraer {}", count(listing.entries.iter().filter(|entry| !entry.is_folder && state.chosen.contains(&entry.path)).count(), "archivo marcado", "archivos marcados")) };
    side.output.show(ui, "run", &label, can_extract);
    ui.note("Siempre se extrae en una carpeta nueva.");

    ui.query("filter", "Buscar").placeholder("Buscar en el contenido");
    ui.flow(|ui| {
        if found.len() > MAX_ROWS {
            ui.note(&format!("Se muestran {MAX_ROWS} de {}. Busca para ver los demás.", found.len()));
        }
        ui.button("choose-all", if filter.is_empty() { "Marcar todo" } else { "Marcar lo encontrado" }, "check").disabled(files_found().next().is_none());
        ui.button("choose-none", "Desmarcar todo", "close").disabled(state.chosen.is_empty());
    });
    let first = listing.entries.as_ptr();
    let rows = found.iter().take(MAX_ROWS).map(|entry| {
        // Position in the whole list, from its address.
        let at = (std::ptr::from_ref::<Entry>(entry) as usize - first as usize) / std::mem::size_of::<Entry>();
        let mut name = Cell::new(if entry.path.is_empty() { "(sin nombre)" } else { &entry.path });
        let mut check = Cell::check(format!("entry:{at}"), entry.path.clone(), state.chosen.contains(&entry.path));
        if let Some(problem) = &entry.problem {
            name = name.note(format!("No se extrae: {problem}")).tone(Tone::Danger);
            check = Cell::default();
        }
        Row::from(vec![check, name, Cell::new(if entry.is_folder { "Carpeta".into() } else { size(entry.size) }).tone(Tone::Muted)])
    });
    let rows: Vec<Row> = rows.collect();
    if rows.is_empty() {
        ui.note(if listing.entries.is_empty() { "Está vacío." } else { "Nada coincide con la búsqueda." });
    } else {
        ui.table("entries", &["", "Nombre", "Tamaño"], &[0.0, 1.0, 100.0], rows);
    }
}

/// Files inside a folder of the archive.
fn inside<'a>(listing: &'a Listing, folder: &Entry) -> impl Iterator<Item = &'a Entry> {
    let prefix = format!("{}/", folder.path.trim_end_matches(['/', '\\'])).replace('\\', "/");
    listing.entries.iter().filter(move |entry| !entry.is_folder && entry.problem.is_none() && entry.path.replace('\\', "/").starts_with(&prefix))
}

/// A folder goes with everything it has.
fn toggle(chosen: &mut HashSet<String>, listing: &Listing, entry: &Entry) {
    let adds = !chosen.contains(&entry.path);
    let mut paths = vec![entry.path.clone()];
    if entry.is_folder {
        paths.extend(inside(listing, entry).map(|entry| entry.path.clone()));
    }
    for path in paths {
        if adds {
            chosen.insert(path);
        } else {
            chosen.remove(&path);
        }
    }
    if !adds {
        // The folders that had it are not complete any more.
        chosen.retain(|path| !(entry.path.len() > path.len() && entry.path.starts_with(path.as_str()) && (path.ends_with(['/', '\\']) || entry.path[path.len()..].starts_with(['/', '\\']))));
    }
}

fn describe(listing: &Listing) -> String {
    let files = listing.entries.iter().filter(|entry| !entry.is_folder);
    let (number, total) = files.fold((0, 0_u64), |(number, total), entry| (number + 1, total.saturating_add(entry.size)));
    let sizes = if total == 0 { size(listing.packed) } else { format!("{} comprimidos en {} ({})", size(total), size(listing.packed), saving(total, listing.packed)) };
    format!("{}: {}, {sizes}", listing.format, count(number, "archivo", "archivos"))
}

const FORMATS: [Format; 3] = [Format::Zip, Format::TarGz, Format::SevenZ];

fn create(ui: &mut Ui, side: &mut Side) {
    side.output.update(ui);
    if side.files.update(ui, CREATE) {
        side.output.clear();
    }
    side.files.show(ui, CREATE, false, &|_| None);
    if ui.env.has_folders() {
        ui.flow(|ui| {
            ui.pick_folder("folder", "Añadir una carpeta");
        });
    }
    let Some(first) = side.files.list.first().cloned() else { return };
    let format = FORMATS[ui.labelled("format", "Formato", &["ZIP", "TAR.GZ", "7z"])];
    ui.note(match format {
        Format::Zip => "Se abre en cualquier sistema.",
        Format::TarGz => "El habitual en Linux. Guarda los permisos para ejecutar.",
        Format::SevenZ => "Suele ocupar menos, pero tarda más y no todos lo pueden abrir.",
    });
    let is_folder = first.path().is_some_and(std::path::Path::is_dir);
    let default = if side.files.list.len() > 1 { "archivos" } else if is_folder { &first.name } else { names::stem(&first.name) };
    ui.flow(|ui| {
        ui.input("name", "Nombre", 240).placeholder(default);
    });
    let name = ui.text("name");
    let name = if name.trim().is_empty() { default } else { name.trim() };
    let ending = format!(".{}", format.extension());
    let name = if name.to_lowercase().ends_with(&ending) { name.to_owned() } else { format!("{name}{ending}") };
    side.output.show_folder(ui, &side.files.list);
    if ui.clicked("run") {
        side.output.start(ui, Work::Archive(Task::Create { format, name: name.clone() }), &side.files.list, "", false);
    }
    side.output.show(ui, "run", &format!("Crear {name}"), true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::{Driver, Event};

    #[test]
    fn creates_and_extracts_what_is_marked() {
        let scratch = Scratch::new();
        std::fs::create_dir_all(scratch.0.join("dir/sub")).unwrap();
        std::fs::write(scratch.0.join("dir/uno.txt"), "1").unwrap();
        std::fs::write(scratch.0.join("dir/sub/dos.txt"), "2").unwrap();
        let mut tool = Driver::new(show);
        tool.choose("mode", 1).send("files", pick(&[&scratch.0.join("dir")]));
        for (format, name) in [(0, "dir.zip"), (1, "dir.tar.gz"), (2, "dir.7z")] {
            tool.choose("format", format).click("run");
            settle(&mut tool);
            assert!(tool.view.find("success").unwrap().text.starts_with(&format!("Guardado: {name}, ")), "{:?}", tool.error());
        }
        let mut tool = Driver::new(show);
        for (name, folder) in [("dir.zip", "dir (1)"), ("dir.tar.gz", "dir (2)"), ("dir.7z", "dir (3)")] {
            tool.send("files", pick(&[&scratch.0.join(name)]));
            settle(&mut tool);
            tool.type_in("filter", "SUB");
            assert_eq!(tool.view.find("entries").unwrap().rows.len(), 2);
            let folder_check = tool.view.find("entries").unwrap().rows[0].cells[0].button.clone();
            tool.click(&folder_check);
            assert!(tool.view.find("entries").unwrap().rows.iter().all(|row| row.cells[0].check == Some(true)));
            tool.click("run");
            settle(&mut tool);
            assert_eq!(list(&scratch.0.join(folder)), ["dir/", "dir/sub/", "dir/sub/dos.txt"], "{name} {:?}", tool.error());
            tool.click(&folder_check);
            assert_eq!(tool.view.find("run").unwrap().label, "Extraer todo");
        }
    }

    #[test]
    fn tells_what_it_cannot_open() {
        let scratch = Scratch::new();
        let mut tool = Driver::new(show);
        tool.send("files", pick(&[&scratch.file("a.zip", "hola")]));
        settle(&mut tool);
        assert!(tool.error().unwrap().contains("formato conocido"));
        tool.send("", Event::Tick);
        assert!(tool.view.find("run").is_none());
    }
}
