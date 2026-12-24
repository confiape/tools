use std::sync::Arc;
use std::time::Duration;

use crate::error::Error;
use crate::net::http::{self, Cut, LIMIT, Request, Response};
use crate::net::{Task, address};
use crate::ui::{Cell, Content, Event, Row, Tone, Ui};
use crate::{Result, encoding, files::names, js, json};

use super::curl_code::{Body, CurlRequest, parse_curl};
use super::file_panel;
use super::http_status::STATUSES;
use super::net_panel::{self, Gate, REFRESH};

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const BODIES: [&str; 3] = ["JSON", "Formulario", "Texto"];
/// Letters of a body on the screen. Saving it gives all of them.
const SHOWN: usize = 300_000;
const TIMEOUT: u64 = 30;

#[derive(Default)]
struct Work {
    received: usize,
    result: Option<Result<Arc<Response>>>,
}

#[derive(Default)]
struct State {
    task: Option<Task<Work>>,
    /// Method of a command that is not in the list.
    method: Option<String>,
    /// What a pasted command had and is not here.
    notes: Vec<String>,
    error: Option<(Error, &'static str)>,
    shown: Option<Shown>,
    gate: Gate,
}

/// A response ready for the screen, so it is not prepared again after every event.
struct Shown {
    response: Arc<Response>,
    text: Option<Arc<str>>,
    pretty: Option<Arc<str>>,
    is_short: bool,
}

impl Shown {
    fn new(response: Arc<Response>) -> Self {
        let text = std::str::from_utf8(&response.body).ok().or_else(|| {
            // A letter can be cut at the end.
            let error = std::str::from_utf8(&response.body).err()?;
            let good = &response.body[..error.valid_up_to()];
            (response.cut.is_some() && error.error_len().is_none()).then(|| std::str::from_utf8(good).ok()).flatten()
        });
        let text = text.filter(|text| !text.contains('\0'));
        let is_json = response.header("content-type").is_some_and(|kind| kind.to_ascii_lowercase().contains("json")) || text.is_some_and(|text| text.trim_start().starts_with(['{', '[']));
        let pretty = text.filter(|text| is_json && text.len() <= SHOWN).and_then(|text| json::parse(text).ok()).map(|node| json::stringify(&node, json::PRETTY));
        let mut is_short = false;
        let mut shorten = |text: &str| -> Arc<str> {
            is_short |= text.len() > SHOWN;
            text[..text.floor_char_boundary(SHOWN)].into()
        };
        let (text, pretty) = (text.map(&mut shorten), pretty.as_deref().map(&mut shorten));
        Self { response, text, pretty, is_short }
    }

    fn file_name(&self) -> String {
        let url = url::Url::parse(&self.response.url).ok();
        let last = url.as_ref().and_then(|url| url.path_segments()?.next_back()).and_then(encoding::percent_decode).unwrap_or_default();
        let name = names::received(&last);
        let has_extension = !names::extension(&name).is_empty();
        let extension = if self.pretty.is_some() { "json" } else { self.response.header("content-type").map_or("bin", extension_of) };
        match (last.is_empty(), has_extension) {
            (true, _) => format!("respuesta.{extension}"),
            (false, true) => name,
            (false, false) => format!("{name}.{extension}"),
        }
    }
}

fn extension_of(kind: &str) -> &'static str {
    let kind = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    match &*kind {
        "text/html" => "html",
        "text/css" => "css",
        "text/csv" => "csv",
        "application/javascript" | "text/javascript" => "js",
        "application/xml" | "text/xml" => "xml",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        kind if kind.starts_with("text/") => "txt",
        _ => "bin",
    }
}

/// Parts of a form that has no files.
fn multipart(parts: &[super::curl_code::FormPart]) -> (String, String) {
    let mut separator = "tools-boundary".to_owned();
    while parts.iter().any(|part| part.value.contains(&separator)) {
        separator.push('x');
    }
    let quote = |text: &str| text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
    let mut body = String::new();
    for part in parts {
        body += &format!("--{separator}\r\nContent-Disposition: form-data; name=\"{}\"\r\n", quote(&part.name));
        if let Some(mime) = &part.mime {
            body += &format!("Content-Type: {}\r\n", mime.replace(['\r', '\n'], " "));
        }
        body += &format!("\r\n{}\r\n", part.value);
    }
    body += &format!("--{separator}--\r\n");
    (body, format!("multipart/form-data; boundary={separator}"))
}

/// Fills the screen with a command.
fn fill(ui: &mut Ui, state: &mut State, request: CurlRequest) {
    let mut notes: Vec<String> = request.unsupported.iter().map(|part| format!("No se aplica: {part}")).collect();
    let mut headers = request.headers;
    let has = |headers: &[(String, String)], name: &str| headers.iter().any(|(known, _)| known.eq_ignore_ascii_case(name));
    if let Some(auth) = &request.auth {
        headers.push(("Authorization".into(), format!("Basic {}", encoding::to_base64(format!("{}:{}", auth.user, auth.password).as_bytes()))));
    }
    if let Some(proxy) = &request.proxy {
        notes.push(format!("No se aplica: el proxy {proxy}"));
    }
    let body = match request.body {
        None => String::new(),
        Some(Body::Text(text)) => text,
        Some(Body::File(path)) => {
            notes.push(format!("El cuerpo era el archivo «{path}»: pega aquí su contenido"));
            String::new()
        }
        Some(Body::Form(parts)) => {
            let (files, texts): (Vec<_>, Vec<_>) = parts.into_iter().partition(|part| part.is_file);
            notes.extend(files.iter().map(|part| format!("No se envía el archivo «{}» del formulario", part.value)));
            let (body, kind) = multipart(&texts);
            headers.push(("Content-Type".into(), kind));
            body
        }
    };
    let kind = headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).map(|(_, value)| value.to_ascii_lowercase()).unwrap_or_default();
    // The header says exactly how it goes, so the type of the body only helps to write it.
    ui.set_choice("body-type", if kind.contains("json") { 0 } else { 2 });
    if !body.is_empty() && !has(&headers, "content-type") {
        ui.set_choice("body-type", 2);
    }
    let known = METHODS.iter().position(|method| *method == request.method);
    ui.set_choice("method", known.unwrap_or(METHODS.len()));
    state.method = known.is_none().then_some(request.method);
    ui.set_text("url", &request.url);
    ui.set_text("headers", &headers.iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>().join("\n"));
    ui.set_check("headers-open", !headers.is_empty());
    ui.set_text("body", &body);
    ui.set_check("insecure", request.insecure);
    ui.set_text("timeout", &request.timeout.map_or(TIMEOUT, |time| time.ceil().clamp(1.0, 600.0) as u64).to_string());
    state.notes = notes;
}

/// "a=1" in each line, or already joined with "&".
fn form(text: &str) -> String {
    let encode = |text: &str| url::form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>();
    let pair = |line: &str| match line.split_once('=') {
        Some((name, value)) => format!("{}={}", encode(name.trim()), encode(value)),
        None => encode(line.trim()),
    };
    text.lines().filter(|line| !js::is_blank(line)).map(pair).collect::<Vec<_>>().join("&")
}

/// What is on the screen as a request, or the error and where it is.
fn read(ui: &Ui, method: &str) -> std::result::Result<Request, (Error, &'static str)> {
    let url = http::parse_url(&ui.text("url")).map_err(|error| (error, ""))?;
    let mut headers = http::parse_headers(&ui.text("headers")).map_err(|error| (error, "headers"))?;
    let seconds = ui.text("timeout").trim().parse().ok().filter(|seconds| (1..=600).contains(seconds));
    let seconds = seconds.ok_or_else(|| (Error::new("La espera va de 1 a 600 segundos"), ""))?;
    let text = ui.text("body");
    let mut content = None;
    if !text.is_empty() {
        let (kind, bytes) = match ui.choice("body-type") {
            0 => {
                json::parse(&text).map_err(|error| (error, "body"))?;
                ("application/json", text.to_string())
            }
            1 => ("application/x-www-form-urlencoded", form(&text)),
            _ => ("text/plain; charset=utf-8", text.to_string()),
        };
        content = Some(bytes.into_bytes());
        if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("content-type")) {
            headers.push(("Content-Type".into(), kind.into()));
        }
    } else if matches!(method, "POST" | "PUT" | "PATCH") {
        content = Some(Vec::new());
    }
    Ok(Request { method: method.into(), url, headers, body: content, timeout: Duration::from_secs(seconds), follow: ui.is_checked("follow"), insecure: ui.is_checked("insecure") })
}

fn start(request: Request) -> Task<Work> {
    Task::start("http", Work::default(), move |handle| {
        let result = http::send(&request, LIMIT, handle.stop(), &|received| handle.update(|work| work.received = received));
        handle.update(|work| work.result = Some(result.map(Arc::new)));
    })
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    ui.default_text("timeout", &TIMEOUT.to_string());
    if !ui.has_value("follow") {
        ui.set_check("follow", true);
    }
    let is_pasted = ui.typed("url").is_some();
    let typed = ui.text("url");
    if is_pasted && typed.trim_start().get(..5).is_some_and(|start| start.eq_ignore_ascii_case("curl ")) && typed.len() > 8 {
        // One line has no room for the breaks of a long command, which come as spaces.
        let command = if matches!(ui.event_of("url"), Some(Event::Text(_))) { typed.replace(" \\ ", "  ") } else { typed.to_string() };
        match parse_curl(&command) {
            Ok(request) => {
                state.error = None;
                fill(ui, &mut state, request);
            }
            // While it is being typed it is not complete.
            Err(error) => state.error = Some((error, "")),
        }
    } else if is_pasted {
        state.error = None;
        state.notes.clear();
    }
    if ui.clicked("format")
        && let Ok(node) = json::parse(&ui.text("body"))
    {
        ui.set_text("body", &json::stringify(&node, json::PRETTY));
    }
    if ui.clicked("cancel") {
        state.task = None;
    }

    let mut methods = METHODS.to_vec();
    let own = state.method.clone();
    methods.extend(own.as_deref());
    let method = methods[ui.choice("method").min(methods.len() - 1)].to_owned();
    let wants = ui.clicked("send") || ui.clicked("url:enter");
    let request = if wants || state.task.is_none() { Some(read(ui, &method)) } else { None };
    if wants {
        state.task = None;
        state.shown = None;
        state.error = None;
        if let Some(Err(error)) = &request {
            state.error = Some(error.clone());
        }
    }
    if let Some(Ok(request)) = request
        && state.gate.pass(ui, wants, request.url.host_str().is_some_and(|host| net_panel::is_local(host.trim_matches(['[', ']']))))
    {
        state.task = Some(start(request));
    }
    if let Some(result) = state.task.as_ref().and_then(|task| task.look(|work| work.result.take())) {
        state.task = None;
        match result {
            Ok(response) => state.shown = Some(Shown::new(response)),
            Err(error) => state.error = Some((error, "")),
        }
    }

    let is_busy = state.task.is_some();
    let is_wrong = state.error.is_some() && http::parse_url(&ui.text("url")).is_err();
    ui.query("url", "Dirección").placeholder("https://api.example.com/… o un comando curl").invalid(is_wrong);
    ui.flow(|ui| {
        ui.select("method", "Método", &methods);
        if is_busy {
            ui.button("cancel", "Cancelar", "close");
        } else {
            let is_empty = js::is_blank(&ui.text("url"));
            ui.button("send", "Enviar", "").disabled(is_empty).main();
        }
        ui.paste_button("url", "Pegar dirección o curl").disabled(is_busy);
    });
    // Near the button, since the rest can be below the edge of the screen.
    if let Some((error, target)) = &state.error {
        ui.error(error, target);
    }
    state.gate.show(ui);
    if let Some(task) = &state.task {
        let received = task.look(|work| work.received);
        ui.progress(&if received > 0 { format!("Recibiendo… {}", file_panel::size(received as u64)) } else { "Esperando la respuesta…".into() }, -1.0);
        ui.refresh_after(REFRESH);
    }
    if let Some(shown) = &state.shown {
        show_summary(ui, &shown.response);
    }
    ui.warnings_titled("Del comando curl", state.notes.clone());
    let count = http::parse_headers(&ui.text("headers")).map_or(0, |headers| headers.len());
    if ui.details("headers-open", &if count > 0 { format!("Cabeceras ({count})") } else { "Cabeceras".into() }) {
        ui.panel("headers", "Cabeceras, una por línea").lines(4).placeholder("Authorization: Bearer …\nAccept: application/json");
    }
    if !matches!(&*method, "GET" | "HEAD") || !ui.text("body").is_empty() {
        ui.flow(|ui| {
            let kind = ui.labelled("body-type", "Cuerpo", &BODIES);
            if kind == 0 {
                let is_empty = js::is_blank(&ui.text("body"));
                ui.button("format", "Formatear JSON", "").disabled(is_empty);
            }
        });
        let example = ["{\"nombre\": \"valor\"}", "nombre=valor\notro=valor", ""][ui.choice("body-type").min(2)];
        ui.panel("body", "Cuerpo").lines(7).placeholder(example);
    }
    if ui.details("options", "Opciones") {
        ui.flow(|ui| {
            ui.input("timeout", "Esperar como mucho (segundos)", 80);
            ui.check("follow", "Seguir redirecciones", true);
        });
        ui.flow(|ui| {
            ui.check("insecure", "No comprobar el certificado (solo para servidores de desarrollo)", false);
        });
    }
    if ui.is_checked("insecure") {
        ui.warnings(vec!["No se comprueba quién es el servidor: otro podría leer o cambiar lo que envías. Vuelve a comprobarse al salir de esta herramienta".into()]);
    }
    if let Some(shown) = &state.shown {
        show_response(ui, shown);
    }
    ui.keep(state);
}

fn show_summary(ui: &mut Ui, response: &Response) {
    let name = STATUSES.iter().find(|status| status.code == response.status).map_or("", |status| status.name);
    let summary = format!(
        "{} {name} · {} · {}",
        response.status,
        net_panel::time(response.total),
        file_panel::size(response.body.len() as u64)
    );
    if response.status < 400 {
        ui.success(&summary);
    } else {
        ui.error(&Error::new(summary), "");
    }
}

fn show_response(ui: &mut Ui, shown: &Shown) {
    let response = &shown.response;
    ui.heading("Respuesta");
    let host = url::Url::parse(&response.url).ok();
    let is_near = host.as_ref().and_then(|url| url.host_str()).and_then(|host| host.parse().ok()).is_some_and(address::is_local);
    ui.note(&format!("{} · {} · primera respuesta en {}{}", response.url, response.version, net_panel::time(response.first), if is_near { " · red local" } else { "" }));
    let cut = match response.cut {
        Some(Cut::Limit) => Some(format!("La respuesta es más larga: solo se leyeron los primeros {}", file_panel::size(LIMIT as u64))),
        Some(Cut::Time) => Some("Se acabó el tiempo antes de que llegara todo".into()),
        Some(Cut::Broken) => Some("La conexión se cortó antes de que llegara todo".into()),
        None => None,
    };
    let short = shown.is_short.then(|| "Aquí se ve solo el principio. Al guardarla está entera".to_owned());
    ui.warnings(cut.into_iter().chain(short).collect());
    if ui.details("response-headers", &format!("Cabeceras de la respuesta ({})", response.headers.len())) {
        let row = |(name, value): &(String, String)| Row::from(vec![Cell::bold(name), Cell { copy: true, ..Cell::mono(value) }]);
        ui.table("response-table", &[], &[1.0, 2.0], response.headers.iter().map(row).collect());
    }
    if response.body.is_empty() {
        ui.status("Sin cuerpo");
        return;
    }
    let is_pretty = shown.pretty.is_some() && ui.segmented("view", "Ver el cuerpo", &["JSON con formato", "Como llegó"]) == 0;
    match if is_pretty { &shown.pretty } else { &shown.text } {
        Some(text) => {
            ui.output("Cuerpo de la respuesta", text.clone()).lines(18);
        }
        None => {
            let kind = response.header("content-type").unwrap_or("tipo desconocido");
            ui.table("binary", &[], &[1.0], vec![Row::from(vec![Cell::new("No es texto").note(kind).tone(Tone::Muted)])]);
        }
    }
    ui.flow(|ui| {
        ui.save("Guardar respuesta", &shown.file_name(), Content::Bytes(response.body.clone().into()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::http::tests::serve;
    use crate::tools::file_panel::tests::settle;
    use crate::ui::Driver;
    use std::io::Write;

    fn echo() -> String {
        serve(|request, stream| {
            let body = json::quote(&request);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{{\"r\":{body}}}", body.len() + 6).unwrap();
        })
    }

    #[test]
    fn sends_json_and_shows_it() {
        let mut tool = Driver::new(show);
        assert!(tool.view.find("body").is_none());
        tool.type_in("url", &echo()).choose("method", 1).type_in("body", "{\"a\":1}").click("send");
        settle(&mut tool);
        assert!(tool.view.find("success").unwrap().text.starts_with("200 "), "{:?}", tool.view.find("success"));
        let body = tool.output("Cuerpo de la respuesta");
        assert!(body.starts_with("{\n  \"r\": \"POST / HTTP") && body.contains("content-type: application/json"), "{body}");
        tool.choose("view", 1);
        assert!(tool.output("Cuerpo de la respuesta").starts_with("{\"r\":"));
        tool.click("format");
        assert_eq!(&*tool.view.find("body").unwrap().text, "{\n  \"a\": 1\n}");
        tool.type_in("body", "{").click("send");
        assert_eq!(tool.view.find("error").unwrap().target, "body");
    }

    #[test]
    fn a_pasted_command_fills_everything() {
        let mut tool = Driver::new(show);
        let command = format!("curl -k -X PURGE '{}/a?b=1' -H 'X-Uno: 1' -u ana:x -d 'a=1&b=2' -m 2.5 --retry 3", echo());
        tool.send("url", Event::Replace(command));
        assert!(tool.view.find("url").unwrap().text.ends_with("/a?b=1"));
        assert_eq!(&*tool.view.find("headers").unwrap().text, "X-Uno: 1\nContent-Type: application/x-www-form-urlencoded\nAuthorization: Basic YW5hOng=");
        assert_eq!((&*tool.view.find("body").unwrap().text, tool.view.find("warnings:Del comando curl").unwrap().options.len()), ("a=1&b=2", 1));
        assert!(tool.view.find("warnings:Avisos").unwrap().options[0].contains("quién es el servidor"));
        tool.click("send");
        settle(&mut tool);
        assert!(tool.output("Cuerpo de la respuesta").contains("PURGE /a?b=1 ") && tool.output("Cuerpo de la respuesta").contains("a=1&b=2"));
    }

    #[test]
    fn a_command_pasted_in_one_line_works_too() {
        let mut tool = Driver::new(show);
        tool.type_in("url", "curl 'https://a.com' \\   -H 'A: 1' \\   --compressed");
        assert_eq!((&*tool.view.find("url").unwrap().text, &*tool.view.find("headers").unwrap().text), ("https://a.com", "A: 1"));
    }

    #[test]
    fn makes_forms() {
        assert_eq!(form("a=1 2\n\nñ=&\nsolo"), "a=1+2&%C3%B1=%26&solo");
        let request = parse_curl("curl a.com -F a=1 -F f=@x").unwrap();
        let mut tool = Driver::new(show);
        tool.send("url", Event::Replace("curl a.com -F a=1 -F f=@x".into()));
        assert!(matches!(request.body, Some(Body::Form(_))));
        let body = tool.view.find("body").unwrap().text.clone();
        assert!(body.contains("name=\"a\"\r\n\r\n1\r\n--tools-boundary--") && !body.contains('@'), "{body}");
    }

    #[test]
    fn names_the_file() {
        let name = |url: &str, kind: &str| {
            let response = Response { status: 200, version: "", url: url.into(), headers: vec![("content-type".into(), kind.into())], body: b"x".to_vec(), cut: None, first: Duration::ZERO, total: Duration::ZERO };
            Shown::new(Arc::new(response)).file_name()
        };
        assert_eq!(name("https://a.com/", "text/html; charset=utf-8"), "respuesta.html");
        assert_eq!(name("https://a.com/foto.png?x", "image/png"), "foto.png");
        assert_eq!(name("https://a.com/..%2F..%2Fetc", "x/y"), "_.._.._etc");
    }

    #[test]
    fn a_cut_letter_is_still_text() {
        let shown = |body: &[u8], cut| Shown::new(Arc::new(Response { status: 200, version: "", url: String::new(), headers: vec![], body: body.to_vec(), cut, first: Duration::ZERO, total: Duration::ZERO })).text.is_some();
        assert!(shown(b"a\xc3", Some(Cut::Limit)) && !shown(b"a\xc3", None) && !shown(b"\x89PNG\0", None) && !shown(b"a\xffb", Some(Cut::Limit)));
    }

    #[test]
    fn can_be_cancelled() {
        let mut tool = Driver::new(show);
        tool.type_in("url", &serve(|_, _| std::thread::sleep(Duration::from_secs(5)))).click("send");
        assert!(tool.view.find("progress").is_some());
        tool.click("cancel");
        assert!(tool.view.find("progress").is_none() && tool.view.find("send").is_some());
    }
}
