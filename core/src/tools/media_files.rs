//! The tools for the user's own video and audio files.

use crate::error::Error;
use crate::files::media::{self, BITRATES, Gif, Info, MAX_FRAMES, MAX_WIDTH, Range, Task, parse_time, show_time};
use crate::files::work::{Origin, Source};
use crate::files::{Found, Task as Work};
use crate::tools::file_panel::{Accepts, Files, Findings, Output, number, size};
use crate::ui::{Tone, Ui};

pub const VIDEO: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "mpg", "mpeg", "ts", "m2ts", "mts", "3gp", "flv", "ogv"];
pub const AUDIO: &[&str] = &["mp3", "m4a", "m4b", "aac", "ogg", "oga", "opus", "flac", "wav", "wma", "aif", "aiff", "amr", "mka"];
/// Both, with the ones that each tool can read.
const BOTH: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "mpg", "mpeg", "ts", "m2ts", "mts", "3gp", "flv", "ogv", "mp3", "m4a", "m4b", "aac", "ogg", "oga", "opus", "flac", "wav", "wma", "aif", "aiff", "amr", "mka",
];
pub const CUTTABLE: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "3gp", "mp3", "m4a", "m4b", "wav", "mka"];

/// "0:20 · H.264 de 1280 × 720 · AAC".
fn summary(info: &Info) -> String {
    let mut parts: Vec<String> = info.seconds.map(show_time).into_iter().collect();
    if let Some(video) = &info.video
        && video.width > 0
    {
        let size = format!("{} × {}", video.width, video.height);
        parts.push(if video.codec.is_empty() { size } else { format!("{} de {size}", video.codec) });
    }
    if let Some(audio) = &info.audio
        && !audio.codec.is_empty()
    {
        parts.push(audio.codec.clone());
    } else if info.audio.is_none() {
        parts.push("sin sonido".into());
    }
    parts.join(" · ")
}

fn note_of(findings: &Findings, file: &Source) -> Option<(String, Tone)> {
    match findings.get(file)? {
        Ok(Found::Media(info)) => Some((summary(info), Tone::Normal)),
        Ok(_) => None,
        Err(error) => Some((error.clone(), Tone::Danger)),
    }
}

fn info_of<'a>(findings: &'a Findings, file: &Source) -> Option<&'a Info> {
    match findings.get(file) {
        Some(Ok(Found::Media(info))) => Some(info),
        _ => None,
    }
}

/// The start and the end that the user typed. An empty end is the one of the file.
fn range(ui: &mut Ui, length: Option<f64>) -> Result<Range, Error> {
    let bad = |name: &str| Error::new(format!("{name}: escribe el tiempo como 1:23, 1:02:03 o 83.5"));
    let start = parse_time(&ui.text("start")).ok_or_else(|| bad("Inicio"));
    let text = ui.text("end");
    let end = if text.trim().is_empty() { Ok(None) } else { parse_time(&text).map(Some).ok_or_else(|| bad("Final")) };
    ui.flow(|ui| {
        ui.input("start", "Inicio", 90).placeholder("0:00").invalid(start.is_err());
        ui.input("end", "Final", 90).placeholder("hasta el final").invalid(end.is_err());
    });
    let (start, end) = (start?, end?);
    if let Some(length) = length
        && start >= length
    {
        return Err(Error::new(format!("El inicio está después del final, que es {}", show_time(length))));
    }
    if end.is_some_and(|end| end <= start) {
        return Err(Error::new("El final tiene que estar después del inicio"));
    }
    // Up to the end, whatever is typed after it.
    Ok(Range { start, end: end.filter(|&end| length.is_none_or(|length| end < length)) })
}

/// What a tool for one file keeps.
#[derive(Default)]
struct One {
    files: Files,
    findings: Findings,
    output: Output,
    /// The file for which the times were filled in.
    ready: Option<Origin>,
}

impl One {
    /// Applies the last event and shows the file. Gives what it has, once it is known.
    fn update(ui: &mut Ui, accepts: Accepts, fill: impl FnOnce(&mut Ui, &Info)) -> (Self, Option<Info>) {
        let mut own: Self = ui.state();
        own.output.update(ui);
        if own.files.update(ui, accepts) {
            own.output.clear();
        }
        own.findings.update(ui, &own.files.list, || Work::Media(Task::Inspect));
        own.files.show(ui, accepts, false, &|file| note_of(&own.findings, file));
        let info = own.files.list.first().and_then(|file| info_of(&own.findings, file)).cloned();
        if let (Some(info), Some(file)) = (&info, own.files.list.first())
            && own.ready.as_ref() != Some(&file.place)
        {
            own.ready = Some(file.place.clone());
            fill(ui, info);
        }
        if own.findings.is_busy() {
            ui.status("Leyendo el archivo…");
        }
        (own, info)
    }
}

pub fn gif(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige el video", extensions: VIDEO, several: false, folders: false };
    const RATES: [u32; 5] = [8, 10, 12, 15, 25];
    /// Longer ones are huge, and a video is better for them.
    const USUAL: f64 = 5.0;
    let (mut own, info) = One::update(ui, ACCEPTS, |ui, info| {
        ui.set_text("start", "0:00");
        ui.set_text("end", &show_time(info.seconds.unwrap_or(USUAL).min(USUAL)));
        ui.default_text("width", "480");
    });
    let Some(info) = info else {
        if own.files.list.is_empty() {
            ui.note("Convierte una parte de un video en una animación GIF, sin sonido.");
        }
        return ui.keep(own);
    };
    let Some(video) = &info.video else {
        ui.error(&Error::new("Este archivo no tiene video"), "");
        return ui.keep(own);
    };
    let range = range(ui, info.seconds);
    let most = if video.width > 0 { video.width.min(MAX_WIDTH) } else { MAX_WIDTH };
    let width = number(ui, "width", "Ancho", 16, u64::from(MAX_WIDTH));
    ui.default_choice("rate", 2);
    ui.flow(|ui| {
        ui.input("width", "Ancho en píxeles", 80).invalid(width.is_err());
    });
    let rate = RATES[ui.labelled("rate", "Imágenes por segundo", &RATES.map(|rate| rate.to_string()).each_ref().map(String::as_str))];
    let options = range.and_then(|range| Ok(Gif { range, width: width?.min(most.into()) as u32, rate }));
    let options = options.and_then(|options| {
        let length = options.range.end.or(info.seconds).map(|end| end - options.range.start);
        let Some(length) = length else { return Err(Error::new("Escribe el final: este archivo no dice cuánto dura")) };
        let frames = media::frames(length, rate);
        if frames > MAX_FRAMES {
            return Err(Error::new(format!("Son {frames} imágenes y el máximo es {MAX_FRAMES}. Acorta la parte o baja las imágenes por segundo.")));
        }
        let height = if video.width > 0 { (u64::from(options.width) * u64::from(video.height)).div_ceil(video.width.into()) as u32 } else { options.width * 9 / 16 };
        let (least, most) = media::estimate(options.width, height, frames);
        ui.note(&format!("{} × {height}, {} en {frames} imágenes. Pesará entre {} y {}, según cuánto se mueva.", options.width, show_time(length), size(least), size(most)));
        if most > 40_000_000 {
            ui.note("Es mucho para un GIF. Con menos ancho, menos imágenes por segundo o menos tiempo pesa menos.");
        }
        Ok(options)
    });
    if let Err(error) = &options {
        ui.error(error, "");
    }
    own.output.show_folder(ui, &own.files.list);
    if let Ok(options) = options
        && ui.clicked("run")
    {
        own.output.start(ui, Work::Media(Task::Gif(options)), &own.files.list, "GIF", false);
    }
    own.output.show(ui, "run", "Crear GIF", options.is_ok());
    ui.keep(own);
}

pub fn cut(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige el video o el audio", extensions: CUTTABLE, several: false, folders: false };
    let (mut own, info) = One::update(ui, ACCEPTS, |ui, info| {
        ui.set_text("start", "0:00");
        ui.set_text("end", &info.seconds.map(show_time).unwrap_or_default());
    });
    let Some(info) = info else {
        if own.files.list.is_empty() {
            ui.note("Guarda una parte de un video o de un audio en segundos y sin perder calidad. Admite MP4, MOV, M4A, WebM, MKV, MP3 y WAV.");
        }
        return ui.keep(own);
    };
    if !info.can_cut {
        ui.error(&Error::new("Este formato no se puede recortar sin volver a codificarlo. De un audio puedes sacar antes un MP3 con «Extraer audio»."), "");
        return ui.keep(own);
    }
    let range = range(ui, info.seconds);
    match &range {
        Ok(range) => {
            if let Some(end) = range.end.or(info.seconds) {
                ui.note(&format!("Quedan {}.", show_time(end - range.start)));
            }
        }
        Err(error) => {
            ui.error(error, "");
        }
    }
    own.output.show_folder(ui, &own.files.list);
    if let Ok(range) = range
        && ui.clicked("run")
    {
        own.output.start(ui, Work::Media(Task::Cut(range)), &own.files.list, "recorte", false);
    }
    own.output.show(ui, "run", "Recortar", range.is_ok());
    if info.video.is_some() {
        ui.note("Copia el video tal como está, así que solo puede empezar en un fotograma clave: el que esté justo antes del inicio que elijas, a veces unos segundos antes. No copia los subtítulos, ni la fecha y el lugar en que se grabó.");
    }
    ui.keep(own);
}

pub fn audio(ui: &mut Ui) {
    const ACCEPTS: Accepts = Accepts { label: "Elige los videos o audios", extensions: BOTH, several: true, folders: false };
    let (mut files, mut findings, mut output): (Files, Findings, Output) = ui.state();
    output.update(ui);
    if files.update(ui, ACCEPTS) {
        output.clear();
    }
    findings.update(ui, &files.list, || Work::Media(Task::Inspect));
    files.show(ui, ACCEPTS, false, &|file| note_of(&findings, file));
    if files.list.is_empty() {
        ui.note("Guarda el sonido de un video como MP3 o M4A, o pasa un audio a MP3.");
        return ui.keep((files, findings, output));
    }
    let is_copy = ui.labelled("format", "Formato", &["MP3", "Original"]) == 1;
    let mut task = Task::Sound;
    if is_copy {
        let copies: Vec<&str> = files.list.iter().filter_map(|file| info_of(&findings, file)?.copy.as_deref()).collect();
        let name = |copy: &&str| match *copy {
            "m4a" => "M4A".to_owned(),
            other => format!(".{other}"),
        };
        let kind = copies.first().filter(|first| copies.iter().all(|copy| copy == *first)).map_or("su propio formato".into(), name);
        ui.note(&if copies.is_empty() && !findings.is_busy() { "Estos archivos no tienen dentro un sonido que se pueda copiar aparte. Elige MP3.".into() } else { format!("Copia el sonido tal como está, en {kind}: es muy rápido y no pierde calidad.") });
    } else {
        ui.default_choice("bitrate", 2);
        let bitrate = BITRATES[ui.labelled("bitrate", "Calidad en kbps", &BITRATES.map(|rate| rate.to_string()).each_ref().map(String::as_str))];
        task = Task::Mp3(bitrate);
        let seconds: f64 = files.list.iter().filter_map(|file| info_of(&findings, file)?.seconds).sum();
        if seconds > 0.0 {
            ui.note(&format!("Unos {}. 192 suena bien para música y 96 basta para voz.", size((seconds * f64::from(bitrate) * 125.0) as u64)));
        }
    }
    output.show_folder(ui, &files.list);
    if ui.clicked("run") {
        output.start(ui, Work::Media(task), &files.list, "audio", false);
    }
    output.show(ui, "run", &if files.list.len() == 1 { "Guardar audio".into() } else { format!("Guardar {} audios", files.list.len()) }, true);
    ui.keep((files, findings, output));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::tests::Scratch;
    use crate::tools::file_panel::tests::{pick, settle};
    use crate::ui::{Driver, Kind};

    const CLIP: &[u8] = include_bytes!("../../data/test/clip.mp4");

    fn notes(tool: &Driver) -> String {
        tool.view.items().filter(|item| matches!(item.kind, Kind::Note)).map(|item| item.text.to_string()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_lists_agree() {
        assert_eq!(BOTH, [VIDEO, AUDIO].concat());
        assert!(CUTTABLE.iter().all(|known| BOTH.contains(known)));
    }

    #[test]
    fn cuts_a_video() {
        let folder = Scratch::new();
        let path = folder.file("viaje.mp4", CLIP);
        let mut tool = Driver::new(cut);
        tool.send("files", pick(&[&path]));
        settle(&mut tool);
        assert_eq!((tool.view.find("start").unwrap().text.as_ref(), tool.view.find("end").unwrap().text.as_ref()), ("0:00", "0:06"));
        tool.type_in("start", "0:07");
        assert!(tool.error().unwrap().contains("después del final"));
        assert!(tool.view.find("run").unwrap().disabled);
        tool.type_in("start", "x");
        assert!(tool.error().unwrap().starts_with("Inicio"));
        tool.type_in("start", "3").type_in("end", "0:04");
        assert!(tool.error().is_none() && notes(&tool).contains("Quedan 0:01."));
        tool.click("run");
        settle(&mut tool);
        assert!(folder.0.join("viaje (recorte).mp4").is_file());
        assert!(notes(&tool).contains("fotograma clave anterior a 0:03"));
        // Another file has other times.
        let other = folder.file("otro.mp4", CLIP);
        tool.send("files", pick(&[&other]));
        settle(&mut tool);
        assert_eq!(tool.view.find("end").unwrap().text.as_ref(), "0:06");
    }

    #[test]
    fn copies_the_sound_of_several() {
        let folder = Scratch::new();
        let (good, bad) = (folder.file("a.mp4", CLIP), folder.file("b.mp4", "nada"));
        let mut tool = Driver::new(audio);
        tool.send("files", pick(&[&good, &bad]));
        settle(&mut tool);
        tool.choose("format", 1);
        assert!(notes(&tool).contains("en M4A"));
        tool.click("run");
        settle(&mut tool);
        let made: Vec<_> = std::fs::read_dir(&folder.0).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        assert!(made.contains(&"a.m4a".to_owned()) && made.len() == 3, "{made:?}");
        assert!(tool.error().unwrap().starts_with("1 archivo sin procesar"));
    }

    #[test]
    fn limits_a_gif() {
        let folder = Scratch::new();
        let path = folder.file("a.mp4", CLIP);
        let mut tool = Driver::new(gif);
        tool.send("files", pick(&[&path]));
        settle(&mut tool);
        assert_eq!(tool.view.find("end").unwrap().text.as_ref(), "0:05");
        // Never wider than the video.
        assert!(notes(&tool).contains("120 × 160, 0:05 en 60 imágenes"), "{}", notes(&tool));
        tool.type_in("width", "5");
        assert!(tool.error().unwrap().starts_with("Ancho") && tool.view.find("run").unwrap().disabled);
        // A sound has no pictures.
        let sound = folder.file("a.wav", [b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\0\x10\0\0".as_slice(), &[128; 4096]].concat());
        tool.send("files", pick(&[&sound]));
        settle(&mut tool);
        assert_eq!(tool.error(), Some("Este archivo no tiene video"));
    }
}
