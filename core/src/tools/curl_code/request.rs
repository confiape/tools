//! Reads a cURL command into a description of its request. Nothing is run or sent.

use std::sync::LazyLock;

use regex::Regex;

use crate::shell::{FlagSpec, parse_flags, split};
use crate::{Error, Result, encoding, js};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormPart {
    pub name: String,
    /// Text, or the path of a file.
    pub value: String,
    pub is_file: bool,
    pub file_name: Option<String>,
    pub mime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Text(String),
    File(String),
    Form(Vec<FormPart>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Auth {
    pub user: String,
    pub password: String,
}

impl Auth {
    pub fn basic(&self) -> String {
        format!("Basic {}", encoding::to_base64(format!("{}:{}", self.user, self.password).as_bytes()))
    }
}

#[derive(Debug)]
pub struct CurlRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Body>,
    pub auth: Option<Auth>,
    pub insecure: bool,
    pub proxy: Option<String>,
    /// Seconds.
    pub timeout: Option<f64>,
    /// Flags that change the request and are not in the code.
    pub unsupported: Vec<String>,
    pub notes: Vec<String>,
}

fn short(letter: char) -> Option<&'static str> {
    Some(match letter {
        '0' => "http1.0",
        '1' => "tlsv1",
        '2' => "sslv2",
        '3' => "sslv3",
        '4' => "ipv4",
        '6' => "ipv6",
        '#' => "progress-bar",
        ':' => "next",
        'a' => "append",
        'A' => "user-agent",
        'b' => "cookie",
        'c' => "cookie-jar",
        'C' => "continue-at",
        'd' => "data",
        'D' => "dump-header",
        'e' => "referer",
        'E' => "cert",
        'f' => "fail",
        'F' => "form",
        'g' => "globoff",
        'G' => "get",
        'H' => "header",
        'i' => "include",
        'I' => "head",
        'j' => "junk-session-cookies",
        'J' => "remote-header-name",
        'k' => "insecure",
        'K' => "config",
        'l' => "list-only",
        'L' => "location",
        'm' => "max-time",
        'M' => "manual",
        'n' => "netrc",
        'N' => "no-buffer",
        'o' => "output",
        'O' => "remote-name",
        'p' => "proxytunnel",
        'P' => "ftp-port",
        'q' => "disable",
        'Q' => "quote",
        'r' => "range",
        'R' => "remote-time",
        's' => "silent",
        'S' => "show-error",
        't' => "telnet-option",
        'T' => "upload-file",
        'u' => "user",
        'U' => "proxy-user",
        'v' => "verbose",
        'w' => "write-out",
        'x' => "proxy",
        'X' => "request",
        'y' => "speed-time",
        'Y' => "speed-limit",
        'z' => "time-cond",
        'Z' => "parallel",
        _ => return None,
    })
}

/// They only affect what curl prints or how it connects, so the request is the same without them.
const HARMLESS_SWITCHES: &str = "compressed fail fail-early fail-with-body globoff http1.0 http1.1 http2 http2-prior-knowledge http3 include ipv4 ipv6 keepalive location no-buffer no-keepalive no-progress-meter no-sessionid path-as-is progress-bar show-error silent styled-output no-styled-output tcp-nodelay tlsv1 tlsv1.0 tlsv1.1 tlsv1.2 tlsv1.3 verbose remote-name remote-header-name create-dirs disable basic tcp-fastopen";
const HARMLESS_VALUES: &str = "output write-out trace trace-ascii stderr dump-header keepalive-time output-dir";
const SWITCHES: &str = "get head insecure";
const VALUES: &str = "request url url-query header data data-ascii data-raw data-binary data-urlencode json form form-string user user-agent referer cookie proxy max-time oauth2-bearer range";
/// Known flags that need a value, so that it is not taken for the URL.
const OTHER_VALUES: &str = "aws-sigv4 cacert capath cert cert-type ciphers config connect-timeout connect-to continue-at cookie-jar crlfile curves dns-servers doh-url engine etag-compare etag-save expect100-timeout interface key key-type limit-rate local-port login-options max-filesize max-redirs netrc-file noproxy pass pinnedpubkey preproxy proxy-header proxy-user proto proto-default proto-redir quote referer resolve retry retry-delay retry-max-time socks4 socks4a socks5 socks5-hostname speed-limit speed-time time-cond tls-max tls13-ciphers unix-socket abstract-unix-socket upload-file variable";

fn is_in(list: &str, name: &str) -> bool {
    list.split(' ').any(|word| word == name)
}

fn takes_value(name: &str) -> Option<bool> {
    if [HARMLESS_SWITCHES, SWITCHES].iter().any(|list| is_in(list, name)) {
        return Some(false);
    }
    [VALUES, HARMLESS_VALUES, OTHER_VALUES].iter().any(|list| is_in(list, name)).then_some(true)
}

/// Percent-encoding of everything but A-Z a-z 0-9 - . _ ~ and spaces as "+", as curl does.
fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// content, =content, name=content. `None` for name@file, which would need the file.
fn url_encode_data(value: &str, unsupported: &mut Vec<String>) -> Option<String> {
    let Some(at) = value.find(['=', '@']) else { return Some(percent(value)) };
    let (name, content) = (&value[..at], &value[at + 1..]);
    if value[at..].starts_with('@') {
        unsupported.push(format!("--data-urlencode {value}"));
        return None;
    }
    Some(if name.is_empty() { percent(content) } else { format!("{name}={}", percent(content)) })
}

/// Header with its value: `None` for "Name:", which removes it.
fn read_header(value: &str) -> Option<(&str, Option<&str>)> {
    let end = value.find(|c| c == ':' || c == ';' || js::is_space(c)).filter(|&end| end > 0)?;
    let name = &value[..end];
    let rest = value[end..].trim_start_matches(js::is_space);
    if let Some(content) = rest.strip_prefix(':') {
        let content = js::trim(content);
        return Some((name, (!content.is_empty()).then_some(content)));
    }
    let after = rest.strip_prefix(';')?;
    js::is_blank(after).then_some((name, Some("")))
}

fn read_part(value: &str, literal: bool, unsupported: &mut Vec<String>) -> Option<FormPart> {
    static OPTIONS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:;\s*(?:type|filename|headers|encoder)=(?:"[^"]*"|[^;]*))+$"#).unwrap());
    static OPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#";\s*(\w+)=(?:"([^"]*)"|([^;]*))"#).unwrap());
    let unquote = |text: &str| match text.strip_prefix('"').and_then(|text| text.strip_suffix('"')) {
        Some(inside) if !inside.contains(['\n', '\r']) => inside.to_owned(),
        _ => text.to_owned(),
    };
    let Some((name, content)) = value.split_once('=').filter(|(name, _)| !name.is_empty()) else {
        unsupported.push(format!("-F {value}"));
        return None;
    };
    let mut part = FormPart { name: name.into(), ..FormPart::default() };
    if literal {
        part.value = content.into();
        return Some(part);
    }
    let (content, options) = content.split_at(OPTIONS.find(content).map_or(content.len(), |found| found.start()));
    for option in OPTION.captures_iter(options) {
        let setting = option.get(2).or(option.get(3)).map_or("", |found| found.as_str());
        match &option[1] {
            "type" => part.mime = Some(setting.into()),
            "filename" => part.file_name = Some(setting.into()),
            key => unsupported.push(format!("-F {name}: {key}={setting}")),
        }
    }
    if let Some(path) = content.strip_prefix('@') {
        part.is_file = true;
        part.value = unquote(path);
    } else if content.starts_with('<') {
        unsupported.push(format!("-F {value} (texto leído de un archivo)"));
        return None;
    } else {
        part.value = unquote(content);
    }
    Some(part)
}

fn has_scheme(url: &str, extra: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c)))
}

fn position(headers: &[(String, String)], name: &str) -> Option<usize> {
    headers.iter().position(|(known, _)| known.eq_ignore_ascii_case(name))
}

pub fn parse_curl(source: &str) -> Result<CurlRequest> {
    static WINDOWS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\^\s*\r?\n|\^""#).unwrap());
    static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][0-9A-Za-z_]*=").unwrap());
    if WINDOWS.is_match(source) {
        return Err(Error::new("El comando está escrito para cmd de Windows (usa «^»). En el navegador, elige «Copiar como cURL (bash)»"));
    }
    let trimmed = source.trim_start_matches(js::is_space);
    let after_prompt = trimmed.strip_prefix(['$', '%']).filter(|rest| rest.starts_with(js::is_space));
    // A pasted prompt goes away, but the positions of the errors stay.
    let without_prompt = after_prompt.map(|rest| format!("{}{rest}", " ".repeat(source.len() - rest.len())));
    let command = split(without_prompt.as_deref().unwrap_or(source))?;
    let start = command.words.iter().take_while(|word| ASSIGNMENT.is_match(word) || *word == "sudo").count();
    let program = command.words.get(start).map(|word| word.rsplit(['/', '\\']).next().unwrap_or(word).to_ascii_lowercase());
    if !matches!(program.as_deref(), Some("curl" | "curl.exe")) {
        return Err(Error::new("El comando debe empezar por «curl»"));
    }
    let spec = FlagSpec { short: &short, takes_value: &takes_value, stop_at_argument: false, short_equals: false };
    let parsed = parse_flags(&command.words[start + 1..], &spec)?;

    let mut unsupported = parsed.unknown;
    let mut notes = command.warnings;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut urls = parsed.rest;
    let mut data: Vec<String> = Vec::new();
    let mut parts: Vec<FormPart> = Vec::new();
    let mut cookies: Vec<String> = Vec::new();
    let mut queries: Vec<String> = Vec::new();
    let mut defaults: Vec<(&str, String)> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    let mut method = None;
    let mut auth = None;
    let mut proxy = None;
    let mut timeout = None;
    let mut json = false;
    let has = |name: &str| parsed.flags.iter().any(|flag| flag.name == name);

    for flag in &parsed.flags {
        let value = flag.value.clone().unwrap_or_default();
        match &*flag.name {
            "request" => method = Some(value),
            "url" => urls.push(value),
            "url-query" => queries.push(match value.strip_prefix('+') {
                Some(value) => value.into(),
                None => url_encode_data(&value, &mut unsupported).unwrap_or_default(),
            }),
            "header" => match read_header(&value) {
                None => unsupported.push(format!("-H {value}")),
                Some((name, None)) => removed.push(name.to_ascii_lowercase()),
                Some((name, Some(content))) => headers.push((name.into(), content.into())),
            },
            name @ ("data" | "data-ascii" | "data-binary" | "json") => {
                json |= name == "json";
                match value.strip_prefix('@') {
                    Some(path) => files.push(path.into()),
                    None => data.push(value),
                }
            }
            "data-raw" => data.push(value),
            "data-urlencode" => data.extend(url_encode_data(&value, &mut unsupported)),
            name @ ("form" | "form-string") => parts.extend(read_part(&value, name == "form-string", &mut unsupported)),
            "user" => {
                let (user, password) = value.split_once(':').unwrap_or_else(|| {
                    notes.push("-u no tiene contraseña: curl la pediría; aquí quedó vacía".into());
                    (&value, "")
                });
                auth = Some(Auth { user: user.into(), password: password.into() });
            }
            "oauth2-bearer" => defaults.push(("Authorization", format!("Bearer {value}"))),
            "user-agent" if !value.is_empty() => defaults.push(("User-Agent", value)),
            "referer" => defaults.push(("Referer", value.strip_suffix(";auto").unwrap_or(&value).into())),
            "range" => defaults.push(("Range", format!("bytes={value}"))),
            "cookie" if value.contains('=') => cookies.push(value),
            "cookie" => unsupported.push(format!("-b {value} (archivo de cookies)")),
            "proxy" => proxy = Some(if has_scheme(&value, "") { value } else { format!("http://{value}") }),
            "max-time" => {
                let is_number = value.split('.').count() <= 2 && value.split('.').all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
                timeout = if is_number { value.parse().ok() } else { None };
            }
            name if is_in(OTHER_VALUES, name) => unsupported.push(format!("--{name} {value}")),
            _ => {}
        }
    }
    let set_default = |headers: &mut Vec<(String, String)>, name: &str, value: &str| {
        if position(headers, name).is_none() && !removed.contains(&name.to_ascii_lowercase()) {
            headers.push((name.into(), value.into()));
        }
    };
    if !cookies.is_empty() {
        defaults.push(("Cookie", cookies.join("; ")));
    }
    for (name, value) in &defaults {
        set_default(&mut headers, name, value);
    }

    if urls.len() > 1 {
        notes.push(format!("Hay {} URL: solo se usó la primera", urls.len()));
    }
    let Some(mut url) = urls.into_iter().next() else { return Err(Error::new("Falta la URL")) };
    if !has_scheme(&url, "+.-") || !url.starts_with(|c: char| c.is_ascii_alphabetic()) {
        url.insert_str(0, "http://");
    }

    let is_get = has("get");
    if let Some(file) = files.last()
        && (!data.is_empty() || files.len() > 1 || is_get)
    {
        unsupported.push(format!("-d @{file} (junto con otros datos)"));
    }
    let mut body = None;
    if !parts.is_empty() {
        body = Some(Body::Form(parts));
        if !data.is_empty() || !files.is_empty() {
            unsupported.push("-d junto con -F".into());
        }
        if let Some(at) = position(&headers, "content-type").filter(|&at| headers[at].1.to_ascii_lowercase().contains("multipart")) {
            headers.remove(at);
            notes.push("Se quitó Content-Type: el separador del formulario lo pone cada biblioteca".into());
        }
    } else if !data.is_empty() {
        let text = data.join(if json { "" } else { "&" });
        if is_get {
            queries.push(text);
        } else {
            body = Some(Body::Text(text));
        }
    } else if let Some(file) = files.pop().filter(|_| !is_get) {
        body = Some(Body::File(file));
    }
    if !queries.is_empty() {
        let at = url.find('#').unwrap_or(url.len());
        let separator = if url[..at].contains('?') { '&' } else { '?' };
        url.insert_str(at, &format!("{separator}{}", queries.join("&")));
    }
    if json {
        set_default(&mut headers, "Content-Type", "application/json");
        set_default(&mut headers, "Accept", "application/json");
    } else if matches!(body, Some(Body::Text(_) | Body::File(_))) {
        set_default(&mut headers, "Content-Type", "application/x-www-form-urlencoded");
    }
    if position(&headers, "authorization").is_some() {
        auth = None;
    }
    // Browsers copy these, but each library has to set its own.
    for (name, reason) in [("accept-encoding", "cada biblioteca pide la compresión que sabe leer"), ("content-length", "se calcula al enviar")] {
        if let Some(at) = position(&headers, name) {
            notes.push(format!("Se quitó {}: {reason}", headers.remove(at).0));
        }
    }
    let default_method = if has("head") {
        "HEAD"
    } else if body.is_some() {
        "POST"
    } else {
        "GET"
    };
    Ok(CurlRequest {
        method: method.unwrap_or_else(|| default_method.into()),
        url,
        headers,
        body,
        auth,
        insecure: has("insecure"),
        proxy,
        timeout,
        unsupported,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(request: &CurlRequest) -> Vec<(&str, &str)> {
        request.headers.iter().map(|(name, value)| (&**name, &**value)).collect()
    }

    fn text(text: &str) -> Option<Body> {
        Some(Body::Text(text.into()))
    }

    #[test]
    fn reads_what_a_browser_copies() {
        let source = r#"curl 'https://a.com/api?x=1' \
  -X 'PUT' \
  -H 'accept: */*' \
  -H 'accept-encoding: gzip, br' \
  -H 'content-type: application/json' \
  -b 'a=1; b=2' \
  --data-raw $'{"t":"it\'s \u00f1"}' \
  --compressed"#;
        let request = parse_curl(source).unwrap();
        assert_eq!((&*request.method, &*request.url), ("PUT", "https://a.com/api?x=1"));
        assert_eq!(pairs(&request), [("accept", "*/*"), ("content-type", "application/json"), ("Cookie", "a=1; b=2")]);
        assert_eq!(request.body, text(r#"{"t":"it's ñ"}"#));
        assert!(request.unsupported.is_empty());
        assert!(request.notes.len() == 1 && request.notes[0].contains("accept-encoding"));
    }

    #[test]
    fn joins_the_data_variants() {
        let request = parse_curl("curl a.com -d a=1 --data-urlencode 'b=ñ &(!)' --data-urlencode '=x y' -d ''").unwrap();
        assert_eq!((&*request.method, &*request.url), ("POST", "http://a.com"));
        assert_eq!(pairs(&request), [("Content-Type", "application/x-www-form-urlencoded")]);
        assert_eq!(request.body, text("a=1&b=%C3%B1+%26%28%21%29&x+y&"));
        let request = parse_curl("curl -G 'a.com/?z=0#f' -d a=1 -d b=2").unwrap();
        assert_eq!((&*request.method, &*request.url, request.body), ("GET", "http://a.com/?z=0&a=1&b=2#f", None));
        assert_eq!(pairs(&parse_curl("curl a.com --json '{}'").unwrap()), [("Content-Type", "application/json"), ("Accept", "application/json")]);
        assert_eq!(parse_curl("curl a.com --data-raw @x").unwrap().body, text("@x"));
        assert_eq!(parse_curl("curl a.com -d @x.json").unwrap().body, Some(Body::File("x.json".into())));
    }

    #[test]
    fn reads_forms() {
        let source = r#"curl a.com -F 'a=1;type=text/plain' -F 'f=@dir/x.png;type=image/png;filename="y.png"' --form-string 'c=@no;type=x' -H 'Content-Type: multipart/form-data'"#;
        let request = parse_curl(source).unwrap();
        assert_eq!((&*request.method, request.headers.len()), ("POST", 0));
        let part = |name: &str, value: &str, mime: Option<&str>, file_name: Option<&str>| FormPart {
            name: name.into(),
            value: value.into(),
            is_file: file_name.is_some(),
            file_name: file_name.map(Into::into),
            mime: mime.map(Into::into),
        };
        let parts = vec![part("a", "1", Some("text/plain"), None), part("f", "dir/x.png", Some("image/png"), Some("y.png")), part("c", "@no;type=x", None, None)];
        assert_eq!(request.body, Some(Body::Form(parts)));
    }

    #[test]
    fn reads_method_auth_and_options() {
        let request = parse_curl("curl -sSkLu ana:s3:creto -I -m 2.5 -x proxy:3128 a.com").unwrap();
        assert_eq!(request.method, "HEAD");
        assert_eq!(request.auth, Some(Auth { user: "ana".into(), password: "s3:creto".into() }));
        assert_eq!((request.insecure, request.timeout, request.proxy.as_deref()), (true, Some(2.5), Some("http://proxy:3128")));
        assert!(request.unsupported.is_empty());
        assert_eq!(parse_curl("curl -u a:b -H 'Authorization: Bearer x' a.com").unwrap().auth, None);
        assert_eq!(pairs(&parse_curl("curl -H 'Accept:' -H 'X-Empty;' -A ua a.com").unwrap()), [("X-Empty", ""), ("User-Agent", "ua")]);
    }

    #[test]
    fn lists_what_is_not_converted_without_taking_its_value_for_the_url() {
        let request = parse_curl("curl --cacert ca.pem -E cert.pem --nuevo -b cookies.txt --retry 3 https://a.com -o out.txt").unwrap();
        assert_eq!(request.url, "https://a.com");
        assert_eq!(request.unsupported, ["--nuevo", "--cacert ca.pem", "--cert cert.pem", "-b cookies.txt (archivo de cookies)", "--retry 3"]);
    }

    #[test]
    fn rejects_other_commands() {
        for (source, message) in [
            ("wget a.com", "«curl»"),
            ("curl -s", "Falta la URL"),
            ("curl a.com -H", "le falta su valor"),
            ("curl \"a.com\" ^\n -H \"a: b\"", "bash"),
            ("curl 'a.com", "sin cerrar"),
        ] {
            assert!(parse_curl(source).unwrap_err().message.contains(message), "{source}");
        }
    }
}
