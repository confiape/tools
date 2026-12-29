//! One HTTP request, with limits on what the server can make this program keep.

use std::io::{ErrorKind, Read, Write};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use ureq::tls::TlsConfig;
use ureq::unversioned::transport::DefaultConnector;
use ureq::{Agent, ResponseExt, Timeout};
use url::{Host, Url};

use super::{Stop, address};
use crate::error::{Error, Result};

/// What is kept of the body of a response. The rest is not downloaded.
pub const LIMIT: usize = 10 * 1024 * 1024;
const REDIRECTS: u32 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: Url,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
    pub follow: bool,
    /// Does not check who the server is.
    pub insecure: bool,
}

impl Request {
    pub fn get(url: &str) -> Self {
        Self { method: "GET".into(), url: Url::parse(url).expect("a valid address"), headers: Vec::new(), body: None, timeout: Duration::from_secs(10), follow: false, insecure: false }
    }
}

/// Why the body is not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    Limit,
    Time,
    Broken,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub version: &'static str,
    /// The last one, after the redirects.
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Already decompressed.
    pub body: Vec<u8>,
    pub cut: Option<Cut>,
    /// Until the headers came.
    pub first: Duration,
    pub total: Duration,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// Address as people type it: without "https://" or, for this device and the
/// local network, without "http://".
pub fn parse_url(text: &str) -> Result<Url> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::new("Escribe una dirección"));
    }
    let wrong = || Error::new(format!("«{text}» no es una dirección web válida"));
    let parsed = if text.contains("://") {
        Url::parse(text).map_err(|_| wrong())?
    } else {
        let url = Url::parse(&format!("http://{text}")).map_err(|_| wrong())?;
        let is_near = match url.host() {
            Some(Host::Domain(name)) => name == "localhost" || !name.contains('.') || name.ends_with(".local"),
            Some(Host::Ipv4(ip)) => address::is_local(IpAddr::V4(ip)),
            Some(Host::Ipv6(ip)) => address::is_local(IpAddr::V6(ip)),
            None => false,
        };
        if is_near { url } else { Url::parse(&format!("https://{text}")).map_err(|_| wrong())? }
    };
    match parsed.scheme() {
        "http" | "https" if parsed.host().is_some() => Ok(parsed),
        "http" | "https" => Err(wrong()),
        other => Err(Error::new(format!("Solo se admiten http y https, no «{other}»"))),
    }
}

/// "Name: value" in each line.
pub fn parse_headers(text: &str) -> Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let at = start;
        start += line.len() + 1;
        if line.trim().is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':').ok_or_else(|| Error::at(format!("A la cabecera «{}» le falta «:»", line.trim()), text, at))?;
        let (name, value) = (name.trim(), value.trim());
        let is_token = !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte));
        if !is_token {
            return Err(Error::at(format!("«{name}» no es un nombre de cabecera válido"), text, at));
        }
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Error::at(format!("El valor de «{name}» tiene caracteres de control"), text, at));
        }
        headers.push((name.to_owned(), value.to_owned()));
    }
    Ok(headers)
}

fn agent(request: &Request) -> Agent {
    let config = Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(if request.follow { REDIRECTS } else { 0 })
        .max_redirects_will_error(request.follow)
        .save_redirect_history(true)
        .allow_non_standard_methods(true)
        .timeout_global(Some(request.timeout))
        .user_agent("Tools")
        .max_idle_connections(0)
        .tls_config(TlsConfig::builder().disable_verification(request.insecure).build())
        .build();
    Agent::with_parts(config, DefaultConnector::default(), ureq::unversioned::resolver::DefaultResolver::default())
}

/// Sends the request and reads up to `limit` bytes of the body. `progress`
/// gets how many have come. When it is stopped, the connection closes at once.
pub fn send(request: &Request, limit: usize, stop: &Stop, progress: &dyn Fn(usize)) -> Result<Response> {
    let mut body = Vec::new();
    let response = receive(request, stop, &mut |data| {
        let room = limit - body.len();
        body.extend_from_slice(&data[..data.len().min(room)]);
        if data.len() > room {
            return false;
        }
        progress(body.len());
        true
    })?;
    Ok(Response { body, ..response })
}

/// Sends the request and gives the body to `take` as it comes, until it says that it is enough.
/// The response has no body: nothing is kept.
pub fn receive(request: &Request, stop: &Stop, take: &mut dyn FnMut(&[u8]) -> bool) -> Result<Response> {
    let mut url = request.url.clone();
    url.set_fragment(None);
    let mut builder = ureq::http::Request::builder().method(request.method.as_str()).uri(url.as_str());
    // Those of the user, and not those that the address has inside.
    if !url.username().is_empty() && !request.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("authorization")) {
        let decode = |text: &str| crate::encoding::percent_decode(text).unwrap_or_else(|| text.to_owned());
        let pair = format!("{}:{}", decode(url.username()), decode(url.password().unwrap_or_default()));
        builder = builder.header("Authorization", format!("Basic {}", crate::encoding::to_base64(pair.as_bytes())));
    }
    let _ = url.set_username("").and_then(|()| url.set_password(None));
    builder = builder.uri(url.as_str());
    for (name, value) in &request.headers {
        // Letters outside ASCII go as UTF-8, which is what servers expect today.
        let value = ureq::http::HeaderValue::from_bytes(value.as_bytes()).map_err(|_| Error::new(format!("El valor de «{name}» no es válido")))?;
        builder = builder.header(name.as_str(), value);
    }
    let agent = agent(request);
    let closer = agent.clone();
    stop.on_set(move || closer.shutdown());

    let start = Instant::now();
    let invalid = |error: ureq::http::Error| Error::new(format!("La petición no es válida: {error}"));
    let sent = match &request.body {
        Some(body) => agent.run(builder.body(body.as_slice()).map_err(invalid)?),
        None => agent.run(builder.body(()).map_err(invalid)?),
    };
    let mut response = sent.map_err(|error| if stop.is_set() { Error::new("Cancelado") } else { explain(&error, request) })?;
    let first = start.elapsed();

    let mut cut = None;
    let mut buffer = vec![0; 64 * 1024];
    let last_url = response.get_uri().to_string();
    let mut reader = response.body_mut().as_reader();
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if !take(&buffer[..count]) {
                    cut = Some(Cut::Limit);
                    break;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) if stop.is_set() => break,
            Err(error) => {
                cut = Some(if is_timeout(&error) { Cut::Time } else { Cut::Broken });
                break;
            }
        }
    }
    drop(reader);
    if stop.is_set() {
        return Err(Error::new("Cancelado"));
    }
    let headers = response.headers().iter().map(|(name, value)| (name.to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned())).collect();
    let version = match response.version() {
        ureq::http::Version::HTTP_10 => "HTTP/1.0",
        _ => "HTTP/1.1",
    };
    Ok(Response { status: response.status().as_u16(), version, url: last_url, headers, body: Vec::new(), cut, first, total: start.elapsed() })
}

/// Writes the bytes of a file of the web from `from` up to before `to`. `progress` gets how many were written.
/// Gives the status when the server does not send them. What was written stays, also with an error.
pub fn fetch(url: &str, from: u64, to: u64, out: &mut dyn Write, stop: &Stop, progress: &dyn Fn(u64)) -> Result<Option<u16>> {
    let request = Request { follow: true, timeout: Duration::from_secs(120), ..Request::get(url) };
    let agent = agent(&request);
    let closer = agent.clone();
    stop.on_set(move || closer.shutdown());
    let failed = |error: &ureq::Error| if stop.is_set() { Error::new("Cancelado") } else { explain(error, &request) };
    let mut response = agent.get(url).header("Range", format!("bytes={from}-{}", to.saturating_sub(1))).call().map_err(|error| failed(&error))?;
    let status = response.status().as_u16();
    // Without the range, it sends everything from the start.
    if status != 206 && !(status == 200 && from == 0) {
        return Ok(Some(status));
    }
    let mut reader = response.body_mut().as_reader().take(to - from);
    let mut buffer = vec![0; 128 * 1024];
    let mut done = 0;
    while done < to - from {
        let count = match reader.read(&mut buffer) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) if stop.is_set() => return Err(Error::new("Cancelado")),
            Ok(0) | Err(_) => return Err(Error::new("La descarga se cortó")),
            Ok(count) => count,
        };
        out.write_all(&buffer[..count]).map_err(|error| Error::new(format!("No se pudo guardar: {}", crate::files::disk::explain(&error))))?;
        done += count as u64;
        progress(done);
    }
    Ok(None)
}

fn is_timeout(error: &std::io::Error) -> bool {
    error.kind() == ErrorKind::TimedOut || error.get_ref().and_then(|inner| inner.downcast_ref::<ureq::Error>()).is_some_and(|inner| matches!(inner, ureq::Error::Timeout(_)))
}

fn explain(error: &ureq::Error, request: &Request) -> Error {
    let host = request.url.host_str().unwrap_or_default();
    let message = match error {
        ureq::Error::Timeout(Timeout::Resolve) => format!("No se pudo buscar «{host}»: el servidor DNS no responde"),
        ureq::Error::Timeout(Timeout::Connect) => format!("«{host}» no responde. Puede estar apagado, o un firewall lo impide"),
        ureq::Error::Timeout(_) => format!("El servidor no respondió en {} segundos", request.timeout.as_secs()),
        ureq::Error::HostNotFound => format!("No se encontró «{host}». Revisa el nombre y la conexión"),
        ureq::Error::TooManyRedirects => format!("Más de {REDIRECTS} redirecciones: el servidor puede estar en un bucle"),
        ureq::Error::RedirectFailed => "El servidor pidió repetir el envío en otra dirección. Desactiva «Seguir redirecciones» para ver cuál".into(),
        ureq::Error::LargeResponseHeader(..) => "Las cabeceras de la respuesta son demasiado grandes".into(),
        ureq::Error::Rustls(error) => explain_tls(error),
        ureq::Error::Tls(detail) => format!("Falló la conexión segura: {detail}"),
        ureq::Error::Protocol(detail) => format!("El servidor no respondió como HTTP: {detail}"),
        ureq::Error::Io(error) => {
            if let Some(tls) = error.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
                explain_tls(tls)
            } else if error.to_string().starts_with("failed to lookup") || (cfg!(windows) && matches!(error.raw_os_error(), Some(11001..=11004))) {
                // The search of names of the system has no kind of its own.
                format!("No se encontró «{host}». Revisa el nombre y la conexión")
            } else {
                address::explain(error)
            }
        }
        other => format!("No se pudo hacer la petición: {other}"),
    };
    Error::new(message)
}

fn explain_tls(error: &rustls::Error) -> String {
    use rustls::CertificateError::*;
    match error {
        rustls::Error::InvalidCertificate(reason) => {
            let reason = match reason {
                Expired | ExpiredContext { .. } => "ha caducado",
                NotValidYet | NotValidYetContext { .. } => "todavía no es válido. Revisa la fecha de este equipo",
                NotValidForName | NotValidForNameContext { .. } => "es de otro nombre",
                UnknownIssuer => "no es de una entidad conocida, como los que uno mismo crea",
                Revoked => "fue revocado",
                _ => "no es válido",
            };
            format!("El certificado del servidor {reason}")
        }
        rustls::Error::InvalidMessage(_) => "El servidor no habla HTTPS en ese puerto. Prueba con http://".into(),
        rustls::Error::AlertReceived(alert) => format!("El servidor rechazó la conexión segura ({alert:?})"),
        rustls::Error::PeerIncompatible(_) => "El servidor solo admite versiones antiguas e inseguras de TLS".into(),
        other => format!("Falló la conexión segura: {other}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    /// Server that gives each request, with its body, to `answer`. Returns its address.
    pub fn serve(answer: impl Fn(String, &mut TcpStream) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut text, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    text.push_str(&line);
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                text.push_str(&String::from_utf8_lossy(&body));
                answer(text, &mut stream);
            }
        });
        address
    }

    fn go(request: &Request) -> Result<Response> {
        send(request, LIMIT, &Stop::default(), &|_| {})
    }

    #[test]
    fn sends_what_the_user_wrote_and_reads_the_answer() {
        let base = serve(|request, stream| {
            write!(stream, "HTTP/1.1 201 Created\r\nX-Uno: a\r\nX-Uno: b\r\nContent-Length: {}\r\n\r\n{request}", request.len()).unwrap();
        });
        let request = Request {
            method: "PATCH".into(),
            headers: parse_headers("X-Prueba: año\nHost: otro.test\n\n").unwrap(),
            body: Some(b"{\"a\":1}".to_vec()),
            ..Request::get(&format!("{base}/ruta?x=1#parte"))
        };
        let response = go(&request).unwrap();
        let echo = String::from_utf8(response.body.clone()).unwrap();
        assert_eq!((response.status, response.header("x-uno"), response.cut), (201, Some("a"), None));
        assert_eq!(response.headers.iter().filter(|(name, _)| name == "x-uno").count(), 2);
        assert!(echo.starts_with("PATCH /ruta?x=1 HTTP/1.1\r\n") && echo.ends_with("{\"a\":1}"), "{echo}");
        assert!(echo.contains("x-prueba: año") && echo.contains("host: otro.test") && echo.to_lowercase().contains("user-agent: tools\r\n"), "{echo}");
        // A body in a method that does not usually have one, and an odd method.
        for method in ["GET", "DELETE", "PURGE"] {
            let response = go(&Request { method: method.into(), ..request.clone() }).unwrap();
            let echo = String::from_utf8(response.body).unwrap();
            assert!(echo.starts_with(method) && echo.ends_with("{\"a\":1}"), "{echo}");
        }
    }

    #[test]
    fn takes_the_password_out_of_the_address() {
        let base = serve(|request, stream| {
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{request}").unwrap();
        });
        let response = go(&Request::get(&base.replace("//", "//ana:s%C3%AD@"))).unwrap();
        assert!(String::from_utf8(response.body).unwrap().contains("authorization: Basic YW5hOnPDrQ=="));
        assert!(!response.url.contains("ana"));
    }

    #[test]
    fn follows_redirects_only_if_asked() {
        let base = serve(|request, stream| {
            let target = if request.contains(" /fin ") { None } else if request.contains(" /bucle ") { Some("/bucle") } else { Some("/fin") };
            match target {
                Some(target) => write!(stream, "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap(),
                None => write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").unwrap(),
            }
        });
        let request = Request::get(&base);
        let response = go(&request).unwrap();
        assert_eq!((response.status, response.header("location")), (302, Some("/fin")));
        let response = go(&Request { follow: true, ..request }).unwrap();
        assert_eq!((response.status, &*response.url, &*response.body), (200, &*format!("{base}/fin"), &b"ok"[..]));
        let error = go(&Request { follow: true, ..Request::get(&format!("{base}/bucle")) }).unwrap_err();
        assert!(error.message.contains("bucle"), "{}", error.message);
    }

    #[test]
    fn stops_endless_and_huge_responses() {
        // Never ends, and says nothing about its size.
        let base = serve(|_, stream| {
            let _ = write!(stream, "HTTP/1.1 200 OK\r\n\r\n");
            while stream.write_all(&[b'x'; 65536]).is_ok() {}
        });
        let response = send(&Request::get(&base), 1_000_000, &Stop::default(), &|_| {}).unwrap();
        assert_eq!((response.body.len(), response.cut), (1_000_000, Some(Cut::Limit)));

        // Tiny when compressed.
        let base = serve(|_, stream| {
            let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            packed.write_all(&vec![0; 50_000_000]).unwrap();
            let packed = packed.finish().unwrap();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", packed.len());
            let _ = stream.write_all(&packed);
        });
        let response = send(&Request::get(&base), 1_000_000, &Stop::default(), &|_| {}).unwrap();
        assert_eq!((response.body.len(), response.cut), (1_000_000, Some(Cut::Limit)));

        // Headers without end.
        let base = serve(|_, stream| {
            let _ = write!(stream, "HTTP/1.1 200 OK\r\n");
            while write!(stream, "X-A: {}\r\n", "a".repeat(1000)).is_ok() {}
        });
        assert!(go(&Request::get(&base)).unwrap_err().message.contains("cabeceras"));
    }

    #[test]
    fn keeps_what_came_before_the_time_or_the_connection_ended() {
        let base = serve(|_, stream| {
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc").unwrap();
            std::thread::sleep(Duration::from_millis(1500));
        });
        let response = go(&Request { timeout: Duration::from_millis(400), ..Request::get(&base) }).unwrap();
        assert_eq!((&*response.body, response.cut), (&b"abc"[..], Some(Cut::Time)));
        let base = serve(|_, stream| write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc").unwrap());
        let response = go(&Request::get(&base)).unwrap();
        assert_eq!((&*response.body, response.cut), (&b"abc"[..], Some(Cut::Broken)));
    }

    #[test]
    fn stops_at_once() {
        let base = serve(|_, _| std::thread::sleep(Duration::from_secs(20)));
        let stop = Stop::default();
        let other = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            other.set();
        });
        let start = Instant::now();
        assert_eq!(send(&Request::get(&base), LIMIT, &stop, &|_| {}).unwrap_err().message, "Cancelado");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn explains_failures() {
        let message = |url: &str| go(&Request { timeout: Duration::from_millis(700), ..Request::get(url) }).unwrap_err().message;
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(message(&format!("http://127.0.0.1:{free}")).contains("cerrado"));
        let unknown = go(&Request::get("http://no-existe.invalid/")).unwrap_err().message;
        assert!(unknown.contains("No se encontró"), "{unknown}");
        let silent = serve(|_, _| std::thread::sleep(Duration::from_secs(5)));
        assert!(message(&silent).contains("no respondió"));
        let odd = serve(|_, stream| write!(stream, "SSH-2.0-OpenSSH\r\n\r\n").unwrap());
        assert!(message(&odd).contains("HTTP"), "{}", message(&odd));
        let plain = serve(|_, stream| write!(stream, "HTTP/1.1 400 Bad\r\n\r\n").unwrap());
        let tls = message(&plain.replace("http:", "https:"));
        assert!(tls.contains("https") || tls.contains("HTTPS") || tls.contains("conexión"), "{tls}");
    }

    #[test]
    fn completes_the_address() {
        for (text, url) in [
            ("example.com/a b", "https://example.com/a%20b"),
            ("localhost:3000", "http://localhost:3000/"),
            ("192.168.1.1", "http://192.168.1.1/"),
            ("8.8.8.8", "https://8.8.8.8/"),
            ("nas.local", "http://nas.local/"),
            ("HTTP://Ñandú.pe", "http://xn--and-6ma2c.pe/"),
        ] {
            assert_eq!(parse_url(text).unwrap().as_str(), url, "{text}");
        }
        for text in ["", "ftp://a.com", "file:///etc/passwd", "http://", "a b"] {
            assert!(parse_url(text).is_err(), "{text}");
        }
    }

    #[test]
    fn reads_headers() {
        assert_eq!(parse_headers("A: 1\r\n\n b :x: y ").unwrap(), [("A".into(), "1".into()), ("b".into(), "x: y".into())]);
        assert_eq!(parse_headers("A: 1\nsin").unwrap_err().offset, Some(5));
        assert!(parse_headers("a b: 1").is_err() && parse_headers("a: 1\rX: 2").is_err());
    }
}
