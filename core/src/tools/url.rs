use std::sync::LazyLock;

use regex::Regex;

use crate::encoding::percent_decode;
use crate::ui::{Cell, Row, Ui};
use crate::{Error, Result, js};

/// "component" escapes every reserved character; "uri" keeps the ones that structure a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Component,
    Uri,
}

const RESERVED: &[u8] = b";/?:@&=+$,#";

pub fn encode(text: &str, mode: Mode) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        let plain = byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) || (mode == Mode::Uri && RESERVED.contains(&byte));
        if plain {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn decode(text: &str, mode: Mode) -> Result<String> {
    let bytes = text.as_bytes();
    let escape = |at: usize| Some(((bytes.get(at + 1).copied()? as char).to_digit(16)? * 16 + (bytes.get(at + 2).copied()? as char).to_digit(16)?) as u8);
    let incomplete = |at: usize| Error::new(format!("Secuencia % incompleta en la posición {}", text[..at].chars().count() + 1));
    if mode == Mode::Uri {
        // Reserved characters stay escaped.
        let mut kept = String::with_capacity(text.len());
        for (at, c) in text.char_indices() {
            kept.push(c);
            if c == '%' && RESERVED.contains(&escape(at).ok_or_else(|| incomplete(at))?) {
                kept.push_str("25");
            }
        }
        return percent_decode(&kept).ok_or_else(not_utf8);
    }
    if let Some((at, _)) = text.match_indices('%').find(|&(at, _)| escape(at).is_none()) {
        return Err(incomplete(at));
    }
    percent_decode(text).ok_or_else(not_utf8)
}

fn not_utf8() -> Error {
    Error::new("Las secuencias % no forman texto UTF-8 válido")
}

#[derive(Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub protocol: String,
    pub username: String,
    pub password: String,
    pub host: String,
    pub port: String,
    /// The port is implied by the protocol.
    pub default_port: bool,
    pub path: String,
    pub hash: String,
    pub params: Vec<(String, String)>,
    /// The input had no scheme and https:// was assumed.
    pub assumed_scheme: bool,
}

/// "example.com/x" or "localhost:3000", as opposed to "mailto:x".
fn lacks_scheme(text: &str) -> bool {
    static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").unwrap());
    static HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:\[[0-9a-f:.]+\]|[^\s/:?#]+)(?::[0-9]+)?(?:[/?#]|$)").unwrap());
    !SCHEME.is_match(text) && HOST.is_match(text)
}

pub fn parse(input: &str) -> Result<ParsedUrl> {
    let source = js::trim(input);
    let assumed_scheme = lacks_scheme(source);
    let text = if assumed_scheme { format!("https://{source}") } else { source.to_owned() };
    let url = url::Url::parse(&text).map_err(|_| Error::new("No es una URL válida"))?;
    let lenient = |text: &str| percent_decode(text).unwrap_or_else(|| text.to_owned());
    let implied = match url.scheme() {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        "ftp" => "21",
        _ => "",
    };
    Ok(ParsedUrl {
        protocol: url.scheme().to_owned(),
        username: lenient(url.username()),
        password: lenient(url.password().unwrap_or_default()),
        host: url.host_str().unwrap_or_default().to_owned(),
        port: url.port().map_or(implied.to_owned(), |port| port.to_string()),
        default_port: url.port().is_none() && !implied.is_empty(),
        path: url.path().to_owned(),
        hash: url.fragment().filter(|hash| !hash.is_empty()).map(|hash| format!("#{hash}")).unwrap_or_default(),
        params: url.query_pairs().into_owned().collect(),
        assumed_scheme,
    })
}

pub fn show(ui: &mut Ui) {
    let (action, mode) = ui.flow(|ui| {
        let action = ui.segmented("action", "Acción", &["Codificar", "Decodificar", "Analizar"]);
        let uri = action != 2 && ui.segmented("mode", "Alcance", &["Componente", "URI completa"]) == 1;
        (action, if uri { Mode::Uri } else { Mode::Component })
    });
    let source = ui.text("source");
    if action == 2 {
        return show_parts(ui, &source);
    }
    let result = if action == 1 { decode(&source, mode) } else { Ok(encode(&source, mode)) };
    if let Err(error) = &result {
        ui.error(error, "");
    }
    ui.split(|ui| {
        ui.panel("source", "Entrada").invalid(result.is_err());
        ui.output("Resultado", result.unwrap_or_default());
    });
}

fn show_parts(ui: &mut Ui, source: &str) {
    let parsed = (!js::is_blank(source)).then(|| parse(source));
    ui.panel("source", "URL").lines(3).invalid(matches!(parsed, Some(Err(_)))).placeholder("https://ejemplo.com:8080/ruta?a=1#seccion");
    let url = match parsed {
        None => return,
        Some(Err(error)) => {
            ui.error(&error, "");
            return;
        }
        Some(Ok(url)) => url,
    };
    let rows = [
        ("Protocolo", url.protocol, if url.assumed_scheme { "(supuesto)" } else { "" }),
        ("Usuario", url.username, ""),
        ("Contraseña", url.password, ""),
        ("Host", url.host, ""),
        ("Puerto", url.port, if url.default_port { "(por defecto)" } else { "" }),
        ("Ruta", url.path, ""),
        ("Hash", url.hash, ""),
    ];
    let rows = rows.into_iter().filter(|(_, value, _)| !value.is_empty());
    let rows = rows.map(|(name, value, note)| Row::from(vec![Cell::bold(name), Cell::mono(value.clone()).note(note), Cell::copy(value)]));
    ui.table("parts", &[], &[100.0, 1.0, 0.0], rows.collect());
    ui.heading(&format!("Parámetros ({})", url.params.len()));
    if url.params.is_empty() {
        return ui.note("La URL no tiene parámetros.");
    }
    let rows = url.params.into_iter().map(|(key, value)| Row::from(vec![Cell::mono(key), Cell::mono(value.clone()), Cell::copy(value)]));
    ui.table("params", &["Clave", "Valor", ""], &[1.0, 2.0, 0.0], rows.collect());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    #[test]
    fn differs_between_component_and_full_uri() {
        let url = "https://a.com/ñ b?x=1&y=á#z";
        assert_eq!(encode(url, Mode::Component), "https%3A%2F%2Fa.com%2F%C3%B1%20b%3Fx%3D1%26y%3D%C3%A1%23z");
        assert_eq!(encode(url, Mode::Uri), "https://a.com/%C3%B1%20b?x=1&y=%C3%A1#z");
        for mode in [Mode::Component, Mode::Uri] {
            assert_eq!(decode(&encode(url, mode), mode).unwrap(), url);
        }
    }

    #[test]
    fn keeps_reserved_escapes_in_uri_mode() {
        assert_eq!(decode("a%2Fb%20c", Mode::Uri).unwrap(), "a%2Fb c");
        assert_eq!(decode("a%2Fb%20c", Mode::Component).unwrap(), "a/b c");
    }

    #[test]
    fn explains_invalid_sequences() {
        let error = |text| decode(text, Mode::Component).unwrap_err().message;
        assert!(error("ok%2").contains("posición 3"));
        assert!(error("100% real").contains("posición 4"));
        assert!(error("%FF").contains("UTF-8"));
    }

    #[test]
    fn splits_every_part() {
        let url = parse("https://user:p%40ss@example.com:8443/a/b?q=ma%C3%B1ana+x&q=2&empty=#sec").unwrap();
        let params = [("q", "mañana x"), ("q", "2"), ("empty", "")].map(|(key, value)| (key.to_owned(), value.to_owned()));
        let expected = ParsedUrl {
            protocol: "https".into(),
            username: "user".into(),
            password: "p@ss".into(),
            host: "example.com".into(),
            port: "8443".into(),
            default_port: false,
            path: "/a/b".into(),
            hash: "#sec".into(),
            params: params.into(),
            assumed_scheme: false,
        };
        assert_eq!(url, expected);
    }

    #[test]
    fn reports_the_implied_port_and_scheme() {
        let port = |text| {
            let url = parse(text).unwrap();
            (url.port, url.default_port)
        };
        assert_eq!(port("http://a.com"), ("80".into(), true));
        assert_eq!(port("redis://a.com"), (String::new(), false));
        let local = parse("localhost:3000/x?y=1").unwrap();
        assert_eq!((&*local.host, &*local.port, &*local.path, local.assumed_scheme), ("localhost", "3000", "/x", true));
        assert!(parse("example.com").unwrap().assumed_scheme);
        let mail = parse("mailto:a@b.com").unwrap();
        assert_eq!((&*mail.protocol, &*mail.path, mail.assumed_scheme), ("mailto", "a@b.com", false));
        let six = parse("http://[::1]:8080/").unwrap();
        assert_eq!((&*six.host, &*six.port), ("[::1]", "8080"));
    }

    #[test]
    fn rejects_what_is_not_a_url() {
        for input in ["", "http://", "https://a b.com", "http://a.com:99999", "no es url"] {
            assert_eq!(parse(input).unwrap_err().message, "No es una URL válida", "{input}");
        }
    }

    #[test]
    fn shows_the_parts() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "a b");
        assert_eq!(tool.output("Resultado"), "a%20b");
        tool.choose("action", 2).type_in("source", "example.com/x?a=1");
        assert_eq!(tool.view.find("parts").unwrap().rows.len(), 4);
        assert_eq!(tool.view.find("params").unwrap().rows.len(), 1);
    }
}
