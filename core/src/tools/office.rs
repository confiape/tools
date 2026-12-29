//! Word and Excel to PDF, and a Word page by page. Both use a program of others that the user downloads here.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::Error;
use crate::files::disk::WorkFolder;
use crate::files::office::{self, NAME, PACKAGE, Package, SITE, VERSION};
use crate::files::work::{Source, Target, Work};
use crate::files::{Found, Task as Any};
use crate::net::Task;
use crate::tools::file_panel::{Accepts, DOCUMENTS, Files, OFFICE, Output, show_progress, size};
use crate::tools::pdf_view::Viewer;
use crate::ui::Ui;

const REFRESH: Duration = Duration::from_millis(100);
const SEVERAL: Accepts = Accepts { label: "Elige los Word y Excel", extensions: OFFICE, several: true, folders: false };
const ONE: Accepts = Accepts { label: "Elige un Word (.docx)", extensions: DOCUMENTS, several: false, folders: false };

/// Bytes that have come, and how it ended.
#[derive(Default)]
struct Download {
    done: u64,
    error: Option<String>,
}

/// The program that converts: whether it is here, its download and its end.
struct Component {
    package: Option<&'static Package>,
    download: Option<Task<Download>>,
    error: Option<String>,
}

impl Default for Component {
    fn default() -> Self {
        #[cfg(test)]
        let package = tests::PACKAGE.with(std::cell::Cell::get).or(PACKAGE);
        #[cfg(not(test))]
        let package = PACKAGE;
        Self { package, download: None, error: None }
    }
}

impl Component {
    /// Gives the program when it is ready. If it is not, explains what it is and offers its download.
    fn show(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let (Some(package), Some(cache)) = (self.package, ui.env.cache_folder()) else {
            ui.note("Esta herramienta solo está en Linux y Windows de 64 bits (x86-64).");
            return None;
        };
        if let Some(download) = self.download.take_if(|download| download.is_done()) {
            self.error = download.look(|state| state.error.take());
        }
        if ui.clicked("component:cancel") {
            // Dropping it stops it.
            self.download = None;
        }
        // The program is in its place a moment before the download ends.
        if self.download.is_none()
            && let Some(program) = office::installed(&cache, package)
        {
            return Some(program);
        }
        if ui.clicked("component:download") && self.download.is_none() {
            self.error = None;
            let cache = cache.clone();
            self.download = Some(Task::start("office", Download::default(), move |handle| {
                let result = office::install(&cache, package, handle.stop(), &|done| handle.update(|state| state.done = done));
                handle.update(|state| state.error = result.err().map(|error| error.message));
            }));
        }
        ui.heading("Hace falta un componente");
        ui.note(&format!(
            "La conversión la hace {NAME}, un programa libre de otro autor. Se descarga una sola vez de {SITE}: son {}, y ocupa {} en el disco. \
             Se comprueba que sea la versión {VERSION} exacta. Después funciona sin conexión, y tus documentos no salen de este equipo.",
            size(package.size),
            size(package.installed)
        ));
        if let Some(download) = &self.download {
            let done = download.look(|state| state.done);
            if done >= package.size {
                show_progress(ui, -1.0, "Instalando");
            } else {
                show_progress(ui, done as f32 / package.size as f32, "Descargando");
            }
            ui.flow(|ui| {
                ui.button("component:cancel", "Cancelar", "close");
            });
            ui.refresh_after(REFRESH);
        } else {
            ui.flow(|ui| {
                ui.button("component:download", &format!("Descargar {NAME}"), "save").main();
            });
        }
        if let Some(error) = &self.error {
            ui.error(&Error::new(error.clone()), "");
        }
        None
    }

    /// At the end of the tool, how to get rid of it. `is_busy` when it is in use.
    fn show_removal(&mut self, ui: &mut Ui, is_busy: bool) {
        let Some(package) = self.package else { return };
        if ui.details("component", &format!("Componente {NAME} {VERSION}")) {
            ui.flow(|ui| {
                ui.note(&format!("Ocupa {}. Si lo eliminas, se puede volver a descargar.", size(package.installed)));
                ui.button("component:remove", "Eliminar", "close").disabled(is_busy);
            });
        }
        if let Some(error) = &self.error {
            ui.error(&Error::new(error.clone()), "");
        }
    }

    /// Applies the click of its removal, before drawing.
    fn update(&mut self, ui: &Ui, is_busy: bool) {
        if ui.clicked("component:remove")
            && !is_busy
            && let Some(cache) = ui.env.cache_folder()
        {
            self.error = office::uninstall(&cache).err().map(|error| error.message);
        }
    }
}

fn task(program: &Path) -> Any {
    Any::Office(office::Task { program: program.into() })
}

#[derive(Default)]
struct Conversion {
    component: Component,
    files: Files,
    output: Output,
}

pub fn to_pdf(ui: &mut Ui) {
    let mut state: Conversion = ui.state();
    state.output.update(ui);
    if state.files.update(ui, SEVERAL) {
        state.output.clear();
    }
    state.component.update(ui, state.output.is_busy());
    let program = state.component.show(ui);
    // Files can come from outside before the program is here, and they wait.
    state.files.show(ui, SEVERAL, false, &|_| None);
    if let Some(program) = program {
        if !state.files.list.is_empty() {
            state.output.show_folder(ui, &state.files.list);
            if ui.clicked("run") {
                state.output.start(ui, task(&program), &state.files.list, "Convertidos a PDF", false);
            }
            state.output.show(ui, "run", "Convertir a PDF", true);
            ui.note("El resultado puede no ser idéntico al de Office: cambian algunas fuentes, gráficos y dibujos.");
        }
        state.component.show_removal(ui, state.output.is_busy());
    }
    ui.keep(state);
}

#[derive(Default)]
struct Reading {
    component: Component,
    files: Files,
    viewer: Viewer,
    work: Option<Work>,
    /// The PDF, or why there is none. Its folder is deleted with it.
    made: Option<Result<(Source, Vec<String>), String>>,
    folder: Option<WorkFolder>,
}

impl Reading {
    fn restart(&mut self, ui: &mut Ui) {
        // The work goes first: it writes in the folder.
        (self.work, self.made, self.folder) = (None, None, None);
        self.viewer.restart(ui);
    }

    fn convert(&mut self, ui: &Ui, program: &Path) -> Result<(), String> {
        let Some(file) = self.files.list.first() else { return Ok(()) };
        let failed = |error: std::io::Error| format!("No se pudo preparar el documento: {}", crate::files::disk::explain(&error));
        let parent = ui.env.cache_folder().unwrap_or_else(std::env::temp_dir).join("files");
        std::fs::create_dir_all(&parent).map_err(failed)?;
        let folder = WorkFolder::new(&parent).map_err(failed)?;
        let target = Target { folder: Some(folder.path().to_owned()), name: String::new(), always_folder: false };
        self.work = Some(Work::start(&ui.env, task(program), vec![file.clone()], Some(target)));
        self.folder = Some(folder);
        Ok(())
    }
}

pub fn view(ui: &mut Ui) {
    let mut state: Reading = ui.state();
    if state.files.update(ui, ONE) {
        state.restart(ui);
    }
    if let Some(result) = Work::take_result(&mut state.work) {
        state.made = Some(result.and_then(|outcome| {
            let notes = match outcome.items.into_iter().next() {
                Some(Ok(Found::Made(made))) => made.notes,
                Some(Err(error)) => return Err(error),
                _ => Vec::new(),
            };
            let path = outcome.saved.and_then(|saved| saved.path).ok_or("No se pudo convertir")?;
            Ok((Source { name: "documento.pdf".into(), size: None, place: crate::files::work::Origin::Path(path) }, notes))
        }));
    }
    state.component.update(ui, state.work.is_some());
    let program = state.component.show(ui);
    state.files.show(ui, ONE, false, &|_| None);
    if let Some(program) = &program
        && state.work.is_none()
        && state.made.is_none()
        && let Err(error) = state.convert(ui, program)
    {
        state.made = Some(Err(error));
    }
    if state.work.is_some() {
        show_progress(ui, -1.0, "Preparando el documento");
        ui.refresh_after(REFRESH);
    }
    if !state.files.list.is_empty() {
        match &state.made {
            None => {}
            Some(Err(error)) => drop(ui.error(&Error::new(error.clone()), "")),
            Some(Ok((pdf, notes))) => {
                state.viewer.show(ui, Some(pdf));
                ui.warnings_titled("Puede verse distinto que en Word", notes.clone());
            }
        }
    }
    if program.is_some() {
        state.component.show_removal(ui, state.work.is_some());
    }
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use super::*;
    use crate::env::Env;
    use crate::files::disk::tests::{Scratch, list};
    use crate::files::office::tests::fake;
    use crate::tools::file_panel::tests::{pick, screen, settle};
    use crate::ui::{Driver, Event};

    thread_local! {
        pub static PACKAGE: Cell<Option<&'static Package>> = const { Cell::new(None) };
    }

    struct Computer(PathBuf);

    impl Env for Computer {
        fn setting(&self, _: &str) -> Option<String> {
            None
        }

        fn set_setting(&self, _: &str, _: &str) {}

        fn cache_folder(&self) -> Option<PathBuf> {
            Some(self.0.join("cache"))
        }
    }

    fn open(scratch: &Scratch, package: &'static Package, show: fn(&mut Ui)) -> Driver {
        PACKAGE.with(|known| known.set(Some(package)));
        Driver::with(Arc::new(Computer(scratch.0.clone())), show)
    }

    #[test]
    fn asks_before_it_downloads() {
        let scratch = Scratch::new();
        let package = fake("contenido");
        for show in [to_pdf, view] {
            let mut tool = open(&scratch, package, show);
            let text = screen(&tool);
            assert!(text.contains(SITE) && text.contains("ocupa") && tool.view.refresh.is_none(), "{text}");
            assert!(!scratch.0.join("cache").exists(), "nothing happens until the button");
            // The files that come before wait.
            tool.send("files", pick(&[&scratch.file("a.docx", "PK")]));
            assert!(tool.view.find("run").is_none() && tool.view.find("list").is_some() && tool.view.refresh.is_none());
        }
        let mut tool = open(&scratch, package, to_pdf);
        tool.click("component:download");
        assert!(tool.view.find("component:cancel").is_some());
        settle(&mut tool);
        assert!(tool.view.find("component:download").is_none() && tool.error().is_none());
        tool.check("component", true).click("component:remove");
        assert!(tool.view.find("component:download").is_some());
        assert_eq!(list(&scratch.0), ["a.docx", "cache/"]);
    }

    #[test]
    fn tells_why_the_download_failed_and_can_be_cancelled() {
        let scratch = Scratch::new();
        let good = fake("contenido");
        let bad: &'static Package = Box::leak(Box::new(Package { sha256: "00", ..*good }));
        let mut tool = open(&scratch, bad, to_pdf);
        tool.click("component:download");
        settle(&mut tool);
        assert!(tool.error().unwrap().contains("no es lo que se esperaba") && tool.view.find("component:download").is_some());
        tool.click("component:download").click("component:cancel");
        assert!(tool.view.find("component:download").is_some() && tool.view.refresh.is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(list(&scratch.0), ["cache/"]);
    }

    /// Makes a PDF with these pages of whatever it gets.
    #[cfg(unix)]
    fn converter(scratch: &Scratch, pages: usize) -> &'static Package {
        let pdf = scratch.file("modelo", crate::files::pdf::tests::sample_pdf(pages));
        fake(&format!("#!/bin/sh\necho 'Warning: [DOCX] fallback: Calibri rendered as Carlito' >&2\ncase \"$1\" in *mal*) exit 1;; esac\nexec cat '{}' > \"$3\"\n", pdf.display()))
    }

    #[cfg(unix)]
    #[test]
    fn converts_several() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, converter(&scratch, 1), to_pdf);
        tool.click("component:download");
        settle(&mut tool);
        let files = ["a.docx", "b.xlsx", "mal.docx"].map(|name| scratch.file(name, "PK"));
        tool.send("files", pick(&files.each_ref().map(|path| path.as_path())));
        tool.click("run");
        settle(&mut tool);
        let text = screen(&tool);
        assert!(text.contains("1 archivo sin procesar") && text.contains("Guardado: Convertidos a PDF (2 archivos)"), "{text}");
        assert!(scratch.0.join("Convertidos a PDF/a.pdf").exists() && scratch.0.join("Convertidos a PDF/b.pdf").exists());
        assert_eq!(std::fs::read(&files[0]).unwrap(), b"PK");
    }

    #[cfg(unix)]
    #[test]
    fn shows_a_document_by_pages() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, converter(&scratch, 3), view);
        // The file comes before the program, and is converted as soon as it can.
        tool.send("files", pick(&[&scratch.file("a.docx", "PK")]));
        tool.click("component:download");
        settle(&mut tool);
        assert!(tool.view.find("view").is_some(), "{}", screen(&tool));
        tool.send("view", Event::Width(200));
        settle(&mut tool);
        assert_eq!(tool.view.find("view").unwrap().label, "Página 1 de 3");
        assert!(screen(&tool).contains("Calibri por Carlito"));
        tool.click("next");
        assert_eq!(tool.view.find("view").unwrap().label, "Página 2 de 3");
        // Another one starts again, and one that is broken is explained.
        tool.send("files", pick(&[&scratch.file("mal.docx", "PK")]));
        settle(&mut tool);
        assert!(tool.error().unwrap().contains("no se pudo convertir") && tool.view.find("view").is_none());
        tool.click("remove:0");
        assert!(tool.error().is_none());
        drop(tool);
        assert!(list(&scratch.0.join("cache/files")).is_empty());
        assert!(!scratch.0.join("a.pdf").exists());
    }

    #[test]
    fn says_where_it_does_not_work() {
        let tool = Driver::new(view);
        assert!(screen(&tool).contains("solo está en Linux y Windows") && tool.view.find("component:download").is_none());
    }
}
