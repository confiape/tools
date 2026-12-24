//! The tools for PDF files.

use crate::error::Error;
use crate::files::pdf::{Info, Task, compress::Level, from_images, ranges};
use crate::files::pdf::{ImageFormat, RenderOptions};
use crate::files::work::Source;
use crate::files::{Found, Task as Work, names};
use crate::tools::file_panel::{Accepts, Files, Findings, IMAGES_AND_SVG, Output, PDF, count, number};
use crate::ui::{Tone, Ui};

#[derive(Default)]
struct State {
    files: Files,
    findings: Findings,
    output: Output,
}

const ONE: Accepts = Accepts { label: "Elige un PDF", extensions: PDF, several: false, folders: false };
const SEVERAL: Accepts = Accepts { label: "Elige los PDF", extensions: PDF, several: true, folders: false };

impl State {
    /// Files and pages, which every tool shows first.
    fn begin(ui: &mut Ui, accepts: Accepts, ordered: bool) -> Self {
        let mut state: Self = ui.state();
        state.output.update(ui);
        if state.files.update(ui, accepts) {
            state.output.clear();
        }
        state.findings.update(ui, &state.files.list, || Work::Pdf(Task::Inspect));
        let findings = &state.findings;
        state.files.show(ui, accepts, ordered, &|file| match findings.get(file)? {
            Ok(Found::Pdf(info)) => Some((describe(info), Tone::Normal)),
            Ok(_) => None,
            Err(error) => Some((error.clone(), Tone::Danger)),
        });
        state
    }

    fn info(&self, file: &Source) -> Option<&Info> {
        match self.findings.get(file)? {
            Ok(Found::Pdf(info)) => Some(info),
            _ => None,
        }
    }

    /// All the files can be used.
    fn is_ready(&self) -> bool {
        !self.files.list.is_empty() && self.files.list.iter().all(|file| self.info(file).is_some())
    }

    fn only(&self) -> Option<(&Source, &Info)> {
        let file = self.files.list.first()?;
        Some((file, self.info(file)?))
    }
}

fn describe(info: &Info) -> String {
    let mut out = count(info.pages, "página", "páginas");
    let millimetres = |points: f32| (points / 72.0 * 25.4).round();
    let (width, height) = info.size;
    out.push_str(&format!(" de {} × {} mm", millimetres(width), millimetres(height)));
    if info.is_signed {
        out.push_str(" · firmado");
    }
    out
}

/// Field with the name of the result, whose extension is added.
fn name_field(ui: &mut Ui, default: &str) -> String {
    ui.default_text("name", default);
    ui.input("name", "Nombre", 240);
    let name = ui.text("name");
    let name = name.trim();
    let name = if name.is_empty() { default } else { name };
    if names::extension(name) == "pdf" { name.to_owned() } else { format!("{name}.pdf") }
}

pub fn merge(ui: &mut Ui) {
    let mut state = State::begin(ui, SEVERAL, true);
    if !state.files.list.is_empty() {
        let mut name = String::new();
        let mut bookmarks = false;
        ui.flow(|ui| {
            name = name_field(ui, "documentos unidos");
            bookmarks = ui.check("bookmarks", "Un marcador por archivo", true);
        });
        state.output.show_folder(ui, &state.files.list);
        let total: usize = state.files.list.iter().filter_map(|file| state.info(file)).map(|info| info.pages).sum();
        let is_ready = state.is_ready() && state.files.list.len() > 1;
        if is_ready && ui.clicked("run") {
            state.output.start(ui, Work::Pdf(Task::Merge { name, bookmarks }), &state.files.list, "", false);
        }
        state.output.show(ui, "run", &if is_ready { format!("Unir {total} páginas") } else { "Unir".into() }, is_ready);
        if state.files.list.len() == 1 {
            ui.note("Añade al menos otro PDF.");
        }
    }
    ui.keep(state);
}

const TURNS: [(&str, i32); 3] = [("90° a la derecha", 90), ("180°", 180), ("90° a la izquierda", 270)];

pub fn pages(ui: &mut Ui) {
    let mut state = State::begin(ui, ONE, false);
    if let Some((file, info)) = state.only() {
        let (total, name) = (info.pages, names::stem(&file.name).to_owned());
        let mode = ui.segmented("mode", "Qué hacer", &["Extraer", "Dividir", "Eliminar", "Girar"]);
        let mut split = 0;
        let mut turn = 90;
        if mode == 1 {
            split = ui.segmented("split", "Cómo dividir", &["Cada página", "Cada varias páginas", "Por rangos"]);
        } else if mode == 3 {
            turn = TURNS[ui.segmented("turn", "Cuánto girar", &TURNS.map(|(name, _)| name))].1;
        }
        let task = match (mode, split) {
            (1, 0) => Ok(Task::Split((0..total).map(|page| vec![page]).collect())),
            (1, 1) => {
                ui.default_text("every", "2");
                let every = number(ui, "every", "Páginas por archivo", 1, 100_000);
                ui.flow(|ui| {
                    ui.input("every", "Páginas por archivo", 90).invalid(every.is_err());
                });
                every.map(|every| Task::Split((0..total).collect::<Vec<_>>().chunks(every as usize).map(<[usize]>::to_vec).collect()))
            }
            _ => {
                let text = ui.text("pages");
                let is_empty = text.trim().is_empty();
                let task = match mode {
                    0 => ranges::parse(&text, total).map(Task::Extract),
                    1 => ranges::groups(&text, total).map(Task::Split),
                    2 => ranges::parse(&text, total).map(Task::Delete),
                    _ if is_empty => Ok(Task::Rotate { pages: (0..total).collect(), degrees: turn }),
                    _ => ranges::parse(&text, total).map(|pages| Task::Rotate { pages, degrees: turn }),
                };
                let label = ["Páginas que se quedan", "Un archivo por cada rango", "Páginas que se quitan", "Páginas que se giran"][mode];
                ui.flow(|ui| {
                    ui.input("pages", label, 220).placeholder(if mode == 3 { "Todas" } else { "1-3, 5, 8-" }).invalid(task.is_err() && !is_empty);
                });
                task
            }
        };
        let summary = match &task {
            Ok(Task::Extract(pages)) => Ok(format!("Un PDF con {}, en el orden que escribiste.", count(pages.len(), "página", "páginas"))),
            Ok(Task::Split(groups)) if groups.len() > 2000 => Err("Saldrían más de 2000 archivos. Usa grupos más grandes.".to_owned()),
            Ok(Task::Split(groups)) => Ok(format!("{} en una carpeta nueva.", count(groups.len(), "PDF", "PDF"))),
            Ok(Task::Delete(pages)) if pages.len() == total => Err("No se pueden eliminar todas las páginas.".into()),
            Ok(Task::Delete(pages)) => Ok(format!("Un PDF con las otras {}.", count(total - pages.len(), "página", "páginas"))),
            Ok(Task::Rotate { pages, .. }) => Ok(format!("Se {} {} de {total}.", if pages.len() == 1 { "gira" } else { "giran" }, pages.len())),
            Err(error) => Err(error.message.clone()),
            _ => Ok(String::new()),
        };
        let is_ready = summary.is_ok();
        match summary {
            Ok(text) => ui.note(&text),
            Err(text) if ui.text("pages").trim().is_empty() && split != 1 => ui.note(&text),
            Err(text) => {
                ui.error(&Error::new(text), "");
            }
        }
        state.output.show_folder(ui, &state.files.list);
        if let Ok(task) = task
            && is_ready
            && ui.clicked("run")
        {
            let is_split = matches!(task, Task::Split(_));
            state.output.start(ui, Work::Pdf(task), &state.files.list, &format!("{name} (dividido)"), is_split);
        }
        state.output.show(ui, "run", ["Extraer páginas", "Dividir", "Eliminar páginas", "Girar"][mode], is_ready);
    }
    ui.keep(state);
}

pub fn from_images(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige las imágenes", extensions: IMAGES_AND_SVG, several: true, folders: false };
    let mut state: State = ui.state();
    state.output.update(ui);
    if state.files.update(ui, ACCEPTS) {
        state.output.clear();
    }
    state.files.show(ui, ACCEPTS, true, &|_| None);
    if !state.files.list.is_empty() {
        let paper = ui.labelled("paper", "Página", &["A4", "Carta", "Como la imagen"]);
        let mut orientation = 0;
        if paper < 2 {
            orientation = ui.labelled("orientation", "Orientación", &["Según la imagen", "Vertical", "Horizontal"]);
        }
        ui.default_text("margin", "10");
        let margin = number(ui, "margin", "Margen", 0, 100);
        let mut name = String::new();
        ui.flow(|ui| {
            ui.input("margin", "Margen (mm)", 70).invalid(margin.is_err());
            name = name_field(ui, "imágenes");
        });
        if let Err(error) = &margin {
            ui.error(error, "");
        }
        state.output.show_folder(ui, &state.files.list);
        if let Ok(margin) = margin
            && ui.clicked("run")
        {
            let options = from_images::Options {
                name,
                paper: [from_images::Paper::A4, from_images::Paper::Letter, from_images::Paper::Image][paper],
                orientation: [from_images::Orientation::Auto, from_images::Orientation::Portrait, from_images::Orientation::Landscape][orientation],
                margin: margin as u32,
            };
            state.output.start(ui, Work::Pdf(Task::FromImages(options)), &state.files.list, "", false);
        }
        state.output.show(ui, "run", "Crear PDF", ui.text("margin").trim().parse::<u32>().is_ok_and(|margin| margin <= 100));
        ui.note("Una página por imagen, en este orden. Las fotos JPEG entran sin perder calidad y sin sus metadatos.");
    }
    ui.keep(state);
}

pub fn to_images(ui: &mut Ui) {
    let mut state = State::begin(ui, ONE, false);
    if let Some((file, info)) = state.only() {
        let (total, name) = (info.pages, names::stem(&file.name).to_owned());
        ui.default_choice("density", 1);
        let format = [ImageFormat::Jpeg, ImageFormat::Png][ui.labelled("format", "Formato", &["JPEG", "PNG"])];
        let density = [96, 150, 300][ui.labelled("density", "Resolución", &["Pantalla", "Buena", "Impresión"])];
        let text = ui.text("pages");
        let pages = if text.trim().is_empty() { Ok((0..total).collect()) } else { ranges::parse(&text, total) };
        ui.flow(|ui| {
            ui.input("pages", "Páginas", 220).placeholder("Todas").invalid(pages.is_err());
        });
        let pixels = |points: f32| (points / 72.0 * density as f32).round();
        ui.note(&format!("{density} puntos por pulgada: la primera página queda de {} × {} px.", pixels(info.size.0), pixels(info.size.1)));
        if let Err(error) = &pages {
            ui.error(error, "");
        }
        state.output.show_folder(ui, &state.files.list);
        let count_of = pages.as_ref().map_or(0, Vec::len);
        if let Ok(pages) = pages
            && ui.clicked("run")
        {
            state.output.start(ui, Work::Pdf(Task::Render(RenderOptions { pages, density, format })), &state.files.list, &format!("{name} (imágenes)"), false);
        }
        state.output.show(ui, "run", &format!("Crear {}", count(count_of, "imagen", "imágenes")), count_of > 0);
    }
    ui.keep(state);
}

pub fn compress(ui: &mut Ui) {
    let mut state = State::begin(ui, SEVERAL, false);
    if !state.files.list.is_empty() {
        ui.default_choice("level", 1);
        let level = ui.labelled("level", "Compresión", &["Ligera", "Media", "Fuerte"]);
        ui.note([
            "Las fotos casi no cambian a la vista.",
            "Buen equilibrio para leer e imprimir en casa.",
            "El menor tamaño, para enviar o leer en pantalla. Las fotos pierden detalle.",
        ][level]);
        state.output.show_folder(ui, &state.files.list);
        let is_ready = state.files.list.iter().any(|file| state.info(file).is_some());
        if is_ready && ui.clicked("run") {
            let level = [Level::Light, Level::Medium, Level::Strong][level];
            state.output.start(ui, Work::Pdf(Task::Compress(level)), &state.files.list, "PDF comprimidos", false);
        }
        state.output.show(ui, "run", "Comprimir", is_ready);
        if let Some(Ok(outcome)) = state.output.result()
            && let [Ok(Found::Made(made))] = outcome.items.as_slice()
        {
            ui.note(&format!("{} → {} ({})", super::file_panel::size(made.before), super::file_panel::size(made.after), super::file_panel::saving(made.before, made.after)));
        }
        ui.note("Reduce las fotos de dentro. El texto, los dibujos y los enlaces no cambian. Si no se gana nada, no crea otro archivo.");
    }
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::files::pdf::tests::sample_pdf;
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::Driver;

    fn open(show: fn(&mut Ui), scratch: &Scratch, names: &[(&str, usize)]) -> Driver {
        let paths: Vec<_> = names.iter().map(|(name, pages)| scratch.file(name, sample_pdf(*pages))).collect();
        let mut tool = Driver::new(show);
        tool.send("files", pick(&paths.iter().map(|path| &**path).collect::<Vec<_>>()));
        settle(&mut tool);
        tool
    }

    fn run(tool: &mut Driver) -> String {
        tool.click("run");
        settle(tool);
        assert_eq!(tool.error(), None);
        tool.view.find("success").unwrap().text.to_string()
    }

    #[test]
    fn merges_after_reordering() {
        let scratch = Scratch::new();
        let mut tool = open(merge, &scratch, &[("a.pdf", 1), ("b.pdf", 2)]);
        assert_eq!(tool.view.find("list").unwrap().rows[1].cells[0].note, "2 KB · 2 páginas de 35 × 18 mm");
        tool.click("up:1").type_in("name", "junto");
        assert_eq!(tool.view.find("list").unwrap().rows[0].cells[0].text, "b.pdf");
        assert!(run(&mut tool).starts_with("Guardado: junto.pdf, "));
        assert!(run(&mut tool).starts_with("Guardado: junto (1).pdf, "));
        tool.click("remove:0");
        assert!(tool.view.find("run").unwrap().disabled && tool.view.find("success").is_none());
        assert_eq!(list(&scratch.0), ["a.pdf", "b.pdf", "junto (1).pdf", "junto.pdf"]);
    }

    #[test]
    fn says_which_file_is_wrong() {
        let scratch = Scratch::new();
        let mut tool = open(merge, &scratch, &[("a.pdf", 1)]);
        let bad = scratch.file("malo.pdf", "nada");
        tool.send("files", pick(&[&bad, &scratch.0]));
        settle(&mut tool);
        let cell = &tool.view.find("list").unwrap().rows[1].cells[0];
        assert_eq!((cell.note.as_str(), cell.tone), ("No es un PDF", Tone::Danger));
        assert!(tool.view.find("run").unwrap().disabled);
        assert!(tool.view.find("warnings:No se añadieron").unwrap().options[0].contains("es una carpeta"));
    }

    #[test]
    fn works_with_pages() {
        let scratch = Scratch::new();
        let mut tool = open(pages, &scratch, &[("a.pdf", 5)]);
        assert!(tool.view.find("run").unwrap().disabled && tool.error().is_none());
        tool.type_in("pages", "9");
        assert_eq!(tool.error(), Some("No hay página 9: el PDF tiene 5"));
        tool.type_in("pages", "4-");
        assert!(run(&mut tool).starts_with("Guardado: a (páginas 4-5).pdf"));
        tool.choose("mode", 1).choose("split", 1);
        assert!(run(&mut tool).starts_with("Guardado: a (dividido) (3 archivos)"));
        tool.choose("mode", 2).type_in("pages", "-");
        assert!(tool.view.find("run").unwrap().disabled);
        tool.type_in("pages", "1-5");
        assert_eq!(tool.error(), Some("No se pueden eliminar todas las páginas."));
        tool.choose("mode", 3).type_in("pages", "");
        assert!(run(&mut tool).contains("a (girado).pdf"));
        assert_eq!(list(&scratch.0.join("a (dividido)")).len(), 3);
    }

    #[test]
    fn converts_from_and_to_images() {
        let scratch = Scratch::new();
        let mut tool = open(to_images, &scratch, &[("a.pdf", 2)]);
        assert!(run(&mut tool).starts_with("Guardado: a (imágenes) (2 archivos)"));
        let image = scratch.0.join("a (imágenes)").join("a - página 1.jpg");
        let mut tool = Driver::new(from_images);
        tool.send("files", pick(&[&image])).type_in("margin", "x");
        assert!(tool.view.find("run").unwrap().disabled && tool.error().is_some());
        tool.type_in("margin", "0");
        assert!(run(&mut tool).starts_with("Guardado: imágenes.pdf"));
        let mut tool = open(compress, &scratch, &[("c.pdf", 9), ("d.pdf", 9)]);
        assert!(run(&mut tool).starts_with("Guardado: PDF comprimidos (2 archivos)"));
        assert!(tool.view.find("results").unwrap().rows[0].cells[1].note.starts_with('−'));
    }
}
