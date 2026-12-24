use std::sync::{Arc, LazyLock};

use regex::Regex;

use crate::encoding::{format_size, from_base64, percent_decode, printable_text, to_base64, to_base64_url};
use crate::ui::{Content, Event, Picked, PickedSource, Ui};
use crate::{Error, Result, js};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileType {
    pub mime: String,
    pub extension: String,
}

impl FileType {
    fn new(mime: &str, extension: &str) -> Self {
        Self { mime: mime.into(), extension: extension.into() }
    }

    fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }
}

pub struct Decoded {
    pub bytes: Vec<u8>,
    /// Media type declared by a data URI, if the input was one.
    pub declared: Option<String>,
}

/// Decodes plain Base64, URL-safe Base64 or a whole data URI.
pub fn decode(input: &str) -> Result<Decoded> {
    let source = js::trim(input);
    if !source.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("data:")) {
        return Ok(Decoded { bytes: from_base64(source)?, declared: None });
    }
    let (head, payload) = source[5..].split_once(',').ok_or_else(|| Error::new("Data URI incompleto: falta la coma antes de los datos"))?;
    let mut params = head.split(';').map(|part| js::trim(part).to_lowercase());
    let mime = params.next().unwrap_or_default();
    let declared = Some(if mime.is_empty() { "text/plain".to_owned() } else { mime });
    let payload = percent_decode(payload).ok_or_else(|| Error::new("El data URI contiene una secuencia % no válida"))?;
    // Some sources percent-encode "+", "/" and "=" inside the URI.
    let bytes = if params.any(|param| param == "base64") { from_base64(&payload)? } else { payload.into_bytes() };
    Ok(Decoded { bytes, declared })
}

const SIGNATURES: &[(usize, &[u8], &str, &str)] = &[
    (0, b"\x89PNG\r\n\x1a\n", "image/png", "png"),
    (0, b"\xff\xd8\xff", "image/jpeg", "jpg"),
    (0, b"GIF8", "image/gif", "gif"),
    (8, b"WEBP", "image/webp", "webp"),
    (0, b"%PDF-", "application/pdf", "pdf"),
    (0, b"PK\x03\x04", "application/zip", "zip"),
    (0, b"\x1f\x8b", "application/gzip", "gz"),
];

/// Detects the type from the content; a declared type is only used as a fallback for images.
pub fn detect_type(bytes: &[u8], declared: Option<&str>) -> Option<FileType> {
    static SVG_START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\x{FEFF}?\s*(?:<\?xml[^>]*\?>\s*)?(?:<!--(?s:.*?)-->\s*|<!DOCTYPE\s+svg[^>]*>\s*)*<svg[\s>]").unwrap());
    for (offset, signature, mime, extension) in SIGNATURES {
        if bytes.get(*offset..).is_some_and(|rest| rest.starts_with(signature)) {
            return Some(FileType::new(mime, extension));
        }
    }
    let svg = || FileType::new("image/svg+xml", "svg");
    if SVG_START.is_match(&String::from_utf8_lossy(&bytes[..bytes.len().min(4096)])) {
        return Some(svg());
    }
    let subtype = declared?.strip_prefix("image/")?;
    if subtype == "svg+xml" {
        return Some(svg());
    }
    let simple = !subtype.is_empty() && subtype.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    simple.then(|| FileType::new(declared.unwrap_or_default(), if subtype == "jpeg" { "jpg" } else { subtype }))
}

pub fn to_data_uri(bytes: &[u8], mime: &str) -> String {
    let mime = if mime.is_empty() { "application/octet-stream" } else { mime };
    format!("data:{mime};base64,{}", to_base64(bytes))
}

const MAX_FILE: u64 = 50 * 1024 * 1024;

#[derive(Default)]
struct State {
    file: Option<Loaded>,
    error: Option<Error>,
}

struct Loaded {
    name: String,
    mime: String,
    bytes: Arc<[u8]>,
}

fn load(picked: &Picked) -> Result<Loaded> {
    let unreadable = |reason: &dyn std::fmt::Display| Error::new(format!("No se pudo leer el archivo: {reason}"));
    let check = |size: u64| match size > MAX_FILE {
        true => Err(Error::new(format!("El archivo pesa {}; el máximo es {}", format_size(size as usize), format_size(MAX_FILE as usize)))),
        false => Ok(()),
    };
    let bytes: Arc<[u8]> = match &picked.source {
        PickedSource::Bytes(bytes) => bytes.clone(),
        PickedSource::Failed(reason) => return Err(unreadable(reason)),
        PickedSource::Uri { .. } => return Err(unreadable(&"no es un archivo")),
        PickedSource::Path(path) => {
            let info = std::fs::metadata(path).map_err(|error| unreadable(&error))?;
            if !info.is_file() {
                return Err(unreadable(&"No es un archivo"));
            }
            check(info.len())?;
            std::fs::read(path).map_err(|error| unreadable(&error))?.into()
        }
    };
    check(bytes.len() as u64)?;
    // Dropped files arrive without a type.
    let mime = match detect_type(&bytes, None) {
        _ if !picked.mime.is_empty() => picked.mime.clone(),
        Some(found) => found.mime,
        None => if printable_text(&bytes).is_some() { "text/plain" } else { "" }.into(),
    };
    Ok(Loaded { name: picked.name.clone(), mime, bytes })
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    if let Some(Event::File(picked)) = ui.event_of("file") {
        let loaded = load(picked);
        state = State::default();
        match loaded {
            Ok(file) => state.file = Some(file),
            Err(error) => state.error = Some(error),
        }
    }
    let (mode, data_uri, url_safe) = ui.flow(|ui| {
        let mode = ui.segmented("mode", "Modo", &["Codificar", "Decodificar", "Archivo"]);
        let data_uri = mode == 2 && ui.segmented("format", "Formato", &["Base64", "Data URI"]) == 1;
        let url_safe = mode != 1 && ui.check_if("url-safe", "Apto para URL", false, !data_uri);
        (mode, data_uri, url_safe)
    });
    let encode = |bytes: &[u8]| if url_safe { to_base64_url(bytes) } else { to_base64(bytes) };
    match mode {
        0 => ui.split(|ui| {
            let encoded = encode(ui.text("text").as_bytes());
            ui.panel("text", "Texto");
            ui.output("Base64", encoded);
        }),
        1 => show_decoded(ui),
        _ => {
            let label = match &state.file {
                Some(file) => format!("{} ({}). Elegir otro", file.name, format_size(file.bytes.len())),
                None => "Elige un archivo".into(),
            };
            ui.file_drop("file", &label);
            if let Some(error) = &state.error {
                ui.error(error, "");
            }
            if let Some(file) = &state.file {
                if let Some(subtype) = file.mime.strip_prefix("image/") {
                    ui.image(subtype, file.bytes.clone());
                }
                if data_uri {
                    ui.output("Data URI", to_data_uri(&file.bytes, &file.mime));
                } else {
                    ui.output("Base64", encode(&file.bytes));
                }
            }
        }
    }
    ui.keep(state);
}

fn show_decoded(ui: &mut Ui) {
    let source = ui.text("encoded");
    let decoded = (!js::is_blank(&source)).then(|| decode(&source));
    let invalid = matches!(decoded, Some(Err(_)));
    ui.panel("encoded", "Base64 o data URI").lines(7).invalid(invalid);
    let Decoded { bytes, declared } = match decoded {
        None => return,
        Some(Err(error)) => {
            ui.error(&error, "");
            return;
        }
        Some(Ok(decoded)) => decoded,
    };
    let bytes: Arc<[u8]> = bytes.into();
    let plain = printable_text(&bytes);
    let found = detect_type(&bytes, declared.as_deref());
    let (name, extension) = match &found {
        Some(found) => (found.mime.as_str(), found.extension.as_str()),
        None if plain.is_some() => ("Texto", "txt"),
        None => ("Datos binarios", "bin"),
    };
    ui.flow(|ui| {
        ui.status(&format!("{name}, {}", format_size(bytes.len())));
        ui.save("Guardar", &format!("decodificado.{extension}"), Content::Bytes(bytes.clone()));
    });
    let is_image = found.as_ref().is_some_and(FileType::is_image);
    if is_image {
        ui.image(extension, bytes.clone());
    }
    if let Some(text) = plain {
        ui.output("Texto", text).lines(7);
    } else if !is_image {
        ui.note("El contenido no es texto. Guárdalo como archivo para abrirlo.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn text(input: &str) -> String {
        String::from_utf8(decode(input).unwrap().bytes).unwrap()
    }

    fn extension(bytes: &[u8]) -> Option<String> {
        detect_type(bytes, None).map(|found| found.extension)
    }

    #[test]
    fn is_utf8_safe_in_both_directions() {
        assert_eq!(to_base64("ñandú 🚀".as_bytes()), "w7FhbmTDuiDwn5qA");
        assert_eq!(text("w7FhbmTDuiDwn5qA"), "ñandú 🚀");
        assert_eq!(to_base64(b"??>>"), "Pz8+Pg==");
        assert_eq!(to_base64_url(b"??>>"), "Pz8-Pg");
        assert_eq!(text("Pz8-Pg"), "??>>");
        assert!(decode("").unwrap().bytes.is_empty());
        assert!(decode("no es base64!").err().unwrap().message.contains("no válido"));
    }

    #[test]
    fn decodes_data_uris() {
        assert_eq!(text("data:text/plain;charset=utf-8;base64,aG9sYQ=="), "hola");
        assert_eq!(text("data:text/plain;base64,aG9sYQ%3D%3D"), "hola");
        assert_eq!(text("data:,hola%20ma%C3%B1ana"), "hola mañana");
        assert_eq!(decode("data:image/PNG;base64,AAAA").unwrap().declared.unwrap(), "image/png");
        assert!(decode("data:image/png;base64").err().unwrap().message.contains("falta la coma"));
        assert!(decode("data:,%E0%A4%A").err().unwrap().message.contains('%'));
    }

    #[test]
    fn builds_data_uris() {
        assert_eq!(to_data_uri(b"hola", "text/plain"), "data:text/plain;base64,aG9sYQ==");
        assert!(to_data_uri(b"hola", "").starts_with("data:application/octet-stream;"));
    }

    #[test]
    fn recognizes_magic_bytes() {
        for (bytes, expected) in [
            (&b"\x89PNG\r\n\x1a\n"[..], Some("png")),
            (b"\xff\xd8\xff\xe0", Some("jpg")),
            (b"GIF89a", Some("gif")),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some("webp")),
            (b"RIFF\0\0\0\0WAVEfmt ", None),
            (b"", None),
            (b"<?xml version=\"1.0\"?>\n<!-- x -->\n<svg xmlns=\"a\">", Some("svg")),
            ("usa <svg> aquí".as_bytes(), None),
        ] {
            assert_eq!(extension(bytes).as_deref(), expected, "{bytes:?}");
        }
    }

    #[test]
    fn trusts_the_content_over_the_declared_type() {
        assert_eq!(detect_type(b"\xff\xd8\xff", Some("image/png")).unwrap().mime, "image/jpeg");
        assert_eq!(detect_type(&[0; 3], Some("image/avif")).unwrap().extension, "avif");
    }

    #[test]
    fn shows_files_text_and_binary() {
        let mut tool = Driver::new(show);
        tool.type_in("text", "año");
        assert_eq!(tool.output("Base64"), "YcOxbw==");
        tool.choose("mode", 1).type_in("encoded", "YcOxbw");
        assert_eq!(tool.output("Texto"), "año");
        tool.type_in("encoded", "AAEC");
        assert_eq!(&*tool.view.find("status").unwrap().text, "Datos binarios, 3 B");
        assert!(tool.view.find("note").is_some());
        let source = PickedSource::Bytes(b"hola"[..].into());
        tool.choose("mode", 2).send("file", Event::File(Picked { name: "a.txt".into(), mime: String::new(), source }));
        assert_eq!(tool.output("Base64"), "aG9sYQ==");
        assert_eq!(tool.choose("format", 1).output("Data URI"), "data:text/plain;base64,aG9sYQ==");
    }
}
