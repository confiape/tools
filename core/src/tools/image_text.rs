//! Reads the text of images.

use std::path::PathBuf;

use crate::files::disk::WorkFolder;
use crate::files::ocr::join;
use crate::files::work::{Origin, Source};
use crate::files::{Found, Task};
use crate::tools::file_panel::{Accepts, Files, Findings, IMAGES, count, show_progress};
use crate::ui::{Event, Tone, Ui};

#[derive(Default)]
struct State {
    files: Files,
    findings: Findings,
    /// Text that was put in the panel, before what the user changed.
    read: Option<String>,
    /// Where the pasted images are, until the tool closes.
    pasted: Option<(WorkFolder, usize)>,
    paste_error: Option<String>,
}

pub fn show(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige las imágenes", extensions: IMAGES, several: true, folders: false };
    let mut state: State = ui.state();
    if ui.clicked("paste-image") {
        match state.paste(ui) {
            Ok(path) => {
                state.paste_error = None;
                state.files.list.push(Source { name: "Imagen pegada".into(), size: None, place: Origin::Path(path) });
            }
            Err(error) => state.paste_error = Some(error),
        }
    } else if !matches!(ui.event_of(""), Some(Event::Tick)) {
        state.paste_error = None;
    }
    state.files.update(ui, ACCEPTS);
    state.findings.update(ui, &state.files.list, || Task::Text);
    let findings = &state.findings;
    state.files.show(ui, ACCEPTS, state.files.list.len() > 1, &|file| match findings.get(file)? {
        Ok(Found::Text(rows)) => Some((if rows.is_empty() { "sin texto".into() } else { count(rows.len(), "línea", "líneas") }, Tone::Normal)),
        Ok(_) => None,
        Err(error) => Some((error.clone(), Tone::Danger)),
    });
    if ui.env.has_clipboard_images() {
        ui.flow(|ui| {
            ui.button("paste-image", "Pegar una imagen", "paste");
        });
    }
    if let Some(error) = &state.paste_error {
        ui.error(&crate::Error::new(error.clone()), "");
    }
    if state.files.list.is_empty() {
        ui.note("Lee el texto impreso de fotos, capturas y documentos, en español, inglés y otros idiomas de letras latinas. Funciona sin conexión: las imágenes no salen de este dispositivo.");
        state.read = None;
        return ui.keep(state);
    }
    if let Some((part, label)) = findings.progress() {
        show_progress(ui, part, &label);
        return ui.keep(state);
    }

    let keeps_place = ui.check("place", "Conservar los espacios, para código y tablas", false);
    let texts = state.files.list.iter().filter_map(|file| match findings.get(file) {
        Some(Ok(Found::Text(rows))) if !rows.is_empty() => Some(join(rows, keeps_place)),
        _ => None,
    });
    let text = texts.collect::<Vec<_>>().join("\n\n");
    if text.is_empty() {
        ui.status("No se encontró texto.");
    } else {
        if state.read.as_ref() != Some(&text) {
            ui.set_text("text", &text);
        }
        ui.panel("text", "Texto").lines(16).save("texto.txt");
        ui.note("Revisa lo importante: puede confundir letras parecidas, y no está hecho para letra a mano.");
    }
    state.read = Some(text);
    ui.keep(state);
}

impl State {
    /// Saves the image of the clipboard where the worker can read it.
    fn paste(&mut self, ui: &Ui) -> Result<PathBuf, String> {
        let image = ui.env.clipboard_image()?;
        let failed = |error: std::io::Error| crate::files::disk::explain(&error);
        if self.pasted.is_none() {
            let parent = ui.env.cache_folder().map(|folder| folder.join("files")).unwrap_or_else(std::env::temp_dir);
            let _ = std::fs::create_dir_all(&parent);
            self.pasted = Some((WorkFolder::new(&parent).map_err(failed)?, 0));
        }
        let (folder, last) = self.pasted.as_mut().expect("just made");
        *last += 1;
        let path = folder.path().join(format!("{last}.png"));
        std::fs::write(&path, image).map_err(failed)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::Scratch;
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::env::Env;
    use crate::ui::Driver;
    use std::sync::Arc;

    struct Desk(PathBuf);
    impl Env for Desk {
        fn setting(&self, _: &str) -> Option<String> {
            None
        }
        fn set_setting(&self, _: &str, _: &str) {}
        fn cache_folder(&self) -> Option<PathBuf> {
            Some(self.0.clone())
        }
        fn has_clipboard_images(&self) -> bool {
            true
        }
        fn clipboard_image(&self) -> Result<Vec<u8>, String> {
            Ok(include_bytes!("../../data/ocr/sample.png").to_vec())
        }
    }

    #[test]
    fn reads_the_image_of_the_clipboard() {
        let folder = Scratch::new();
        let mut tool = Driver::new(show);
        tool.ui.env = Arc::new(Desk(folder.0.clone()));
        tool.send("", Event::Tick).click("paste-image");
        settle(&mut tool);
        assert!(tool.view.find("text").unwrap().text.contains("let total = 42;"));
        drop(tool);
        assert_eq!(folder.list(), ["files/"]);
    }

    #[test]
    fn shows_a_text_that_can_be_changed() {
        let folder = Scratch::new();
        let path = folder.file("a.png", include_bytes!("../../data/ocr/sample.png"));
        let mut tool = Driver::new(show);
        tool.send("files", pick(&[&path]));
        settle(&mut tool);
        assert_eq!(tool.view.find("text").unwrap().text.as_ref(), "El niño comió piña en Málaga.\nlet total = 42;");
        tool.type_in("text", "cambiado");
        assert_eq!(tool.view.find("text").unwrap().text.as_ref(), "cambiado");
        // Here the option changes nothing, so what the user wrote stays.
        tool.check("place", true);
        assert_eq!(tool.view.find("text").unwrap().text.as_ref(), "cambiado");
        let bad = folder.file("b.png", "nada");
        tool.send("files", pick(&[&bad]));
        settle(&mut tool);
        let list = format!("{:?}", tool.view.find("list").unwrap().rows);
        assert!(list.contains("2 líneas") && list.contains("formato conocido"), "{list}");
    }
}
