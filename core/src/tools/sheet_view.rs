//! Shows a workbook of Excel, a part of a sheet at a time.

use std::time::Duration;

use crate::error::Error;
use crate::files::sheet::{COLUMNS, MAX_MATCHES, Matches, Place, ROWS, Shown, Task, letters, name, place};
use crate::files::work::Work;
use crate::files::{Found, Task as Any};
use crate::text::group;
use crate::tools::file_panel::{Accepts, Files, Output, SHEETS};
use crate::ui::{Cell, Row, Ui};

const ONE: Accepts = Accepts { label: "Elige un Excel (.xlsx)", extensions: SHEETS, several: false, folders: false };
const REFRESH: Duration = Duration::from_millis(30);
/// Matches on the screen, with a button each.
const LISTED: usize = 20;
/// Pixels of a column without a width of its own, and the limits of the others.
const WIDTH: f32 = 96.0;
const WIDTHS: (f32, f32) = (56.0, 360.0);

#[derive(Default)]
struct State {
    files: Files,
    /// The one that the user chose. Until then, the first one.
    sheet: Option<usize>,
    from: Place,
    /// Stays on the screen until the part that is wanted is ready.
    shown: Option<Shown>,
    failed: Option<String>,
    work: Option<Work>,
    /// The cell whose whole text is seen.
    selected: Option<Place>,
    search: Option<Work>,
    matches: Option<Result<Matches, String>>,
    output: Output,
}

fn only(result: Result<crate::files::work::Outcome, String>) -> Result<Found, String> {
    result.and_then(|outcome| outcome.items.into_iter().next().unwrap_or_else(|| Err("No se pudo leer la hoja".into())))
}

impl State {
    /// The first cell of the part that has another one.
    fn part_of(place: Place) -> Place {
        (place.0 / ROWS * ROWS, place.1 / COLUMNS * COLUMNS)
    }

    /// Reads the part that is wanted. Dropping the work before stops it, so a late one never replaces it.
    fn load(&mut self, ui: &Ui) {
        self.failed = None;
        self.work = self.files.list.first().map(|file| {
            let size = self.shown.as_ref().filter(|shown| Some(shown.sheet) == self.sheet).map(|shown| shown.size);
            Work::start(&ui.env, Any::Sheet(Task::Show { sheet: self.sheet, from: self.from, size }), vec![file.clone()], None)
        });
    }

    fn go(&mut self, ui: &Ui, place: Place) {
        self.selected = Some(place);
        if self.from != Self::part_of(place) {
            self.from = Self::part_of(place);
            self.load(ui);
        }
    }

    fn find(&mut self, ui: &Ui) {
        (self.search, self.matches) = (None, None);
        let text = ui.text("find");
        if let (Some(shown), Some(file)) = (&self.shown, self.files.list.first())
            && !text.trim().is_empty()
        {
            self.search = Some(Work::start(&ui.env, Any::Sheet(Task::Find { sheet: self.sheet.unwrap_or(shown.sheet), text: text.to_string() }), vec![file.clone()], None));
        }
    }

    fn apply(&mut self, ui: &mut Ui) {
        if self.files.update(ui, ONE) {
            *self = Self { files: std::mem::take(&mut self.files), output: std::mem::take(&mut self.output), ..Self::default() };
            self.output.clear();
            for id in ["find", "go"] {
                ui.set_text(id, "");
            }
            self.load(ui);
        }
        if let Some(result) = Work::take_result(&mut self.work) {
            match only(result) {
                Ok(Found::Sheet(shown)) => {
                    let is_new = self.sheet.is_none();
                    self.sheet = Some(shown.sheet);
                    if is_new {
                        ui.set_choice("sheet", shown.sheet);
                    }
                    self.shown = Some(shown);
                }
                Ok(_) => unreachable!("the task only gives cells"),
                Err(error) => self.failed = Some(error),
            }
        }
        if let Some(result) = Work::take_result(&mut self.search) {
            self.matches = Some(only(result).map(|found| if let Found::Matches(matches) = found { matches } else { Matches::default() }));
        }
        let Some(shown) = &self.shown else { return };
        let (size, sheets) = (shown.size, shown.sheets.len());
        if ui.changed("sheet") && ui.choice("sheet") < sheets {
            self.sheet = Some(ui.choice("sheet"));
            (self.from, self.selected) = ((0, 0), None);
            self.output.clear();
            self.load(ui);
            self.find(ui);
        } else if ui.typed("find").is_some() {
            self.find(ui);
        } else if ui.typed("go").is_some() {
            if let Some(place) = place(&ui.text("go")).filter(|place| place.0 < size.0 && place.1 < size.1) {
                self.go(ui, place);
            }
        } else if let Some(place) = ui.clicked_with("cell:").or_else(|| ui.clicked_with("match:")).and_then(|name| place(&name)) {
            self.go(ui, place);
        } else {
            let from = self.from;
            for (id, wanted) in [
                ("up", (from.0.saturating_sub(ROWS), from.1)),
                ("down", (from.0 + ROWS, from.1)),
                ("left", (from.0, from.1.saturating_sub(COLUMNS))),
                ("right", (from.0, from.1 + COLUMNS)),
            ] {
                if ui.clicked(id) && wanted != from && wanted.0 < size.0 && wanted.1 < size.1 {
                    (self.from, self.selected) = (wanted, None);
                    self.load(ui);
                }
            }
        }
    }

    fn show_sheet(&self, ui: &mut Ui, shown: &Shown) {
        let names: Vec<String> = shown.sheets.iter().map(|sheet| if sheet.is_hidden { format!("{} (oculta)", sheet.name) } else { sheet.name.clone() }).collect();
        ui.flow(|ui| {
            ui.select("sheet", "Hoja", &names.iter().map(String::as_str).collect::<Vec<_>>());
            ui.input("find", "Buscar", 200);
            let wanted = ui.text("go");
            let is_there = place(&wanted).is_some_and(|place| place.0 < shown.size.0 && place.1 < shown.size.1);
            ui.input("go", "Ir a la celda", 90).invalid(!wanted.trim().is_empty() && !is_there).placeholder("B7");
        });
        self.show_matches(ui);
        // While another part is read, the one before stays, but not under the name of another sheet.
        if self.sheet != Some(shown.sheet) {
            if self.failed.is_none() {
                ui.progress("Leyendo la hoja…", -1.0);
            }
            return;
        }
        if shown.size == (0, 0) {
            ui.note("La hoja no tiene celdas con datos. Los gráficos y las imágenes no se muestran.");
            return;
        }
        let end = ((shown.from.0 + ROWS).min(shown.size.0), (shown.from.1 + COLUMNS).min(shown.size.1));
        ui.flow(|ui| {
            if shown.size.0 > ROWS {
                ui.button("up", "Filas anteriores", "").disabled(self.from.0 == 0);
                ui.button("down", "Filas siguientes", "").disabled(self.from.0 + ROWS >= shown.size.0);
            }
            if shown.size.1 > COLUMNS {
                ui.button("left", "Columnas anteriores", "").disabled(self.from.1 == 0);
                ui.button("right", "Columnas siguientes", "").disabled(self.from.1 + COLUMNS >= shown.size.1);
            }
            let number = |number: u32| group(u64::from(number));
            ui.status(&format!("Filas {} a {} de {} · Columnas {} a {} de {}", number(shown.from.0 + 1), number(end.0), number(shown.size.0), letters(shown.from.1), letters(end.1 - 1), number(shown.size.1)));
        });
        if let Some(place) = self.selected
            && let Some(cell) = shown.cells.iter().find(|cell| cell.place == place)
        {
            ui.output(&format!("Celda {}", name(place)), cell.text.as_str()).lines(2);
        }
        let mut rows: Vec<Row> = (shown.from.0..end.0).map(|row| Row { label: (row + 1).to_string(), ..Row::from(vec![Cell::default(); (end.1 - shown.from.1) as usize]) }).collect();
        for found in &shown.cells {
            let (Some(row), Some(column)) = (found.place.0.checked_sub(shown.from.0), found.place.1.checked_sub(shown.from.1)) else { continue };
            if let Some(cell) = rows.get_mut(row as usize).and_then(|row| row.cells.get_mut(column as usize)) {
                cell.text.clone_from(&found.text);
                cell.is_right = found.is_number;
                cell.button = format!("cell:{}", name(found.place));
            }
        }
        let chosen = self.selected.filter(|place| (shown.from.0..end.0).contains(&place.0) && (shown.from.1..end.1).contains(&place.1));
        let chosen = chosen.map(|place| ((place.0 - shown.from.0) as usize, (place.1 - shown.from.1) as usize));
        let copied = rows.iter().map(|row| row.cells.iter().map(|cell| cell.text.replace(['\t', '\n'], " ")).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n");
        let widths = shown.widths.iter().take((end.1 - shown.from.1) as usize).map(|&width| if width > 0.0 { (width * 7.5 + 12.0).clamp(WIDTHS.0, WIDTHS.1) } else { WIDTH }).collect();
        let header = (shown.from.1..end.1).map(letters).collect();
        ui.sheet("cells", &shown.sheets[shown.sheet].name, header, widths, rows, chosen);
        ui.flow(|ui| ui.copy_button("copy", "Copiar lo que se ve", copied));
    }

    fn show_matches(&self, ui: &mut Ui) {
        if self.search.is_some() {
            ui.progress("Buscando…", -1.0);
        }
        match &self.matches {
            None => {}
            Some(Err(error)) => drop(ui.error(&Error::new(error.clone()), "")),
            Some(Ok(matches)) if matches.total == 0 => ui.note("No está en esta hoja."),
            Some(Ok(matches)) => {
                let extra = if matches.total > LISTED { format!(". Se muestran las primeras {LISTED}") } else { String::new() };
                ui.note(&format!("{}{extra}.", crate::tools::file_panel::count(matches.total, "celda", "celdas")));
                let rows = matches.cells.iter().take(LISTED.min(MAX_MATCHES)).map(|cell| {
                    let name = name(cell.place);
                    let text: String = cell.text.chars().take(120).collect();
                    Row { action: format!("match:{name}"), label: format!("Ir a {name}"), ..Row::from(vec![Cell::mono(name), Cell::new(text.replace('\n', " "))]) }
                });
                ui.table("matches", &[], &[90.0, 1.0], rows.collect());
            }
        }
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    state.output.update(ui);
    state.apply(ui);
    state.files.show(ui, ONE, false, &|_| None);
    if !state.files.list.is_empty() {
        if state.shown.is_none() && state.work.is_some() {
            ui.progress("Abriendo…", -1.0);
        }
        if let Some(error) = &state.failed {
            ui.error(&Error::new(error.clone()), "");
        }
        if let Some(shown) = &state.shown {
            state.show_sheet(ui, shown);
            if state.sheet == Some(shown.sheet) && shown.size != (0, 0) {
                state.output.show_folder(ui, &state.files.list);
                if ui.clicked("run") {
                    state.output.start(ui, Any::Sheet(Task::Csv { sheet: shown.sheet, size: shown.size }), &state.files.list, "", false);
                }
                state.output.show(ui, "run", "Guardar la hoja en CSV", true);
                ui.note("El CSV lleva los números sin redondear y las fechas como 2024-12-31.");
            }
        }
    }
    if state.work.is_some() || state.search.is_some() {
        ui.refresh_after(REFRESH);
    }
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::Scratch;
    use crate::files::sheet::tests::{sample, workbook};
    use crate::tools::file_panel::tests::{pick, screen, settle};
    use crate::ui::Driver;

    fn open(scratch: &Scratch, content: Vec<u8>) -> Driver {
        let path = scratch.file("libro.xlsx", content);
        let mut tool = Driver::new(show);
        tool.send("files", pick(&[&path]));
        settle(&mut tool);
        tool
    }

    fn cell<'a>(tool: &'a Driver, name: &str) -> Option<&'a Cell> {
        tool.view.find("cells")?.rows.iter().flat_map(|row| &row.cells).find(|cell| cell.button == format!("cell:{name}"))
    }

    fn status(tool: &Driver) -> &str {
        tool.view.items().filter(|item| item.id == "status").last().map_or("", |item| &item.text)
    }

    #[test]
    fn moves_through_the_sheets() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, sample());
        assert_eq!(tool.view.find("sheet").unwrap().options, ["Ventas", "oculta (oculta)", "Números"]);
        assert_eq!(status(&tool), "Filas 1 a 4 de 4 · Columnas A a D de 4");
        assert_eq!((&*cell(&tool, "C3").unwrap().text, cell(&tool, "C3").unwrap().is_right), ("S/ 1,234.50", true));
        assert!(tool.view.find("down").is_none() && cell(&tool, "C1").is_none());
        tool.choose("sheet", 2);
        assert!(tool.view.find("cells").is_none(), "the other sheet does not stay under this name");
        settle(&mut tool);
        assert_eq!(status(&tool), "Filas 1 a 50 de 120 · Columnas A a T de 30");
        tool.click("down").click("down");
        settle(&mut tool);
        tool.click("right");
        settle(&mut tool);
        assert_eq!((status(&tool), &*cell(&tool, "AD120").unwrap().text), ("Filas 101 a 120 de 120 · Columnas U a AD de 30", "12029"));
        assert!(tool.view.find("down").unwrap().disabled && tool.view.find("right").unwrap().disabled);
        // The keyboard can ask for it anyway.
        tool.press("down");
        assert_eq!(status(&tool), "Filas 101 a 120 de 120 · Columnas U a AD de 30");
        let sheet = tool.view.find("cells").unwrap();
        assert_eq!((&*sheet.options[0], &*sheet.rows[0].label, sheet.columns.len()), ("U", "101", 10));
    }

    #[test]
    fn finds_and_goes_to_a_cell() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, sample());
        tool.type_in("find", "linea");
        settle(&mut tool);
        assert_eq!(tool.view.find("matches").unwrap().rows.iter().map(|row| &*row.action).collect::<Vec<_>>(), ["match:D1", "match:C4"]);
        tool.press("match:D1");
        let sheet = tool.view.find("cells").unwrap();
        assert_eq!((tool.output("Celda D1"), sheet.selected, sheet.offset), ("dos\nlíneas, \"sí\"", 0, Some(3)));
        assert!(tool.view.find("copy").unwrap().text.starts_with("Fecha\tAvance total\t\tdos líneas"));
        // The search goes on in the other sheet, and the cell can be in another part.
        tool.choose("sheet", 2);
        settle(&mut tool);
        assert!(screen(&tool).contains("No está en esta hoja"));
        tool.type_in("go", "ad120");
        settle(&mut tool);
        assert_eq!((tool.output("Celda AD120"), tool.view.find("go").unwrap().invalid), ("12029", false));
        for wrong in ["AE1", "A121", "x!"] {
            tool.type_in("go", wrong);
            assert!(tool.view.find("go").unwrap().invalid && cell(&tool, "AD120").is_some());
        }
    }

    #[test]
    fn saves_the_sheet() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, sample());
        tool.choose("sheet", 1);
        settle(&mut tool);
        tool.click("run");
        settle(&mut tool);
        assert_eq!(scratch.list(), ["libro - oculta.csv", "libro.xlsx"]);
        assert_eq!(std::fs::read_to_string(scratch.0.join("libro - oculta.csv")).unwrap(), "100,101\n200,201\n");
    }

    #[test]
    fn tells_what_cannot_be_shown() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, b"nada".to_vec());
        assert_eq!(tool.error(), Some("«libro.xlsx» no es una hoja de cálculo .xlsx"));
        assert!(tool.view.find("sheet").is_none());
        // Another file starts again.
        let other = scratch.file("otro.xlsx", workbook(&[("a", "<sheetData/>")], &[]));
        tool.send("files", pick(&[&other]));
        settle(&mut tool);
        assert!(tool.error().is_none() && screen(&tool).contains("no tiene celdas con datos"));
        tool.click("remove:0");
        assert!(tool.view.find("sheet").is_none() && tool.view.refresh.is_none());
    }
}
