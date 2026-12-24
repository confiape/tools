mod request;

pub use request::{Auth, Body, CurlRequest, FormPart, parse_curl};

use crate::ui::Ui;
use crate::{Result, js};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Fetch,
    Python,
    Rust,
}

#[derive(Debug, Default)]
pub struct Code {
    pub code: String,
    pub unsupported: Vec<String>,
    pub notes: Vec<String>,
}

pub fn curl_to_code(source: &str, language: Language) -> Result<Code> {
    let mut request = parse_curl(source)?;
    let mut code = Code { unsupported: std::mem::take(&mut request.unsupported), notes: std::mem::take(&mut request.notes), ..Code::default() };
    code.code = match language {
        Language::Fetch => to_fetch(&request, &mut code),
        Language::Python => to_python(&request, &mut code),
        Language::Rust => to_rust(&request, &mut code),
    };
    Ok(code)
}

/// Escapes control characters and line separators.
fn quoted(text: &str, escape: impl Fn(u32) -> String) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\x1f' | '\x7f'..='\u{9f}' | '\u{2028}' | '\u{2029}' => out.push_str(&escape(c as u32)),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Also valid in Python.
fn js_string(text: &str) -> String {
    quoted(text, |code| format!("\\u{code:04x}"))
}

fn rust_string(text: &str) -> String {
    quoted(text, |code| format!("\\u{{{code:x}}}"))
}

fn file_name(part: &FormPart) -> &str {
    part.file_name.as_deref().unwrap_or_else(|| part.value.rsplit(['/', '\\']).next().unwrap_or_default())
}

/// One value per name, for the libraries that take a dictionary.
fn merge_headers(headers: &[(String, String)]) -> Vec<(String, String)> {
    let mut merged: Vec<(String, String)> = Vec::new();
    for (name, value) in headers {
        match merged.iter_mut().find(|(known, _)| known.eq_ignore_ascii_case(name)) {
            Some((_, known)) => {
                known.push_str(if name.eq_ignore_ascii_case("cookie") { "; " } else { ", " });
                known.push_str(value);
            }
            None => merged.push((name.clone(), value.clone())),
        }
    }
    merged
}

/// Names that fetch ignores or rejects when it runs in a browser.
fn is_browser_only(name: &str) -> bool {
    const NAMES: [&str; 13] =
        ["accept-charset", "connection", "cookie", "date", "expect", "host", "keep-alive", "origin", "referer", "te", "trailer", "transfer-encoding", "upgrade"];
    let name = name.to_ascii_lowercase();
    NAMES.contains(&&*name) || name == "via" || name.starts_with("proxy-") || name.starts_with("sec-")
}

fn to_fetch(request: &CurlRequest, code: &mut Code) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut options: Vec<String> = Vec::new();
    let mut headers = request.headers.clone();
    headers.extend(request.auth.as_ref().map(|auth| ("Authorization".into(), auth.basic())));
    let headers = merge_headers(&headers);
    // fetch only corrects the case of the usual methods.
    if request.method != "GET" {
        options.push(format!("method: {},", js_string(&request.method)));
    }
    if !headers.is_empty() {
        options.push("headers: {".into());
        options.extend(headers.iter().map(|(name, value)| format!("  {}: {},", js_string(name), js_string(value))));
        options.push("},".into());
    }
    let mut reads_files = false;
    match &request.body {
        None => {}
        Some(Body::Text(text)) => options.push(format!("body: {},", js_string(text))),
        Some(Body::File(path)) => {
            reads_files = true;
            lines.extend(["import { readFile } from \"node:fs/promises\";".into(), String::new()]);
            options.push(format!("body: await readFile({}),", js_string(path)));
        }
        Some(Body::Form(parts)) => {
            reads_files = parts.iter().any(|part| part.is_file);
            if reads_files {
                lines.extend(["import { openAsBlob } from \"node:fs\";".into(), String::new()]);
            }
            lines.push("const form = new FormData();".into());
            for part in parts {
                let mime = part.mime.as_ref().filter(|mime| !mime.is_empty()).map(|mime| format!(", {{ type: {} }}", js_string(mime))).unwrap_or_default();
                let (name, value) = (js_string(&part.name), js_string(&part.value));
                let given_name = part.file_name.as_ref().filter(|name| !name.is_empty());
                lines.push(if part.is_file {
                    format!("form.append({name}, await openAsBlob({value}{mime}), {});", js_string(file_name(part)))
                } else if !mime.is_empty() || given_name.is_some() {
                    let file_name = given_name.map(|name| format!(", {}", js_string(name))).unwrap_or_default();
                    format!("form.append({name}, new Blob([{value}]{mime}){file_name});")
                } else {
                    format!("form.append({name}, {value});")
                });
            }
            lines.push(String::new());
            options.push("body: form,".into());
            if parts.iter().any(|part| !part.is_file && part.mime.as_ref().is_some_and(|mime| !mime.is_empty()) && part.file_name.as_ref().is_none_or(String::is_empty)) {
                code.notes.push("fetch agrega un nombre de archivo a los campos con type".into());
            }
        }
    }
    if let Some(timeout) = request.timeout {
        options.push(format!("signal: AbortSignal.timeout({}),", js::number((timeout * 1000.0 + 0.5).floor())));
    }
    if reads_files {
        let note = "Lee archivos con Node; en un navegador hay que usar un File elegido por el usuario";
        // Before the note of the form, which is less important.
        let at = code.notes.len() - usize::from(code.notes.last().is_some_and(|last| last.starts_with("fetch agrega")));
        code.notes.insert(at, note.into());
    }
    if request.body.is_some() && matches!(&*request.method.to_ascii_uppercase(), "GET" | "HEAD") {
        code.notes.push(format!("fetch no permite un cuerpo con {}: este código dará error", request.method));
    }
    let blocked: Vec<&str> = headers.iter().map(|(name, _)| &**name).filter(|name| is_browser_only(name)).collect();
    if !blocked.is_empty() {
        code.notes.push(format!("En un navegador, fetch no deja cambiar: {}. En Node, sí", blocked.join(", ")));
    }
    if request.insecure {
        code.unsupported.push("-k (fetch no puede aceptar certificados no válidos)".into());
    }
    if let Some(proxy) = &request.proxy {
        code.unsupported.push(format!("-x {proxy} (fetch no tiene opción de proxy)"));
    }
    let url = js_string(&request.url);
    if options.is_empty() {
        lines.push(format!("const response = await fetch({url});"));
    } else {
        lines.push(format!("const response = await fetch({url}, {{"));
        lines.extend(options.iter().map(|line| format!("  {line}")));
        lines.push("});".into());
    }
    lines.push("console.log(response.status, await response.text());\n".into());
    lines.join("\n")
}

const INSECURE: &str = "-k desactiva la comprobación del certificado: no lo uses en producción";

fn to_python(request: &CurlRequest, code: &mut Code) -> String {
    let method = &request.method;
    let mut lines: Vec<String> = Vec::new();
    if matches!(&**method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS") {
        lines.push(format!("response = requests.{}(", method.to_lowercase()));
    } else {
        lines.push("response = requests.request(".into());
        lines.push(format!("    {},", js_string(method)));
    }
    lines.push(format!("    {},", js_string(&request.url)));
    let headers = merge_headers(&request.headers);
    if !headers.is_empty() {
        lines.push("    headers={".into());
        lines.extend(headers.iter().map(|(name, value)| format!("        {}: {},", js_string(name), js_string(value))));
        lines.push("    },".into());
    }
    // requests encodes a str as Latin-1 in some versions.
    let encode = |is_ascii: bool| if is_ascii { "" } else { ".encode()" };
    match &request.body {
        None => {}
        Some(Body::Text(text)) => lines.push(format!("    data={}{},", js_string(text), encode(text.is_ascii()))),
        Some(Body::File(path)) => lines.push(format!("    data=open({}, \"rb\"),", js_string(path))),
        Some(Body::Form(parts)) => {
            lines.push("    files=[".into());
            for part in parts {
                let mime = part.mime.as_ref().filter(|mime| !mime.is_empty()).map(|mime| format!(", {}", js_string(mime))).unwrap_or_default();
                let value = js_string(&part.value);
                let content = if part.is_file { format!("open({value}, \"rb\")") } else { value };
                let has_name = part.is_file || part.file_name.as_ref().is_some_and(|name| !name.is_empty());
                let name = if has_name { js_string(file_name(part)) } else { "None".into() };
                lines.push(format!("        ({}, ({name}, {content}{mime})),", js_string(&part.name)));
            }
            lines.push("    ],".into());
        }
    }
    if let Some(Auth { user, password }) = &request.auth {
        let encode = encode(user.is_ascii() && password.is_ascii());
        lines.push(format!("    auth=({}{encode}, {}{encode}),", js_string(user), js_string(password)));
    }
    if let Some(proxy) = request.proxy.as_deref().map(js_string) {
        lines.push(format!("    proxies={{\"http\": {proxy}, \"https\": {proxy}}},"));
    }
    if request.insecure {
        lines.push("    verify=False,".into());
        code.notes.push(INSECURE.into());
    }
    if let Some(timeout) = request.timeout {
        lines.push(format!("    timeout={},", js::number(timeout)));
    }
    format!("import requests\n\n{}\n)\nprint(response.status_code, response.text)\n", lines.join("\n"))
}

fn to_rust(request: &CurlRequest, code: &mut Code) -> String {
    let mut builder: Vec<String> = Vec::new();
    if request.insecure {
        builder.push("    .danger_accept_invalid_certs(true)".into());
        code.notes.push(INSECURE.into());
    }
    if let Some(proxy) = &request.proxy {
        builder.push(format!("    .proxy(reqwest::Proxy::all({})?)", rust_string(proxy)));
    }
    let mut lines: Vec<String> = Vec::new();
    if builder.is_empty() {
        lines.push("let client = reqwest::Client::new();".into());
    } else {
        lines.push("let client = reqwest::Client::builder()".into());
        lines.append(&mut builder);
        lines.push("    .build()?;".into());
    }
    let (method, url) = (&request.method, rust_string(&request.url));
    let mut calls: Vec<String> = Vec::new();
    calls.push(if matches!(&**method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD") {
        format!(".{}({url})", method.to_lowercase())
    } else {
        format!(".request(reqwest::Method::from_bytes({}.as_bytes())?, {url})", rust_string(method))
    });
    calls.extend(request.headers.iter().map(|(name, value)| format!(".header({}, {})", rust_string(name), rust_string(value))));
    if let Some(Auth { user, password }) = &request.auth {
        calls.push(format!(".basic_auth({}, Some({}))", rust_string(user), rust_string(password)));
    }
    let mut features = "";
    match &request.body {
        None => {}
        Some(Body::Text(text)) => calls.push(format!(".body({})", rust_string(text))),
        Some(Body::File(path)) => calls.push(format!(".body(std::fs::read({})?)", rust_string(path))),
        Some(Body::Form(parts)) => {
            features = " --features multipart";
            lines.push("let form = reqwest::multipart::Form::new()".into());
            for part in parts {
                let (name, value) = (rust_string(&part.name), rust_string(&part.value));
                let mime = part.mime.as_ref().filter(|mime| !mime.is_empty()).map(|mime| format!(".mime_str({})?", rust_string(mime))).unwrap_or_default();
                let has_name = part.is_file || part.file_name.as_ref().is_some_and(|name| !name.is_empty());
                if !has_name && mime.is_empty() {
                    lines.push(format!("    .text({name}, {value})"));
                    continue;
                }
                let content = if part.is_file { format!("bytes(std::fs::read({value})?)") } else { format!("text({value})") };
                let file_name = if has_name { format!(".file_name({})", rust_string(file_name(part))) } else { String::new() };
                lines.push(format!("    .part({name}, reqwest::multipart::Part::{content}{file_name}{mime})"));
            }
            if let Some(last) = lines.last_mut() {
                last.push(';');
            }
            calls.push(".multipart(form)".into());
        }
    }
    if let Some(timeout) = request.timeout {
        let seconds = js::number(timeout) + if timeout.fract() == 0.0 { ".0" } else { "" };
        calls.push(format!(".timeout(std::time::Duration::from_secs_f64({seconds}))"));
    }
    calls.extend([".send()".into(), ".await?;".into()]);
    lines.push("let response = client".into());
    lines.extend(calls.iter().map(|line| format!("    {line}")));
    lines.push("println!(\"{} {}\", response.status(), response.text().await?);".into());
    lines.push("Ok(())".into());
    let body: String = lines.iter().map(|line| format!("    {line}\n")).collect();
    format!(
        "// cargo add reqwest{features}\n// cargo add tokio --features macros,rt-multi-thread\n\n#[tokio::main]\nasync fn main() -> Result<(), Box<dyn std::error::Error>> {{\n{body}}}\n"
    )
}

pub fn show(ui: &mut Ui) {
    let language = [Language::Fetch, Language::Python, Language::Rust][ui.segmented("language", "Lenguaje", &["JS fetch", "Python requests", "Rust reqwest"])];
    let source = ui.text("source");
    let result = if js::is_blank(&source) { Ok(Code::default()) } else { curl_to_code(&source, language) };
    let is_invalid = result.is_err();
    let code = match result {
        Ok(result) => {
            ui.warnings_titled("Opciones sin convertir", result.unsupported);
            ui.warnings_titled("Notas", result.notes);
            result.code
        }
        Err(error) => {
            ui.error(&error, "source");
            String::new()
        }
    };
    ui.split(|ui| {
        let placeholder = "curl https://api.ejemplo.com/items \\\n  -H 'Content-Type: application/json' \\\n  -d '{\"id\": 1}'";
        ui.panel("source", "Comando cURL").lines(16).invalid(is_invalid).placeholder(placeholder);
        ui.output("Código", code).lines(16);
    });
    ui.note("El comando no se ejecuta. El código sigue las redirecciones; curl solo lo hace con -L. Si copias el comando de un navegador, puede llevar tus cookies o tokens.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::ui::Driver;

    const COMMAND: &str = "curl -X POST 'https://a.com/ñ' -H 'X-A: \"q\" \\ $x' -d 'l1\nl2 {} ${b} `c`'";

    fn convert(source: &str, language: Language) -> Code {
        curl_to_code(source, language).unwrap()
    }

    #[test]
    fn writes_fetch() {
        let expected = r#"const response = await fetch("https://a.com/ñ", {
  method: "POST",
  headers: {
    "X-A": "\"q\" \\ $x",
    "Content-Type": "application/x-www-form-urlencoded",
  },
  body: "l1\nl2 {} ${b} `c`",
});
console.log(response.status, await response.text());
"#;
        assert_eq!(convert(COMMAND, Language::Fetch).code, expected);
        assert!(convert("curl a.com", Language::Fetch).code.contains("await fetch(\"http://a.com\");"));
    }

    #[test]
    fn writes_requests() {
        let expected = r#"import requests

response = requests.request(
    "PURGE",
    "http://a.com",
    headers={
        "Content-Type": "application/x-www-form-urlencoded",
    },
    data="ñ".encode(),
    auth=("a".encode(), "ñ".encode()),
    verify=False,
    timeout=3,
)
print(response.status_code, response.text)
"#;
        assert_eq!(convert("curl -X PURGE a.com -d ñ -u a:ñ -k -m 3", Language::Python).code, expected);
    }

    #[test]
    fn writes_reqwest() {
        let code = convert("curl a.com -F a=1 -F f=@x.bin -k -m 3", Language::Rust).code;
        for part in [
            "--features multipart",
            ".danger_accept_invalid_certs(true)",
            ".text(\"a\", \"1\")",
            "Part::bytes(std::fs::read(\"x.bin\")?).file_name(\"x.bin\"));",
            "from_secs_f64(3.0)",
            ".post(\"http://a.com\")",
        ] {
            assert!(code.contains(part), "{part}");
        }
    }

    #[test]
    fn says_what_each_language_cannot_do() {
        let code = convert("curl -k -x p:1 -b a=1 a.com", Language::Fetch);
        assert!(code.unsupported.len() == 2 && code.unsupported[0].contains("-k") && code.unsupported[1].contains("-x"));
        assert!(code.notes.len() == 1 && code.notes[0].contains("Cookie"));
        assert!(convert("curl -X GET -d a a.com", Language::Fetch).notes.concat().contains("no permite un cuerpo"));
    }

    #[test]
    fn joins_repeated_headers_where_a_dictionary_would_lose_them() {
        let source = "curl a.com -H 'X: 1' -H 'x: 2'";
        assert!(convert(source, Language::Python).code.contains("\"X\": \"1, 2\""));
        assert!(convert(source, Language::Rust).code.contains(".header(\"X\", \"1\")\n        .header(\"x\", \"2\")"));
    }

    #[test]
    fn escapes_strings_so_they_are_read_back() {
        let text = "\0\x01\"\\\n\r\t\x7f\u{9b}\u{2028}ñ🚀${a}{b}'";
        assert_eq!(json::scalar(&js_string(text)), json::Scalar::String(text.into()));
        assert_eq!(rust_string(text), r#""\u{0}\u{1}\"\\\n\r\t\u{7f}\u{9b}\u{2028}ñ🚀${a}{b}'""#);
    }

    #[test]
    fn changes_the_language() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "$ curl a.com --raro").choose("language", 2);
        assert!(tool.output("Código").contains("reqwest"));
        assert!(tool.view.find("warnings:Opciones sin convertir").is_some());
        assert!(tool.type_in("source", "ls").error().is_some());
    }
}
