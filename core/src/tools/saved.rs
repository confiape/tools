//! What to do with the files that a tool saved: open them, find them and share them. The
//! same for all the tools.

use crate::env::SavedFile;
use crate::error::Error;
use crate::files::names::is_program;
use crate::tools::file_panel::MAX_ROWS;
use crate::ui::{Cell, Event, Row, Ui};

/// Remembers why the last action failed.
#[derive(Debug, Default)]
pub struct Opener {
    error: Option<String>,
}

fn can_open(file: &SavedFile) -> bool {
    file.is_reachable() && (file.is_folder() || !is_program(&file.name))
}

impl Opener {
    /// Applies the last event. `file` gives the one of a row, or the only one.
    pub fn update(&mut self, ui: &Ui, file: impl Fn(Option<usize>) -> Option<SavedFile>, all: impl Fn() -> Vec<SavedFile>) {
        let at = if ui.clicked("open") { Some(None) } else { ui.clicked_with("open:").and_then(|at| at.parse().ok()).map(Some) };
        let result = if let Some(at) = at {
            // Never one that came as something else and is a program.
            file(at).filter(can_open).map(|file| ui.env.open_saved(&file))
        } else if ui.clicked("open-folder") {
            all().last().map(|file| ui.env.show_saved(file))
        } else if ui.clicked("share") {
            let files: Vec<SavedFile> = all().into_iter().filter(SavedFile::is_reachable).collect();
            (!files.is_empty()).then(|| ui.env.share_saved(&files))
        } else {
            if !matches!(ui.event_of(""), Some(Event::Tick)) {
                self.error = None;
            }
            return;
        };
        self.error = result.and_then(std::result::Result::err);
    }

    /// The same when the files are at hand.
    pub fn update_with(&mut self, ui: &Ui, files: &[SavedFile]) {
        self.update(ui, |at| files.get(at.unwrap_or_default()).cloned(), || files.to_vec());
    }

    /// The buttons, and with several files, all of them.
    pub fn show(&self, ui: &mut Ui, files: &[SavedFile]) {
        if files.len() > 1 {
            self.show_files(ui, files);
        }
        self.show_actions(ui, files, "");
    }

    /// All of them, and pressing one opens it.
    pub fn show_files(&self, ui: &mut Ui, files: &[SavedFile]) {
            let rows = files.iter().take(MAX_ROWS).enumerate().map(|(at, file)| openable(Row::from(vec![Cell::new(&file.name)]), file, at));
            ui.table("saved", &["Pulsa un archivo para abrirlo"], &[1.0], rows.collect());
            if files.len() > MAX_ROWS {
                ui.note(&format!("Se muestran los primeros {MAX_ROWS}."));
            }
    }

    /// Only the buttons, with `prefix` before their ids. The files are already on the screen.
    pub fn show_actions(&self, ui: &mut Ui, files: &[SavedFile], prefix: &str) {
        if !files.iter().any(SavedFile::is_reachable) {
            return;
        }
        let has_share = ui.env.can_share();
        let is_folder = matches!(files, [file] if file.is_folder());
        let id = |name: &str| format!("{prefix}{name}");
        ui.flow(|ui| {
            if let [file] = files
                && can_open(file)
            {
                ui.button(&id("open"), if is_folder { "Abrir la carpeta nueva" } else if has_share { "Abrir" } else { "Abrir archivo" }, if is_folder { "folder" } else { "file" });
            }
            if has_share {
                ui.button(&id("share"), if files.len() > 1 { "Compartir todos" } else { "Compartir" }, "share");
                ui.button(&id("open-folder"), "Ver en Descargas", "folder");
            } else {
                ui.button(&id("open-folder"), if is_folder { "Mostrar dónde está" } else { "Abrir carpeta" }, "folder");
            }
        });
        if files.iter().any(|file| is_program(&file.name) && !file.is_folder()) {
            ui.note("Los programas no se abren desde aquí. Ejecútalos tú solo si confías en quien los hizo.");
        }
        if let Some(error) = &self.error {
            ui.error(&Error::new(format!("No se pudo abrir: {error}")), "");
        }
    }
}

/// Pressing the row opens the file, if it can be opened.
pub fn openable(mut row: Row, file: &SavedFile, at: usize) -> Row {
    if can_open(file) {
        row.action = format!("open:{at}");
        row.label = format!("Abrir {}", file.name);
    }
    row
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::env::Env;
    use crate::ui::{Driver, View};
    use std::sync::{Arc, Mutex};

    /// Writes down what it is asked to do.
    #[derive(Default)]
    pub struct Desk {
        pub done: Mutex<Vec<String>>,
        pub is_phone: bool,
    }

    impl Env for Desk {
        fn setting(&self, _: &str) -> Option<String> {
            None
        }
        fn set_setting(&self, _: &str, _: &str) {}
        fn can_share(&self) -> bool {
            self.is_phone
        }
        fn open_saved(&self, file: &SavedFile) -> Result<(), String> {
            self.done.lock().unwrap().push(format!("open {}", file.name));
            if file.name.ends_with(".raro") { Err("ninguna aplicación abre este tipo de archivo".into()) } else { Ok(()) }
        }
        fn show_saved(&self, file: &SavedFile) -> Result<(), String> {
            self.done.lock().unwrap().push(format!("folder {}", file.name));
            Ok(())
        }
        fn share_saved(&self, files: &[SavedFile]) -> Result<(), String> {
            self.done.lock().unwrap().push(format!("share {}", files.len()));
            Ok(())
        }
    }

    fn file(name: &str) -> SavedFile {
        SavedFile { name: name.into(), uri: Some(format!("content://{name}")), path: None }
    }

    fn labels(view: &View) -> Vec<&str> {
        view.items().filter(|item| item.kind == crate::ui::Kind::Button).map(|item| item.label.as_str()).collect()
    }

    fn tool(files: fn() -> Vec<SavedFile>, is_phone: bool) -> (Driver, Arc<Desk>) {
        thread_local! { static FILES: std::cell::Cell<fn() -> Vec<SavedFile>> = const { std::cell::Cell::new(Vec::new) }; }
        FILES.set(files);
        let desk = Arc::new(Desk { is_phone, ..Desk::default() });
        let show = |ui: &mut Ui| {
            let mut opener: Opener = ui.state();
            let files = FILES.get()();
            opener.update_with(ui, &files);
            opener.show(ui, &files);
            ui.keep(opener);
        };
        (Driver::with(desk.clone(), show), desk)
    }

    #[test]
    fn opens_a_single_file() {
        let (mut driver, desk) = tool(|| vec![file("a.pdf")], false);
        assert_eq!(labels(&driver.view), ["Abrir archivo", "Abrir carpeta"]);
        driver.click("open").click("open-folder");
        assert_eq!(*desk.done.lock().unwrap(), ["open a.pdf", "folder a.pdf"]);
        let (mut driver, desk) = tool(|| vec![file("a.pdf")], true);
        assert_eq!(labels(&driver.view), ["Abrir", "Compartir", "Ver en Descargas"]);
        driver.click("share");
        assert_eq!(*desk.done.lock().unwrap(), ["share 1"]);
    }

    #[test]
    fn opens_the_file_of_a_row() {
        let (mut driver, desk) = tool(|| vec![file("a.pdf"), file("b.exe"), file("c.raro")], true);
        assert_eq!(labels(&driver.view), ["Compartir todos", "Ver en Descargas"]);
        let actions: Vec<String> = driver.view.find("saved").unwrap().rows.iter().map(|row| row.action.clone()).collect();
        assert_eq!(actions, ["open:0", "", "open:2"]);
        driver.press("open:2");
        assert_eq!(driver.error(), Some("No se pudo abrir: ninguna aplicación abre este tipo de archivo"));
        driver.press("open:0");
        assert_eq!(driver.error(), None);
        // Not even if it is asked for.
        driver.press("open:1");
        driver.press("open:9");
        assert_eq!(*desk.done.lock().unwrap(), ["open c.raro", "open a.pdf"]);
    }

    #[test]
    fn does_not_run_programs() {
        let (mut driver, desk) = tool(|| vec![file("factura.pdf.EXE")], false);
        assert_eq!(labels(&driver.view), ["Abrir carpeta"]);
        driver.press("open");
        assert!(desk.done.lock().unwrap().is_empty());
        let (driver, _) = tool(|| vec![SavedFile { name: "a.txt".into(), ..SavedFile::default() }], false);
        assert_eq!(labels(&driver.view), [""; 0]);
    }

    /// The save button of any tool.
    #[test]
    fn offers_what_a_save_button_left() {
        let desk = Arc::new(Desk::default());
        let mut driver = Driver::with(desk.clone(), |ui| {
            ui.panel("text", "Texto");
            let text = ui.text("text");
            ui.output("Resultado", text).save("a.txt");
            ui.note("después");
        });
        driver.type_in("text", "hola").send("out:Resultado", Event::Saved(file("a.txt")));
        assert_eq!(driver.view.sections[2].items[0].id, "saved/open");
        assert_eq!(driver.output("Resultado"), "hola");
        driver.click("saved/open").click("saved/open-folder");
        assert_eq!(*desk.done.lock().unwrap(), ["open a.txt", "folder a.txt"]);
        // It is not the same any more.
        driver.type_in("text", "otro");
        assert!(driver.view.find("saved/open").is_none());
    }
}
