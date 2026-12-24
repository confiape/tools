//! The tools for images.

use crate::files::picture::metadata::Metadata;
use crate::files::picture::{Format, Options, Resize, Task};
use crate::files::{Found, Task as Work};
use crate::tools::file_panel::{Accepts, Files, Findings, IMAGES, IMAGES_AND_SVG, MAX_ROWS, Output, count, number, saving, size};
use crate::ui::{Cell, Row, Tone, Ui};

pub fn convert(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige las imágenes", extensions: IMAGES_AND_SVG, several: true, folders: false };
    let (mut files, mut output): (Files, Output) = ui.state();
    output.update(ui);
    if files.update(ui, ACCEPTS) {
        output.clear();
    }
    files.show(ui, ACCEPTS, false, &|_| None);
    if files.list.is_empty() {
        ui.note("Lee JPEG, PNG, WebP, GIF, BMP, TIFF, ICO y SVG. En Android, también HEIC si el teléfono lo admite.");
        return ui.keep((files, output));
    }

    let mut problem = None;
    let format = [Format::Same, Format::Jpeg, Format::Png, Format::Webp][ui.labelled("format", "Formato", &["El mismo", "JPEG", "PNG", "WebP"])];
    let mut quality = 80;
    let mut lossless = false;
    if format != Format::Png {
        ui.default_text("quality", "80");
        lossless = format == Format::Webp && ui.is_checked("lossless");
        ui.flow(|ui| {
            if format == Format::Webp {
                ui.check("lossless", "Sin pérdida", false);
            }
            if !lossless {
                let typed = number(ui, "quality", "Calidad", 1, 100);
                ui.input("quality", "Calidad (1 a 100)", 60).invalid(typed.is_err());
                match typed {
                    Ok(value) => quality = value as u8,
                    Err(error) => problem = Some(error),
                }
            }
        });
    }
    let resize = ui.labelled("resize", "Tamaño", &["Igual", "Porcentaje", "Lado mayor", "Ancho", "Alto"]);
    let mut size_option = Resize::Keep;
    if resize > 0 {
        let is_percent = resize == 1;
        let id = if is_percent { "percent" } else { "pixels" };
        ui.default_text(id, if is_percent { "50" } else { "1600" });
        let typed = if is_percent { number(ui, id, "Porcentaje", 1, 1000) } else { number(ui, id, "Píxeles", 1, 30_000) };
        ui.flow(|ui| {
            ui.input(id, if is_percent { "Porcentaje" } else { "Píxeles" }, 80).invalid(typed.is_err());
        });
        match typed {
            Ok(value) => size_option = [Resize::Percent, Resize::Longest, Resize::Width, Resize::Height][resize - 1](value as u32),
            Err(error) => problem = Some(error),
        }
    }
    ui.note(match (format, resize) {
        (Format::Same, 0) => "Comprime cada imagen en su formato: PNG sin pérdida, y JPEG y WebP con la calidad elegida. SVG, GIF, BMP y otros salen en PNG.",
        (Format::Jpeg, _) => "JPEG no tiene transparencia: queda blanca.",
        (Format::Png, _) => "PNG guarda cada píxel exacto. Una foto ocupa mucho más que en JPEG.",
        (_, 2) => "Las que ya son más pequeñas no se agrandan, salvo los SVG.",
        _ => "",
    });
    if let Some(error) = &problem {
        ui.error(error, "");
    }
    output.show_folder(ui, &files.list);
    if problem.is_none() && ui.clicked("run") {
        let options = Options { format, quality, lossless, resize: size_option };
        output.start(ui, Work::Picture(Task::Convert(options)), &files.list, "imágenes nuevas", false);
    }
    output.show(ui, "run", &if files.list.len() == 1 { "Convertir".into() } else { format!("Convertir {} imágenes", files.list.len()) }, problem.is_none());
    show_single(ui, &output);
    ui.note("Las nuevas no llevan los metadatos de la cámara, pero sí su perfil de color, y quedan derechas.");
    ui.keep((files, output));
}

/// Size before and after, which with several files is in the list.
fn show_single(ui: &mut Ui, output: &Output) {
    if let Some(Ok(outcome)) = output.result()
        && let [Ok(Found::Made(made))] = outcome.items.as_slice()
    {
        ui.note(&format!("{} → {} ({})", size(made.before), size(made.after), saving(made.before, made.after)));
    }
}

pub fn metadata(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige las imágenes", extensions: IMAGES, several: true, folders: false };
    let (mut files, mut findings, mut output): (Files, Findings, Output) = ui.state();
    output.update(ui);
    if files.update(ui, ACCEPTS) {
        output.clear();
    }
    findings.update(ui, &files.list, || Work::Picture(Task::Inspect));
    files.show(ui, ACCEPTS, false, &|file| match findings.get(file)? {
        Ok(Found::Metadata(found)) => Some((summary(found), Tone::Normal)),
        Ok(_) => None,
        Err(error) => Some((error.clone(), Tone::Danger)),
    });
    if files.list.is_empty() {
        ui.note("Muestra la cámara, la fecha, el lugar y los demás datos que una foto lleva dentro, y los quita sin tocar la imagen.");
        return ui.keep((files, findings, output));
    }

    let removable = files.list.iter().filter(|file| matches!(findings.get(file), Some(Ok(Found::Metadata(found))) if found.can_remove)).count();
    if findings.is_busy() {
        return ui.keep((files, findings, output));
    }
    if removable > 0 {
        output.show_folder(ui, &files.list);
        if ui.clicked("run") {
            output.start(ui, Work::Picture(Task::Strip), &files.list, "sin metadatos", false);
        }
        output.show(ui, "run", &if files.list.len() == 1 { "Guardar sin metadatos".into() } else { format!("Guardar {} sin metadatos", files.list.len()) }, true);
        ui.note("Crea una copia con los mismos píxeles, sin volver a comprimir. Conserva el perfil de color y, si la foto está girada, solo el dato que la pone derecha.");
    } else {
        ui.note("Los metadatos se pueden quitar de JPEG, PNG y WebP. Las de otros formatos se pueden convertir en «Convertir imágenes».");
    }

    let names: Vec<&str> = files.list.iter().take(MAX_ROWS).map(|file| file.name.as_str()).collect();
    let shown = if names.len() > 1 { ui.select("shown", "Ver los datos de", &names).min(names.len() - 1) } else { 0 };
    if let Some(Ok(Found::Metadata(found))) = findings.get(&files.list[shown]) {
        details(ui, found);
    }
    ui.keep((files, findings, output));
}

fn summary(found: &Metadata) -> String {
    let mut parts = vec![found.format.clone()];
    parts.extend(found.size.map(|(width, height)| format!("{width} × {height} px")));
    let total = found.main.len() + found.rest.len();
    parts.push(if total > 0 { count(total, "dato", "datos") } else { "sin datos de cámara".into() });
    if found.place.is_some() {
        parts.push("con ubicación".into());
    }
    parts.join(" · ")
}

fn details(ui: &mut Ui, found: &Metadata) {
    if let Some((latitude, longitude)) = found.place {
        ui.warnings_titled("Lleva el lugar donde se tomó", vec![format!("{latitude:.5}, {longitude:.5}. Cualquiera que reciba la foto puede verlo.")]);
    }
    let table = |ui: &mut Ui, id: &str, fields: &[(String, String)]| {
        let rows = fields.iter().take(MAX_ROWS).map(|(name, value)| Row::from(vec![Cell::new(name).tone(Tone::Muted), Cell { copy: true, ..Cell::new(value) }])).collect();
        ui.table(id, &[], &[1.0, 1.6], rows);
    };
    if !found.main.is_empty() {
        table(ui, "main", &found.main);
    }
    if !found.extras.is_empty() {
        ui.note(&format!("Al guardar sin metadatos se quita: {}.", found.extras.join(", ")));
    }
    if found.has_profile {
        ui.note("Tiene un perfil de color, que se conserva.");
    }
    if found.main.is_empty() && found.rest.is_empty() {
        ui.note("Esta imagen no tiene datos de la cámara.");
    }
    if !found.rest.is_empty() && ui.details("rest", &format!("Otros {}", count(found.rest.len(), "dato", "datos"))) {
        table(ui, "others", &found.rest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::files::picture::container::tests::camera_jpeg;
    use crate::files::picture::tests::sample;
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::Driver;

    #[test]
    fn converts_several_and_tells_the_ones_that_fail() {
        let scratch = Scratch::new();
        let good = scratch.file("a.png", sample(200, 100, false).to_png().unwrap());
        let other = scratch.file("b.png", sample(20, 10, false).to_png().unwrap());
        let bad = scratch.file("c.png", "no");
        let mut tool = Driver::new(convert);
        tool.send("files", pick(&[&good, &other, &bad])).choose("format", 1).choose("resize", 2).type_in("pixels", "100").click("run");
        settle(&mut tool);
        assert!(tool.view.find("success").unwrap().text.starts_with("Guardado: imágenes nuevas (2 archivos)"));
        let rows = &tool.view.find("results").unwrap().rows;
        assert_eq!((rows[0].cells[0].text.as_str(), rows[0].cells[0].tone), ("c.png", Tone::Danger));
        assert!(rows[1].cells[0].note.contains("100 × 50 px") && rows[2].cells[0].note.contains("20 × 10 px"));
        assert_eq!(list(&scratch.0.join("imágenes nuevas")), ["a.jpg", "b.jpg"]);
        tool.type_in("quality", "200");
        assert!(tool.view.find("run").unwrap().disabled && tool.error().unwrap().contains("Calidad"));
    }

    #[test]
    fn shows_and_removes_metadata() {
        let scratch = Scratch::new();
        let photo = scratch.file("foto.jpg", camera_jpeg(6));
        let mut tool = Driver::new(metadata);
        tool.send("files", pick(&[&photo]));
        settle(&mut tool);
        let main = &tool.view.find("main").unwrap().rows;
        assert_eq!((main[0].cells[0].text.as_str(), main[0].cells[1].text.as_str()), ("Ubicación GPS", "-12.050000, -77.030000"));
        assert!(tool.view.find("list").unwrap().rows[0].cells[0].note.contains("con ubicación"));
        tool.click("run");
        settle(&mut tool);
        assert!(tool.view.find("success").unwrap().text.contains("foto (sin metadatos).jpg"), "{:?}", tool.error());
        assert_eq!(std::fs::read(&photo).unwrap(), camera_jpeg(6));
    }
}
