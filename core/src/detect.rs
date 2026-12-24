//! Guesses what a text or some files are, and which tools take them. For what
//! other applications share and for the clipboard, so it reads untrusted
//! content: it never fails, and only looks at the first [`LIMIT`] bytes.
//! Its parsers are recursive: call it from a thread with a big stack.

use std::sync::LazyLock;

use regex::Regex;
use url::Url;

use crate::encoding::{from_base64, printable_text};
use crate::files::names;
use crate::tools::csv_json::{detect_delimiter, parse_csv};
use crate::tools::data_convert::{self, Format};
use crate::tools::file_panel::{IMAGES, IMAGES_AND_SVG};
use crate::tools::media_files::{AUDIO, CUTTABLE, VIDEO};
use crate::tools::{cidr, curl_code, docker_compose, markup_format, video_download, yaml_validate};
use crate::ui::{Event, Picked};
use crate::{Error, Result, js, json, registry, xml};

/// Bytes of a text that are looked at. The rest is taken for more of the same.
pub const LIMIT: usize = 64 * 1024;
/// A list to choose from has to be short.
const MAX_FITS: usize = 5;

/// A tool that takes the content, and how to give it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub tool: &'static str,
    /// The content, such as "un JSON".
    pub what: &'static str,
    /// Options to choose before.
    presets: &'static [(&'static str, usize)],
    /// Control that takes the content.
    target: &'static str,
    /// The part of the text that goes to the tool, when it is not all.
    part: Option<String>,
    /// It takes the files and not their text.
    pub takes_files: bool,
}

/// What to give to a tool.
#[derive(Debug, Clone)]
pub enum Content {
    Text(String),
    Files(Vec<Picked>),
}

impl Fit {
    fn text(tool: &'static str, what: &'static str, target: &'static str, presets: &'static [(&'static str, usize)]) -> Self {
        Self { tool, what, presets, target, part: None, takes_files: false }
    }

    fn files(tool: &'static str, what: &'static str, presets: &'static [(&'static str, usize)]) -> Self {
        Self { takes_files: true, ..Self::text(tool, what, "files", presets) }
    }

    /// What to send to the tool once it is open.
    pub fn events(&self, content: Content) -> Vec<(String, Event)> {
        let mut events: Vec<_> = self.presets.iter().map(|&(id, choice)| (id.to_owned(), Event::Choose(choice))).collect();
        events.push((
            self.target.to_owned(),
            match content {
                Content::Text(text) => Event::Fill(self.part.clone().unwrap_or(text)),
                Content::Files(files) => Event::Files(files),
            },
        ));
        events
    }
}

/// Only those that this system has, the best one first.
fn existing(mut fits: Vec<Fit>) -> Vec<Fit> {
    fits.retain(|fit| registry::find(fit.tool).is_some());
    fits
}

/// Tools for a text. None when it is not clear what it is.
pub fn text(source: &str) -> Vec<Fit> {
    let mut end = source.len().min(LIMIT);
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    let is_cut = end < source.len();
    let mut fits = existing(guess(js::trim(&source[..end]), is_cut));
    fits.truncate(MAX_FITS);
    fits
}

/// Tools for a text that the user shared. There is always one.
pub fn shared_text(source: &str) -> Vec<Fit> {
    let mut fits = text(source);
    if fits.is_empty()
        && source.len() <= LIMIT
        && let Some(address) = video_download::find_url(source)
    {
        // Phones share a link after a title.
        fits = text(&address);
        fits.iter_mut().for_each(|fit| fit.part = Some(address.clone()));
    }
    if matches!(&fits[..], [only] if only.tool == "video-download") {
        return fits;
    }
    if fits.is_empty() {
        fits = vec![
            Fit::text("text-case", "un texto", "source", &[]),
            Fit::text("lines", "un texto", "source", &[]),
            Fit::text("markdown", "un texto", "source", &[]),
            Fit::text("base64", "un texto", "text", &[]),
        ];
    }
    fits.push(Fit::text("send-files", "un texto", "text", &[("content", 1)]));
    existing(fits)
}

/// Tools for files that the user shared, by their names. There is always one.
/// `content` is the text of the file, when it is only one and has text.
pub fn shared_files(names: &[&str], content: Option<&str>) -> Vec<Fit> {
    let extensions: Vec<String> = names.iter().map(|name| names::extension(name)).collect();
    let all = |known: &[&str]| !extensions.is_empty() && extensions.iter().all(|extension| known.contains(&extension.as_str()));
    let is_single = names.len() == 1;
    let mut fits = Vec::new();
    if all(&["pdf"]) {
        if is_single {
            fits.extend(["pdf-pages", "pdf-compress", "pdf-images"].map(|tool| Fit::files(tool, "un PDF", &[])));
        } else {
            fits.push(Fit::files("pdf-merge", "varios PDF", &[]));
        }
    } else if all(IMAGES_AND_SVG) {
        let what = if is_single { "una imagen" } else { "varias imágenes" };
        fits.push(Fit::files("image-convert", what, &[]));
        if all(IMAGES) {
            fits.push(Fit::files("image-text", what, &[]));
        }
        fits.push(Fit::files("images-pdf", what, &[]));
        if all(IMAGES) {
            fits.push(Fit::files("image-metadata", what, &[]));
        }
    // With text, a .ts is TypeScript.
    } else if content.is_none() && !extensions.is_empty() && extensions.iter().all(|extension| VIDEO.contains(&extension.as_str()) || AUDIO.contains(&extension.as_str())) {
        let is_video = all(VIDEO);
        let what = match (is_video, is_single) {
            (true, true) => "un video",
            (true, false) => "varios videos",
            (false, true) => "un audio",
            (false, false) => "varios archivos de audio y video",
        };
        if is_single && all(CUTTABLE) {
            fits.push(Fit::files("video-cut", what, &[]));
        }
        if is_single && is_video {
            fits.push(Fit::files("video-gif", what, &[]));
        }
        fits.push(Fit::files("audio-extract", what, &[]));
    } else if is_single && all(&["zip", "tar", "gz", "tgz", "7z", "bz2", "tbz2", "tbz", "xz", "txz", "jar", "apk", "epub"]) {
        fits.push(Fit::files("archive", "un archivo comprimido", &[]));
    }
    if is_single && let Some(content) = content {
        let mut known = text(content);
        if known.is_empty() {
            known.extend(by_extension(&extensions[0]));
        }
        known.truncate(MAX_FITS - 1);
        // An SVG is first an image.
        fits.append(&mut known);
    }
    if fits.is_empty() || !is_single {
        fits.push(Fit::files("archive", "archivos", &[("mode", 1)]));
    }
    fits.push(Fit::files("send-files", "archivos", &[]));
    existing(fits)
}

/// Whether a file with this name may have text that a tool takes.
pub fn may_be_text(name: &str, mime: &str) -> bool {
    let mime = mime.to_ascii_lowercase();
    let binary = ["image/", "video/", "audio/", "font/", "application/pdf", "application/zip", "application/vnd."];
    let extension = names::extension(name);
    if by_extension(&extension).is_some() || extension == "svg" || extension == "txt" {
        return true;
    }
    !binary.iter().any(|start| mime.starts_with(start)) && !IMAGES.contains(&extension.as_str()) && extension != "pdf"
}

fn by_extension(extension: &str) -> Option<Fit> {
    Some(match extension {
        "json" | "geojson" | "webmanifest" => Fit::text("json-pretty", "un JSON", "source", &[]),
        "yaml" | "yml" => Fit::text("yaml-validate", "un YAML", "source", &[]),
        "toml" => Fit::text("data-convert", "un TOML", "source", &[("from", 2), ("to", 0)]),
        "xml" | "xsd" | "xsl" | "xslt" | "plist" => Fit::text("markup-format", "un XML", "source", &[]),
        "html" | "htm" => Fit::text("markup-format", "un HTML", "source", &[("language", 1)]),
        "csv" | "tsv" => Fit::text("csv-json", "una tabla CSV", "source", &[]),
        "sql" => Fit::text("sql-format", "una consulta SQL", "source", &[]),
        "md" | "markdown" => Fit::text("markdown", "un Markdown", "source", &[]),
        "env" => Fit::text("env-convert", "un archivo .env", "source", &[("from", 0)]),
        "txt" | "log" => Fit::text("lines", "un texto", "source", &[]),
        _ => return None,
    })
}

macro_rules! regex {
    ($pattern:expr) => {{
        static REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
        &*REGEX
    }};
}

fn guess(source: &str, is_cut: bool) -> Vec<Fit> {
    if source.len() < 3 || source.contains('\0') {
        return Vec::new();
    }
    let is_word = !source.contains(js::is_space);
    if is_word && !is_cut && let Some(fits) = word(source) {
        return fits;
    }
    let is_line = !source.contains(['\n', '\r']);
    if is_line && !is_cut && let Some(fits) = line(source) {
        return fits;
    }
    type Step = fn(&str, bool) -> Option<Vec<Fit>>;
    let steps: [Step; 11] = [command, json_text, markup, kubernetes, sql, toml, dotenv, markdown, yaml, table, encoded];
    steps.iter().find_map(|step| step(source, is_cut)).unwrap_or_default()
}

/// Something without spaces.
fn word(source: &str) -> Option<Vec<Fit>> {
    if let Some(fits) = address(source) {
        return Some(fits);
    }
    if regex!(r"^(?i)([0-9a-f]{2}([:-]))([0-9a-f]{2}[:-]){4}[0-9a-f]{2}$").is_match(source) {
        return Some(vec![Fit::text("wake-on-lan", "una dirección MAC", "mac", &[])]);
    }
    if regex!(r"^[-dl]?[r-][w-][xsS-][r-][w-][xsS-][r-][w-][xtT-]$").is_match(source) && source.contains('r') {
        let part = Some(source[source.len() - 9..].to_owned());
        return Some(vec![Fit { part, ..Fit::text("chmod", "unos permisos de Unix", "symbolic", &[]) }]);
    }
    if regex!(r"^0[xX][0-9a-fA-F]{1,64}$").is_match(source) {
        return Some(vec![Fit::text("number-base", "un número hexadecimal", "Hexadecimal", &[])]);
    }
    if regex!(r"^0[bB][01]{1,256}$").is_match(source) {
        return Some(vec![Fit::text("number-base", "un número binario", "Binario", &[])]);
    }
    if let Some(claims) = token(source) {
        return Some(vec![Fit { part: Some(claims), ..Fit::text("base64", "un JWT", "encoded", &[("mode", 1)]) }]);
    }
    let escapes = regex!(r"%[0-9A-Fa-f]{2}").find_iter(source).count();
    if escapes >= 2 && crate::encoding::percent_decode(source).is_some_and(|text| printable_text(text.as_bytes()).is_some()) {
        return Some(vec![Fit::text("url", "un texto codificado para URL", "source", &[("action", 1)])]);
    }
    None
}

/// The claims of a JWT, still in Base64.
fn token(source: &str) -> Option<String> {
    let mut parts = source.split('.');
    let (head, claims, _) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !head.starts_with("ey") || !claims.starts_with("ey") {
        return None;
    }
    let head = String::from_utf8(from_base64(head).ok()?).ok()?;
    json::parse(&head).ok()?;
    head.contains("\"alg\"").then(|| claims.to_owned())
}

/// A web address, an IP or a network.
fn address(source: &str) -> Option<Vec<Fit>> {
    if regex!(r"^(?i)(https?|wss?|ftp)://[^\s<>]+$").is_match(source) {
        let url = Url::parse(source).ok().filter(|url| url.host_str().is_some_and(|host| !host.is_empty()))?;
        let is_web = matches!(url.scheme(), "http" | "https");
        let link = Fit::text("url", "un enlace", "source", &[("action", 2)]);
        let video = Fit::text("video-download", "un enlace de video", "url", &[]);
        let client = Fit::text("http-client", "un enlace", "url", &[]);
        return Some(match video_link(&url) {
            Some(true) => vec![video],
            Some(false) => vec![link, Fit { what: "un enlace", ..video }, client],
            None if is_web => vec![link, client],
            None => vec![link],
        });
    }
    if source.len() > 60 || !source.contains(['.', ':']) || !cidr::parse_network(source).is_ok() {
        return None;
    }
    if source.contains('/') {
        return Some(vec![Fit::text("cidr", "una red", "source", &[])]);
    }
    let what = "una dirección IP";
    Some(vec![Fit::text("cidr", what, "source", &[]), Fit::text("ping", what, "host", &[]), Fit::text("port-check", what, "host", &[]), Fit::text("dns", what, "name", &[])])
}

/// Whether the address is of a video, or `Some(false)` when it is of a post
/// that may have one. None for the rest.
fn video_link(url: &Url) -> Option<bool> {
    let host = url.host_str()?.to_ascii_lowercase();
    let site = ["www.", "m.", "mobile.", "music.", "old.", "web."].iter().find_map(|start| host.strip_prefix(start)).unwrap_or(&host);
    let path = url.path();
    let has = |parts: &[&str]| parts.iter().any(|part| path.find(part).is_some_and(|at| path.len() > at + part.len()));
    let has_name = path.len() > 1;
    let is_sure = match site {
        "youtube.com" | "youtube-nocookie.com" => (path == "/watch" && url.query_pairs().any(|(name, value)| name == "v" && !value.is_empty())) || path == "/playlist" || has(&["/shorts/", "/live/", "/embed/"]),
        "youtu.be" | "vm.tiktok.com" | "vt.tiktok.com" | "fb.watch" | "clips.twitch.tv" | "v.redd.it" | "streamable.com" => has_name,
        "tiktok.com" => has(&["/video/"]),
        "instagram.com" => has(&["/reel/", "/reels/", "/tv/"]),
        "facebook.com" => has(&["/videos/", "/reel/", "/share/v/", "/share/r/"]) || path.starts_with("/watch"),
        "twitch.tv" => has(&["/videos/", "/clip/"]),
        "ted.com" => has(&["/talks/"]),
        "rumble.com" => has(&["/v"]),
        "bitchute.com" | "ok.ru" | "rutube.ru" => has(&["/video/"]),
        _ => false,
    };
    let is_post = match site {
        // Few of its videos can be downloaded.
        "vimeo.com" | "player.vimeo.com" => path.split('/').any(|part| part.len() > 5 && part.bytes().all(|b| b.is_ascii_digit())),
        "youtube.com" => path.starts_with("/@") || path.starts_with("/channel/"),
        "x.com" | "twitter.com" => has(&["/status/"]),
        "instagram.com" => has(&["/p/"]),
        "reddit.com" => has(&["/comments/", "/s/"]),
        "bsky.app" | "threads.net" | "threads.com" => has(&["/post/"]),
        "soundcloud.com" | "mixcloud.com" => path.split('/').filter(|part| !part.is_empty()).count() > 1,
        "on.soundcloud.com" | "pin.it" => has_name,
        "pinterest.com" => has(&["/pin/"]),
        _ => site.ends_with(".bandcamp.com") && has(&["/track/"]),
    };
    if is_sure {
        Some(true)
    } else if is_post {
        Some(false)
    } else {
        None
    }
}

/// One line with spaces.
fn line(source: &str) -> Option<Vec<Fit>> {
    if regex!(r"^(?i)(user-agent:\s*)?(mozilla|opera|dalvik)/\d+\.\d+ ?\(").is_match(source) {
        return Some(vec![Fit::text("user-agent", "un User-Agent", "source", &[])]);
    }
    // "10.0.0.5 255.255.255.0"
    if regex!(r"^\d+\.\d+\.\d+\.\d+ +\d+\.\d+\.\d+\.\d+$").is_match(source) && cidr::parse_network(source).is_ok() {
        return Some(vec![Fit::text("cidr", "una red", "source", &[])]);
    }
    None
}

fn command(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    let source = source.strip_prefix("$ ").unwrap_or(source);
    if is_cut {
        return None;
    }
    if regex!(r"^(?i)curl(\.exe)?\s").is_match(source) && regex!(r"(?i)://|\s-|\slocalhost|\.[a-z]{2,}").is_match(source) {
        curl_code::curl_to_code(source, curl_code::Language::Fetch).ok()?;
        let part = Some(source.to_owned());
        return Some(vec![Fit { part: part.clone(), ..Fit::text("curl-code", "un comando cURL", "source", &[]) }, Fit { part, ..Fit::text("http-client", "un comando cURL", "url", &[]) }]);
    }
    if regex!(r"^(sudo\s+)?(docker|podman)\s+(container\s+)?(run|create)\s").is_match(source) {
        docker_compose::docker_run_to_compose(source).ok()?;
        return Some(vec![Fit { part: Some(source.to_owned()), ..Fit::text("docker-compose", "un docker run", "source", &[]) }]);
    }
    None
}

/// Whether it is well formed, or was until the place where it was cut.
fn is_valid<T>(result: &Result<T>, source: &str, is_cut: bool) -> bool {
    match result {
        Ok(_) => true,
        Err(Error { offset: Some(at), .. }) => is_cut && *at > source.len() / 2,
        Err(_) => false,
    }
}

fn json_text(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    if !source.starts_with(['{', '[']) {
        return None;
    }
    let node = json::parse(source);
    if !is_valid(&node, source, is_cut) {
        return None;
    }
    let (mut is_table, mut is_secret) = (false, false);
    match &node {
        Ok(json::Node::Object(entries)) => {
            if entries.is_empty() {
                return None;
            }
            is_secret = entries.iter().any(|entry| entry.key == "kind" && matches!(&entry.value, json::Node::Literal(kind) if kind == "\"Secret\"")) && entries.iter().any(|entry| entry.key == "apiVersion");
        }
        Ok(json::Node::Array(items)) => {
            // "[1]" is a reference in a text.
            if items.is_empty() || (items.len() == 1 && items[0].is_literal()) {
                return None;
            }
            is_table = items.iter().all(|item| matches!(item, json::Node::Object(_)));
        }
        _ => {}
    }
    let what = "un JSON";
    let mut fits = Vec::new();
    if is_secret {
        fits.push(Fit::text("k8s-secret", "un Secret de Kubernetes", "source", &[]));
    }
    fits.push(Fit::text("json-pretty", what, "source", &[]));
    if is_table {
        fits.push(Fit::text("csv-json", what, "source", &[("direction", 1)]));
    }
    fits.push(Fit::text("data-convert", what, "source", &[]));
    fits.push(Fit::text("json-types", what, "source", &[]));
    fits.push(Fit::text("jsonpath", what, "source", &[]));
    Some(fits)
}

fn markup(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    if !source.starts_with('<') {
        return None;
    }
    let start = js::head(source, 200).to_ascii_lowercase();
    let is_page = start.starts_with("<!doctype html") || start.starts_with("<html");
    if !is_page && is_valid(&xml::parse(source), source, is_cut) {
        return Some(vec![Fit::text("markup-format", "un XML", "source", &[]), Fit::text("data-convert", "un XML", "source", &[("from", 3), ("to", 0)])]);
    }
    let has_tag = regex!(r"^<(!--|(a|article|body|br|button|div|form|h[1-6]|head|header|img|input|li|link|main|meta|nav|ol|p|script|section|span|style|table|ul)[\s>/])").is_match(&start);
    if is_page || (has_tag && source.contains("</")) {
        let is_html = is_valid(&markup_format::format_html(source, "  "), source, is_cut);
        return is_html.then(|| vec![Fit::text("markup-format", "un HTML", "source", &[("language", 1)])]);
    }
    None
}

fn kubernetes(source: &str, _is_cut: bool) -> Option<Vec<Fit>> {
    if !regex!(r"(?m)^apiVersion:\s*\S").is_match(source) {
        return None;
    }
    let kind = regex!(r"(?m)^kind:\s*['\x22]?(\w+)").captures(source)?;
    let what = "un YAML de Kubernetes";
    let check = Fit::text("yaml-validate", what, "source", &[]);
    Some(match &kind[1] {
        "Secret" => vec![Fit::text("k8s-secret", "un Secret de Kubernetes", "source", &[]), check],
        "ConfigMap" => vec![Fit::text("env-convert", "un ConfigMap", "source", &[("from", 3), ("to", 0)]), check],
        _ => vec![check, Fit::text("data-convert", what, "source", &[("from", 1), ("to", 0)])],
    })
}

fn sql(source: &str, _is_cut: bool) -> Option<Vec<Fit>> {
    let body = regex!(r"^(\s*--[^\n]*\n|\s*/\*[^*]*\*/)*\s*").replace(source, "");
    let head = js::head(&body, 4000);
    // In a sentence, an article follows: "Select one from the menu".
    const NEXT: &[&str] = &["as", "cross", "for", "full", "group", "having", "inner", "join", "left", "limit", "natural", "order", "right", "select", "set", "union", "values", "where"];
    let is_prose = regex!(r"(?i)\b(from|into|table|update)\s+(a|an|the|your|this|that|these|those|my|our|any|each|every|scratch|here|there)\s+([a-z]+)")
        .captures_iter(head)
        .any(|found| !NEXT.contains(&found[3].to_ascii_lowercase().as_str()));
    let is_select = regex!(r"(?is)^select\s+((distinct|all|top\s+\d+)\s+)?(\*|[\w.$\x22`\[\]]+(\s+as\s+\S+)?|[^;]*?[,(*.=][^;]*?)\s+from\s+[\w.$\x22`\[\]#@(]+\s*($|;|\)|,|\n|(as\s+)?\w+\s*($|;|,|\n)|((as\s+)?\w+\s+)?(where|join|inner|left|right|full|cross|natural|order|group|having|limit|offset|union|for|fetch|with)\b)").is_match(head);
    let is_other = regex!(
        r"(?is)^(insert\s+(ignore\s+)?into\s+[\w.$\x22`\[\]]+\s*(\([^)]*\)\s*)?(values|select|default)\b|update\s+[\w.$\x22`\[\]]+(\s+\w+)?\s+set\s+[\w.$\x22`\[\]]+\s*=|delete\s+from\s+[\w.$\x22`\[\]]+\s*($|;|where\b)|create\s+(or\s+replace\s+)?(temp(orary)?\s+|unique\s+|global\s+)*(table|index|view|materialized\s+view|function|trigger|procedure)\s+(if\s+not\s+exists\s+)?[\w.$\x22`\[\]]+\s*(\(|as\b|on\b|before\b|after\b)|alter\s+table\s+[\w.$\x22`\[\]]+\s+(add|drop|alter|rename|modify|change)\b|drop\s+(table|view|index)\s+(if\s+exists\s+)?[\w.$\x22`\[\]]+\s*(;|$|cascade)|with\s+(recursive\s+)?[\w\x22]+\s*(\([^)]*\)\s*)?as\s*\()"
    )
    .is_match(head);
    ((is_select || is_other) && !is_prose).then(|| vec![Fit::text("sql-format", "una consulta SQL", "source", &[])])
}

/// Lines with something, without comments that start with `#`.
fn lines(source: &str) -> Vec<&str> {
    js::lines(source).into_iter().filter(|line| !js::is_blank(line) && !js::trim(line).starts_with('#')).collect()
}

fn whole_lines(source: &str, is_cut: bool) -> &str {
    if is_cut { source.rfind('\n').map_or("", |at| &source[..at]) } else { source }
}

fn toml(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    let lines = lines(source);
    let pairs = lines.iter().filter(|line| regex!(r#"^\s*[\w."-]+\s*=\s*\S"#).is_match(line)).count();
    let has_table = lines.iter().any(|line| regex!(r#"^\s*\[\[?[\w."' -]+\]\]?\s*(#.*)?$"#).is_match(line));
    // With values such as "a" it can also be a .env, which has no spaces around the sign.
    if !(has_table && pairs > 0 || pairs > 1 && lines.iter().any(|line| line.contains(" = "))) {
        return None;
    }
    is_valid(&data_convert::convert(source, Format::Toml, Format::Json, false), source, is_cut)
        .then(|| vec![Fit::text("data-convert", "un TOML", "source", &[("from", 2), ("to", 0)])])
}

fn dotenv(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    let lines = lines(whole_lines(source, is_cut));
    let is_pair = |line: &&str| regex!(r"^(export\s+)?[A-Za-z_][A-Za-z0-9_.]*=").is_match(line);
    let is_upper = |line: &&str| !line.split('=').next().unwrap_or_default().trim_start_matches("export").contains(|c: char| c.is_ascii_lowercase());
    let pairs = lines.iter().copied().filter(|line| is_pair(line)).count();
    // A quoted value can take several lines.
    (pairs > 1 && pairs * 5 >= lines.len() * 4 && lines.iter().copied().filter(|line| is_pair(line)).all(|line| is_upper(&line)))
        .then(|| vec![Fit::text("env-convert", "un archivo .env", "source", &[("from", 0)])])
}

fn markdown(source: &str, _is_cut: bool) -> Option<Vec<Fit>> {
    let sample = js::head(source, 20_000);
    if regex!(r"(?m)^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)+\|?\s*$").is_match(sample) && sample.matches('|').count() > 3 {
        return Some(vec![Fit::text("markdown", "un Markdown con una tabla", "source", &[])]);
    }
    let signs = [
        regex!(r"(?m)^#{1,6} +\S").is_match(sample),
        regex!(r"(?m)^\s*(```|~~~)[\w-]*\s*$").find_iter(sample).count() > 1,
        regex!(r"!?\[[^\]\n]*\]\([^)\s]+\)").is_match(sample),
        regex!(r"(?m)^\s*([-*+]|\d+\.) +\S").find_iter(sample).count() > 1,
        regex!(r"\*\*[^*\s][^*\n]*\*\*").is_match(sample),
        regex!(r"`[^`\n]+`").is_match(sample),
        regex!(r"(?m)^> +\S").is_match(sample),
    ];
    // A comment and a list are also YAML.
    let is_sure = signs[1..3].iter().chain(&signs[4..]).any(|&sign| sign) || (signs[0] && !regex!(r"(?m)^\s*(- )?[\w.-]+:(\s|$)").is_match(sample));
    (is_sure && signs.iter().filter(|&&sign| sign).count() > 1).then(|| vec![Fit::text("markdown", "un Markdown", "source", &[])])
}

fn yaml(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    let source = whole_lines(source, is_cut);
    let lines = lines(source);
    let keys = lines.iter().filter(|line| regex!(r#"^\s*(- +)*["']?[\w./@-]+["']?:(\s|$)"#).is_match(line)).count();
    let others = lines.iter().filter(|line| regex!(r"^\s*(- +\S|---|\.\.\.|\s+\S)").is_match(line)).count();
    // Without levels it can be any text, such as the headers of a letter.
    let has_levels = regex!(r"(?m)^\s*(- +)*[\w./@-]+:[ \t]*(#.*)?\r?\n(\s*#.*\n)*(\s+\S|\s*- +\S)").is_match(source);
    if keys < 2 || !(has_levels || source.starts_with("---\n")) || (keys + others) * 10 < lines.len() * 9 {
        return None;
    }
    let report = yaml_validate::validate(source).ok()?;
    (report.errors() == 0).then(|| vec![Fit::text("yaml-validate", "un YAML", "source", &[]), Fit::text("data-convert", "un YAML", "source", &[("from", 1), ("to", 0)])])
}

fn table(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    let source = whole_lines(source, is_cut);
    let delimiter = detect_delimiter(source);
    let rows = parse_csv(source, delimiter).ok()?;
    let columns = rows.first()?.len();
    // Sentences have commas too, so they need more evidence than tabs.
    let is_sure = delimiter == '\t';
    if columns < 2 || rows.len() < if is_sure { 2 } else { 3 } || rows.iter().any(|row| row.len() != columns) {
        return None;
    }
    let header = &rows[0];
    let is_header = header.iter().all(|field| !field.text.trim().is_empty() && field.text.len() <= 40 && !field.text.contains(['.', '{', '}', ';', '(', '<', '=']));
    let has_gaps = rows.iter().flat_map(|row| row.iter().skip(1)).filter(|field| !field.quoted && field.text.starts_with(' ')).count() * 2 > rows.len();
    (is_header && (is_sure || columns > 2 || !has_gaps) && !(has_gaps && delimiter == ',' && columns < 4)).then(|| vec![Fit::text("csv-json", "una tabla CSV", "source", &[])])
}

/// Text that hides another one.
fn encoded(source: &str, is_cut: bool) -> Option<Vec<Fit>> {
    let decode = |what| Some(vec![Fit::text("base64", what, "encoded", &[("mode", 1)])]);
    if regex!(r"^data:[\w.+/-]*(;[\w=.-]+)*;base64,[A-Za-z0-9+/=]").is_match(js::head(source, 300)) {
        return decode("un data URI");
    }
    if regex!(r"\\u(\{[0-9a-fA-F]{1,6}\}|[0-9a-fA-F]{4})").find_iter(js::head(source, 4000)).count() > 1 {
        return Some(vec![Fit::text("unicode-escape", "un texto con escapes Unicode", "source", &[("action", 1)])]);
    }
    if regex!(r"&(#\d{2,7}|#x[0-9a-fA-F]{2,6}|[a-zA-Z]{2,8}\d{0,2});").find_iter(js::head(source, 4000)).count() > 1 {
        return Some(vec![Fit::text("html-entities", "un texto con entidades HTML", "source", &[("action", 1)])]);
    }
    if regex!(r"^([0-9a-fA-F]{2}[\s,]+){3,}[0-9a-fA-F]{2}$|^([0-9a-fA-F]{2}){8,}$").is_match(source) {
        let digits: Vec<u8> = source.bytes().filter(u8::is_ascii_hexdigit).collect();
        let bytes: Vec<u8> = digits.as_chunks::<2>().0.iter().filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect();
        if printable_text(&bytes).is_some() {
            return Some(vec![Fit::text("hex-text", "un texto en hexadecimal", "hex", &[])]);
        }
    }
    // Lines as those of a mail, or a single one.
    let lines = js::lines(source);
    let is_even = lines.len() == 1 || (lines[0].len() >= 40 && lines[..lines.len() - 1].iter().all(|line| line.len() == lines[0].len()));
    let mut body: String = source.chars().filter(|&c| !js::is_space(c)).collect();
    if is_cut {
        body.truncate(body.len() / 4 * 4);
    }
    let has_letters = |test: fn(&u8) -> bool| body.as_bytes().iter().any(test);
    if !is_even || source.contains(' ') || body.len() < 12 || !has_letters(u8::is_ascii_lowercase) || !has_letters(u8::is_ascii_uppercase) {
        return None;
    }
    let bytes = from_base64(&body).ok()?;
    const FILES: [&[u8]; 6] = [b"\x89PNG", b"\xff\xd8\xff", b"GIF8", b"%PDF-", b"PK\x03\x04", b"\x1f\x8b\x08"];
    let is_known = FILES.iter().any(|start| bytes.starts_with(start)) || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"));
    // The cut can be in the middle of a letter.
    let whole = if is_cut { &bytes[..bytes.iter().rposition(|&b| b < 0x80).map_or(0, |at| at + 1)] } else { &bytes[..] };
    if is_known || (!whole.is_empty() && printable_text(whole).is_some()) { decode("un Base64") } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn tools(fits: &[Fit]) -> Vec<&str> {
        fits.iter().map(|fit| fit.tool).collect()
    }

    fn first(source: &str) -> &'static str {
        text(source).first().map_or("", |fit| fit.tool)
    }

    const CASES: &[(&str, &str)] = &[
        ("{\"a\": 1}", "json-pretty"),
        ("  [{\"a\": 1}, {\"a\": 2}]\n", "json-pretty"),
        ("[1, 2, 3]", "json-pretty"),
        ("{\"apiVersion\": \"v1\", \"kind\": \"Secret\", \"data\": {\"a\": \"YQ==\"}}", "k8s-secret"),
        ("apiVersion: v1\nkind: Secret\nmetadata:\n  name: x\ndata:\n  a: YQ==\n", "k8s-secret"),
        ("apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: x\ndata:\n  a: b\n", "env-convert"),
        ("apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: x\n", "yaml-validate"),
        ("https://example.com/a?b=1", "url"),
        ("https://www.youtube.com/watch?v=aqz-KE-bpKQ", "video-download"),
        ("https://youtu.be/aqz-KE-bpKQ?si=x", "video-download"),
        ("https://m.youtube.com/shorts/abcdefghijk", "video-download"),
        ("https://www.youtube.com/playlist?list=PL6B3937A5D230E335", "video-download"),
        ("https://www.tiktok.com/@a/video/7123", "video-download"),
        ("https://www.youtube.com/@blender", "url"),
        ("https://vimeo.com/features", "url"),
        ("https://x.com/a/status/1", "url"),
        ("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2ln", "base64"),
        ("SG9sYSwgbXVuZG8uIEhvbGEu", "base64"),
        ("SG9sYSwgbXVuZG8=", "base64"),
        ("data:image/png;base64,iVBORw0KGgo=", "base64"),
        ("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJ", "base64"),
        ("<a><b>1</b></a>", "markup-format"),
        ("<?xml version=\"1.0\"?>\n<a/>", "markup-format"),
        ("<!DOCTYPE html>\n<html><body><p>a<br>b</p></body></html>", "markup-format"),
        ("<div class=\"a\">uno<br>dos</div>", "markup-format"),
        ("services:\n  web:\n    image: nginx\n    ports:\n      - 80:80\n", "yaml-validate"),
        ("---\na: 1\nb: 2\n", "yaml-validate"),
        ("# Comentario\nname: CI\non:\n  push:\n    branches: [main]\n", "yaml-validate"),
        ("[package]\nname = \"a\"\nversion = \"1\"\n", "data-convert"),
        ("a = 1\nb = \"x\"\n", "data-convert"),
        ("nombre,edad,ciudad\nAna,30,Quito\nLuis,41,Lima\n", "csv-json"),
        ("a\tb\n1\t2\n", "csv-json"),
        ("id;nombre\n1;Ana\n2;Luis\n", "csv-json"),
        ("SELECT * FROM users WHERE id = 1", "sql-format"),
        ("select id, name from users", "sql-format"),
        ("-- lista\nselect count(*) from pedidos p join lineas l on l.id = p.id;", "sql-format"),
        ("insert into a (b) values (1)", "sql-format"),
        ("UPDATE users SET name = 'x'", "sql-format"),
        ("create table a (id int primary key)", "sql-format"),
        ("with t as (select 1) select * from t", "sql-format"),
        ("curl -X POST https://example.com -d '{\"a\":1}'", "curl-code"),
        ("$ curl https://example.com", "curl-code"),
        ("docker run -d -p 80:80 nginx", "docker-compose"),
        ("sudo docker run --rm -it ubuntu bash", "docker-compose"),
        ("# base\nDB_HOST=localhost\nDB_PORT=5432\n", "env-convert"),
        ("export API_KEY=abc\nexport API_URL=\"https://a.b\"\n", "env-convert"),
        ("10.0.0.0/24", "cidr"),
        ("192.168.1.7", "cidr"),
        ("10.0.0.5 255.255.255.0", "cidr"),
        ("2001:db8::1", "cidr"),
        ("00:1A:2B:3C:4D:5E", "wake-on-lan"),
        ("-rwxr-xr-x", "chmod"),
        ("0xFF", "number-base"),
        ("0b1010", "number-base"),
        ("# Título\n\nTexto con [un enlace](https://a.b) y **negrita**.\n", "markdown"),
        ("| a | b |\n| --- | --- |\n| 1 | 2 |\n", "markdown"),
        ("## Uso\n\n```sh\nls\n```\n", "markdown"),
        ("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36", "user-agent"),
        ("Hola%2C%20mundo", "url"),
        ("A\\u00F1o \\u{1F680}", "unicode-escape"),
        ("Espa&ntilde;a &amp; Per&uacute;", "html-entities"),
        ("48 6f 6c 61 21", "hex-text"),
    ];

    #[test]
    fn recognizes_each_format() {
        for (source, tool) in CASES {
            assert_eq!(first(source), *tool, "{source}");
        }
    }

    #[test]
    fn says_nothing_when_it_is_not_clear() {
        for source in [
            "",
            "   ",
            "a",
            "ok",
            "Hola, ¿qué tal? Nos vemos a las 10:30.",
            "Hola,\nte escribo por el pedido,\ngracias,\nAna",
            "Primero, compra pan\nLuego, ve a casa\nDespués, descansa\n",
            "uno, dos\ntres, cuatro\ncinco, seis\n",
            "Nota: mañana no hay clase\nOtra: traer el libro",
            "From: ana@example.com\nTo: luis@example.com\nSubject: Hola\n",
            "Content-Type: text/html\nAccept: */*\n",
            "Select one from the menu",
            "Select an item from the list and press OK",
            "Update your profile and set a password",
            "Delete from the list what you do not need",
            "Create table reservations online",
            "With this you can",
            "curl your hair",
            "curl",
            "docker run",
            "docker is a tool",
            "[1]",
            "[]",
            "{}",
            "[sic]",
            "{nombre}",
            "{{ template }}",
            "<3",
            "< 5 minutos",
            "a < b && c > d",
            "- pan\n- leche\n- huevos\n",
            "1. uno\n2. dos\n",
            "# hashtag",
            "50% de descuento",
            "100%",
            "a%20b",
            "12345678",
            "1700000000",
            "2026-12-23",
            "10:30:15",
            "1.2.3",
            "3.14",
            "contraseña1234",
            "CorrectHorseBatteryStaple",
            "administrationABC",
            "d41d8cd98f00b204e9800998ecf8427e",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "f7c3bc1d-808e-4732-adf7-15ba5aef2b2b",
            "ghp_16C7e42F292c6912E7710c838347Ae178B4a",
            "AKIAIOSFODNN7EXAMPLE",
            "/usr/share/applications/tools",
            "C:\\Users\\Ana\\notas.txt",
            "ana@example.com",
            "example.com",
            "https://",
            "http:// a",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "x = 1",
            "a=b",
            "let x = 1;\nlet y = 2;\n",
            "fn main() {\n    println!(\"hola\");\n}\n",
            "def f(a, b):\n    return a + b\n",
            "if (a) {\n  b();\n}\n",
            "for i in range(3):\n    print(i)\n",
            "rwx",
            "0x",
            "0xZZ",
            "::",
            "\0\0\0\0",
            "AT&T; R&D;",
            "\\user",
            "🎉🎉🎉",
        ] {
            assert_eq!(tools(&text(source)), [""; 0], "{source}");
        }
    }

    /// The tool has to be there, with its options, and without an error.
    #[test]
    fn every_tool_takes_what_it_is_given() {
        let check = |fit: &Fit, source: &str| {
            // It has a single session, which its own test uses.
            if fit.tool == "video-download" {
                return;
            }
            let tool = registry::find(fit.tool).unwrap();
            let mut driver = Driver::new(tool.show);
            for (id, event) in fit.events(Content::Text(source.into())) {
                driver.send(&id, event);
            }
            assert!(driver.error().is_none(), "{}: {source}: {:?}", fit.tool, driver.error());
            assert!(driver.view.items().all(|item| !item.invalid), "{}: {source}", fit.tool);
            let text = driver.view.find(fit.target).map(|item| item.text.to_string()).unwrap_or_default();
            assert!(!text.is_empty(), "{}: {source}", fit.tool);
        };
        for (source, _) in CASES.iter().filter(|(source, _)| !source.starts_with("eyJ")) {
            for fit in text(source).iter().filter(|fit| fit.tool != "csv-json" || !source.trim().starts_with('[')) {
                check(fit, js::trim(source));
            }
        }
        for fit in shared_text("Hola") {
            check(&fit, "Hola");
        }
    }

    #[test]
    fn a_jwt_shows_its_claims() {
        let fits = text("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2ln");
        let mut driver = Driver::new(registry::find("base64").unwrap().show);
        for (id, event) in fits[0].events(Content::Text(String::new())) {
            driver.send(&id, event);
        }
        assert!(driver.view.items().any(|item| item.text.contains("{\"sub\":\"1234\"}")));
    }

    #[test]
    fn long_and_hostile_texts_are_cut_and_never_fail() {
        // As much as the application gives.
        std::thread::Builder::new().stack_size(64 * 1024 * 1024).spawn(long_and_hostile_texts).unwrap().join().unwrap();
    }

    fn long_and_hostile_texts() {
        let item = "{\"a\": \"ñandú\", \"b\": [1, 2, 3]},\n";
        assert_eq!(first(&format!("[{}{{}}]", item.repeat(5000))), "json-pretty");
        assert_eq!(first(&format!("<a>{}</a>", "<b c=\"1\">x</b>\n".repeat(10_000))), "markup-format");
        assert_eq!(first(&format!("a,b,c\n{}", "1,2,3\n".repeat(20_000))), "csv-json");
        assert_eq!(first(&format!("k:\n{}", "  - x: 1\n    y: 2\n".repeat(6000))), "yaml-validate");
        assert_eq!(first(&"SG9sYSwgbXVuZG8u".repeat(10_000)), "base64");
        let one = |text: &str| text.repeat(100_000);
        for source in ["[", "{\"a\":", "<a>", "- ", "a: &a [*a]\n", "%20", "((", "ñ", "|", "```\n", "\\u0041", "&amp;", "\u{202e}", "select ", "a=b\n", "[a]\n", "#", "'", "\"", "--\n", "/*", " \n", "\t"] {
            text(&one(source));
            shared_text(&one(source));
        }
        let bomb = "a: &a [x, x, x]\nb: &b [*a, *a, *a]\nc: &c [*b, *b, *b]\n";
        text(bomb);
    }

    #[test]
    fn a_shared_text_always_has_a_tool() {
        assert_eq!(tools(&shared_text("https://youtu.be/aqz-KE-bpKQ")), ["video-download"]);
        let fits = shared_text("Mira este video: https://youtu.be/aqz-KE-bpKQ, es bueno");
        assert_eq!(tools(&fits), ["video-download"]);
        assert!(matches!(&fits[0].events(Content::Text("x".into()))[0].1, Event::Fill(text) if text == "https://youtu.be/aqz-KE-bpKQ"));
        assert_eq!(tools(&shared_text("Lee https://example.com/a")), ["url", "http-client", "send-files"]);
        assert_eq!(tools(&shared_text("Hola")).last(), Some(&"send-files"));
        assert_eq!(tools(&shared_text("")).last(), Some(&"send-files"));
        let fits = shared_text("{\"a\": 1}");
        assert_eq!((tools(&fits)[0], tools(&fits).last()), ("json-pretty", Some(&"send-files")));
    }

    #[test]
    fn shared_files_go_by_their_kind() {
        let of = |names: &[&str], content| shared_files(names, content).iter().map(|fit| fit.tool).collect::<Vec<_>>();
        assert_eq!(of(&["a.PDF"], None), ["pdf-pages", "pdf-compress", "pdf-images", "send-files"]);
        assert_eq!(of(&["a.pdf", "b.pdf"], None), ["pdf-merge", "archive", "send-files"]);
        assert_eq!(of(&["a.jpg"], None), ["image-convert", "image-text", "images-pdf", "image-metadata", "send-files"]);
        assert_eq!(of(&["a.jpg", "b.HEIC"], None), ["image-convert", "image-text", "images-pdf", "image-metadata", "archive", "send-files"]);
        assert_eq!(of(&["a.MP4"], None), ["video-cut", "video-gif", "audio-extract", "send-files"]);
        assert_eq!(of(&["a.opus"], None), ["audio-extract", "send-files"]);
        assert_eq!(of(&["a.mp4", "b.mp3"], None), ["audio-extract", "archive", "send-files"]);
        assert_eq!(of(&["a.ts"], Some("let a = 1;")), ["archive", "send-files"]);
        assert_eq!(of(&["a.zip"], None), ["archive", "send-files"]);
        assert_eq!(of(&["a.docx"], None), ["archive", "send-files"]);
        assert_eq!(of(&["a.pdf", "b.txt"], None), ["archive", "send-files"]);
        assert_eq!(of(&["a.json"], Some("{\"a\": 1}"))[0], "json-pretty");
        assert_eq!(of(&["a.json"], Some("{\"a\": "))[0], "json-pretty");
        assert_eq!(of(&["raro"], Some("Hola")), ["archive", "send-files"]);
        assert_eq!(of(&["a.svg"], Some("<svg/>"))[..3], ["image-convert", "images-pdf", "markup-format"]);
        assert_eq!(of(&[], None), ["archive", "send-files"]);
        assert!(may_be_text("a.json", "application/octet-stream") && may_be_text("LEEME", "") && !may_be_text("a", "image/png") && !may_be_text("a.pdf", ""));
        // Both sides take the files.
        for names in [&["a.pdf"][..], &["a.pdf", "b.pdf"], &["a.jpg"], &["a.mp4"], &["a.zip"], &["a.bin"]] {
            for fit in shared_files(names, None) {
                let mut driver = Driver::new(registry::find(fit.tool).unwrap().show);
                for (id, event) in fit.events(Content::Files(Vec::new())) {
                    driver.send(&id, event);
                }
            }
        }
    }
}
