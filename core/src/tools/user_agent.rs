//! Reads a User-Agent. The rules and their order come from Bowser 2
//! (https://github.com/bowser-js/bowser, MIT), as the Tauri version uses it.

use std::sync::LazyLock;

use regex::Regex;

use crate::js;
use crate::ui::{Cell, Row, Tone, Ui};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct UserAgent {
    /// What each part of the text seems to say. None when it says nothing.
    pub browser: Option<String>,
    pub engine: Option<String>,
    pub system: Option<String>,
    pub device: Option<String>,
    pub architecture: Option<&'static str>,
    pub is_bot: bool,
    /// Why some of it may be wrong.
    pub cautions: Vec<&'static str>,
}

/// Version given apart from the name, as Safari does.
const V: &str = r"version/(\d+(\.?_?\d+)+)";
/// Marks the rule for the old browser of Android, which needs two tests.
const ANDROID: &str = "android";

type Rule = (&'static str, &'static str, &'static [&'static str]);

/// How to recognize each browser, its name, and where its version can be. The
/// first match wins, so browsers based on others go before them.
const BROWSERS: &[Rule] = &[
    (r"gptbot", "GPTBot", &[r"gptbot/(\d+(\.\d+)+)", V]),
    (r"chatgpt-user", "ChatGPT-User", &[r"chatgpt-user/(\d+(\.\d+)+)", V]),
    (r"oai-searchbot", "OAI-SearchBot", &[r"oai-searchbot/(\d+(\.\d+)+)", V]),
    (r"claudebot|claude-web|claude-user|claude-searchbot", "ClaudeBot", &[r"(?:claudebot|claude-web|claude-user|claude-searchbot)/(\d+(\.\d+)+)", V]),
    (r"omgilibot|webzio-extended", "Omgilibot", &[r"(?:omgilibot|webzio-extended)/(\d+(\.\d+)+)", V]),
    (r"diffbot", "Diffbot", &[r"diffbot/(\d+(\.\d+)+)", V]),
    (r"perplexitybot", "PerplexityBot", &[r"perplexitybot/(\d+(\.\d+)+)", V]),
    (r"perplexity-user", "Perplexity-User", &[r"perplexity-user/(\d+(\.\d+)+)", V]),
    (r"youbot", "YouBot", &[r"youbot/(\d+(\.\d+)+)", V]),
    (r"meta-webindexer", "Meta-WebIndexer", &[r"meta-webindexer/(\d+(\.\d+)+)", V]),
    (r"meta-externalads", "Meta-ExternalAds", &[r"meta-externalads/(\d+(\.\d+)+)", V]),
    (r"meta-externalagent", "Meta-ExternalAgent", &[r"meta-externalagent/(\d+(\.\d+)+)", V]),
    (r"meta-externalfetcher", "Meta-ExternalFetcher", &[r"meta-externalfetcher/(\d+(\.\d+)+)", V]),
    (r"googlebot", "Googlebot", &[r"googlebot/(\d+(\.\d+))", V]),
    (r"linespider", "Linespider", &[r"(?:linespider)(?:-[-\w]{1,64})?[\s/](\d+(\.\d+)+)", V]),
    (r"amazonbot", "AmazonBot", &[r"amazonbot/(\d+(\.\d+)+)", V]),
    (r"bingbot", "BingCrawler", &[r"bingbot/(\d+(\.\d+)+)", V]),
    (r"baiduspider", "BaiduSpider", &[r"baiduspider/(\d+(\.\d+)+)", V]),
    (r"duckduckbot", "DuckDuckBot", &[r"duckduckbot/(\d+(\.\d+)+)", V]),
    (r"ia_archiver", "InternetArchiveCrawler", &[r"ia_archiver/(\d+(\.\d+)+)", V]),
    (r"facebookexternalhit|facebookcatalog", "FacebookExternalHit", &[]),
    (r"slackbot|slack-imgProxy", "SlackBot", &[r"(?:slackbot|slack-imgproxy)(?:-[-\w]{1,64})?[\s/](\d+(\.\d+)+)", V]),
    (r"yahoo!?[\s/]*slurp", "YahooSlurp", &[]),
    (r"yandexbot|yandexmobilebot", "YandexBot", &[]),
    (r"pingdom", "PingdomBot", &[]),
    (r"opera", "Opera", &[V, r"(?:opera)[\s/](\d+(\.?_?\d+)+)"]),
    (r"opr/|opios", "Opera", &[r"(?:opr|opios)[\s/](\d+(?:\.\d+)*)", V]),
    (r"SamsungBrowser", "Samsung Internet for Android", &[V, r"(?:SamsungBrowser)[\s/](\d+(\.?_?\d+)+)"]),
    (r"Whale", "NAVER Whale Browser", &[V, r"(?:whale)[\s/](\d+(?:\.\d+)+)"]),
    (r"PaleMoon", "Pale Moon", &[V, r"(?:PaleMoon)[\s/](\d+(?:\.\d+)+)"]),
    (r"HeyTapBrowser", "HeyTap Browser", &[r"(?:HeyTapBrowser)[\s/](\d+(?:\.\d+)*)", V]),
    (r"VivoBrowser", "Vivo Browser", &[r"(?:VivoBrowser)[\s/](\d+(?:\.\d+)*)", V]),
    (r"MZBrowser", "MZ Browser", &[r"(?:MZBrowser)[\s/](\d+(?:\.\d+)+)", V]),
    (r"focus", "Focus", &[r"(?:focus)[\s/](\d+(?:\.\d+)+)", V]),
    (r"swing", "Swing", &[r"(?:swing)[\s/](\d+(?:\.\d+)+)", V]),
    (r"coast", "Opera Coast", &[V, r"(?:coast)[\s/](\d+(\.?_?\d+)+)"]),
    (r"opt/\d+(?:.?_?\d+)+", "Opera Touch", &[r"(?:opt)[\s/](\d+(\.?_?\d+)+)", V]),
    (r"\sbertina/", "Bertina Browser", &[r"(?:bertina)/(\d+(\.?_?\d+)+)", V]),
    (r"yabrowser", "Yandex Browser", &[r"(?:yabrowser)[\s/](\d+(\.?_?\d+)+)", V]),
    (r"ucbrowser|ucmobile/|\bucpc/|\bubrowser/", "UC Browser", &[r"(?:ucbrowser[\s/]?|ucmobile/|\bucpc/|\bubrowser/)(\d+(\.?_?\d+)+)", V]),
    (r"Maxthon|mxios", "Maxthon", &[V, r"(?:Maxthon|mxios)[\s/](\d+(\.?_?\d+)+)"]),
    (r"epiphany", "Epiphany", &[V, r"(?:epiphany)[\s/](\d+(\.?_?\d+)+)"]),
    (r"puffin", "Puffin", &[V, r"(?:puffin)[\s/](\d+(\.?_?\d+)+)"]),
    (r"sleipnir", "Sleipnir", &[V, r"(?:sleipnir)[\s/](\d+(\.?_?\d+)+)"]),
    (r"k-meleon", "K-Meleon", &[V, r"(?:k-meleon)[\s/](\d+(\.?_?\d+)+)"]),
    (r"micromessenger", "WeChat", &[r"(?:micromessenger)[\s/](\d+(\.?_?\d+)+)", V]),
    (r"qqbrowserlite", "QQ Browser Lite", &[r"(?:qqbrowserlite|qqbrowser)[/](\d+(\.?_?\d+)+)", V]),
    (r"qqbrowser", "QQ Browser", &[r"(?:qqbrowserlite|qqbrowser)[/](\d+(\.?_?\d+)+)", V]),
    (r"msie|trident", "Internet Explorer", &[r"(?:msie |rv:)(\d+(\.?_?\d+)+)"]),
    (r"\sedg/", "Microsoft Edge", &[r"\sedg/(\d+(\.?_?\d+)+)"]),
    (r"edg([ea]|ios)/", "Microsoft Edge", &[r"edg(?:[ea]|ios)/(\d+(\.?_?\d+)+)"]),
    (r"vivaldi", "Vivaldi", &[r"vivaldi/(\d+(\.?_?\d+)+)"]),
    (r"seamonkey", "SeaMonkey", &[r"seamonkey/(\d+(\.?_?\d+)+)"]),
    (r"sailfish", "Sailfish", &[r"sailfish\s?browser/(\d+(\.\d+)?)"]),
    (r"silk", "Amazon Silk", &[r"silk/(\d+(\.?_?\d+)+)"]),
    (r"phantom", "PhantomJS", &[r"phantomjs/(\d+(\.?_?\d+)+)"]),
    (r"slimerjs", "SlimerJS", &[r"slimerjs/(\d+(\.?_?\d+)+)"]),
    (r"blackberry|\bbb\d+|rim\stablet", "BlackBerry", &[V, r"blackberry[\d]+/(\d+(\.?_?\d+)+)"]),
    (r"(web|hpw)[o0]s", "WebOS Browser", &[V, r"w(?:eb)?[o0]sbrowser/(\d+(\.?_?\d+)+)"]),
    (r"bada", "Bada", &[r"dolfin/(\d+(\.?_?\d+)+)"]),
    (r"tizen", "Tizen", &[r"(?:tizen\s?)?browser/(\d+(\.?_?\d+)+)", V]),
    (r"qupzilla", "QupZilla", &[r"(?:qupzilla)[\s/](\d+(\.?_?\d+)+)", V]),
    (r"librewolf", "LibreWolf", &[r"(?:librewolf)[\s/](\d+(\.?_?\d+)+)"]),
    (r"firefox|iceweasel|fxios", "Firefox", &[r"(?:firefox|iceweasel|fxios)[\s/](\d+(\.?_?\d+)+)"]),
    (r"electron", "Electron", &[r"(?:electron)/(\d+(\.?_?\d+)+)"]),
    (r"sogoumobilebrowser|metasr|se 2\.[x]", "Sogou Browser", &[r"(?:sogoumobilebrowser)[\s/](\d+(\.?_?\d+)+)", r"(?:chrome|crios|crmo)/(\d+(\.?_?\d+)+)", r"se ([\d.]+)x"]),
    (r"MiuiBrowser", "Miui", &[r"(?:MiuiBrowser)[\s/](\d+(\.?_?\d+)+)"]),
    (r"\sDdg/[\d.]+$", "DuckDuckGo", &[r"\sDdg/([\d.]+)$"]),
    (r"chromium", "Chromium", &[r"(?:chromium)[\s/](\d+(\.?_?\d+)+)", V, r"(?:chrome)/(\d+(\.?_?\d+)+)"]),
    (r"ladybird", "Ladybird", &[r"ladybird/(\d+(\.?_?\d+)+)"]),
    (r"chrome|crios|crmo", "Chrome", &[r"(?:chrome|crios|crmo)/(\d+(\.?_?\d+)+)"]),
    (r"\bGSA/", "Google Search", &[r"(?:GSA)/(\d+(\.?_?\d+)+)"]),
    (ANDROID, "Android Browser", &[V]),
    (r"playstation 4", "PlayStation 4", &[V]),
    (r"freebox", "Freebox", &[r"navigateur web/(\d+(\.\d+)+)"]),
    (r"safari|applewebkit", "Safari", &[V]),
];

/// Without distinguishing case. This library prepares a pattern much faster
/// than the usual one, which matters more here than the search itself.
fn pattern(text: &str) -> regex_lite::Regex {
    regex_lite::RegexBuilder::new(text).case_insensitive(true).build().expect("a valid pattern")
}

fn has(source: &str, text: &str) -> bool {
    pattern(text).is_match(source)
}

/// First group of the pattern, or "" when it is not there.
fn first(source: &str, text: &str) -> String {
    pattern(text).captures(source).and_then(|found| found.get(1)).map(|part| part.as_str().to_owned()).unwrap_or_default()
}

fn is_android(source: &str) -> bool {
    has(source, "android") && !has(source, "like android")
}

/// Firefox on iPad says that it is a Mac.
fn is_firefox_on_ipad(source: &str) -> bool {
    let after = |text: &str, from: usize| source[from..].find(text).map(|at| from + at + text.len());
    after("Macintosh", 0).and_then(|at| after(" FxiOS", at)).and_then(|at| after("/", at)).is_some()
}

fn browser(source: &str) -> (String, String) {
    for &(test, name, versions) in BROWSERS {
        if if test == ANDROID { is_android(source) } else { has(source, test) } {
            let version = versions.iter().map(|text| first(source, text)).find(|version| !version.is_empty());
            return (name.to_owned(), version.unwrap_or_default());
        }
    }
    static WITH_DEVICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*)/([^/]*)[ \t]\((.*)").unwrap());
    static WITHOUT_DEVICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*)/([^/]*) ").unwrap());
    let general = if source.contains('(') { &WITH_DEVICE } else { &WITHOUT_DEVICE };
    general.captures(source).map(|found| (found[1].to_owned(), found[2].to_owned())).unwrap_or_default()
}

/// Name and version of the system. For Windows, the version people know.
fn system(source: &str) -> (&'static str, String) {
    if source.contains("Roku/DVP") {
        return ("Roku", first(source, r"Roku/DVP-(\d+\.\d+)"));
    }
    if has(source, "windows phone") {
        return ("Windows Phone", first(source, r"windows phone (?:os)?\s?(\d+(\.\d+)*)"));
    }
    if has(source, "windows ") {
        let version = first(source, r"Windows ((NT|XP)( \d\d?.\d)?)");
        let known = match version.as_str() {
            "NT 5.0" => "2000",
            "NT 5.1" => "XP",
            "NT 5.2" => "2003",
            "NT 6.0" => "Vista",
            "NT 6.1" => "7",
            "NT 6.2" => "8",
            "NT 6.3" => "8.1",
            "NT 10.0" => "10",
            other => other,
        };
        return ("Windows", known.to_owned());
    }
    if is_firefox_on_ipad(source) {
        static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Version/([0-9][0-9.]+)").unwrap());
        return ("iOS", VERSION.captures(source).map(|found| found[1].to_owned()).unwrap_or_default());
    }
    let dots = |version: String| version.replace(['_', ' ', '\t'], ".");
    if has(source, "macintosh") {
        return ("macOS", dots(first(source, r"mac os x (\d+(\.?_?\d+)+)")));
    }
    if has(source, "ipod|iphone|ipad") {
        let version = dots(first(source, r"os (\d+([_\s]\d+)*) like mac os x"));
        // Since iOS 26 this version stays at 18, but Safari still says the real one.
        let safari = first(source, r"version/(\d+(\.\d+)*) mobile/\w+ safari/");
        let major = safari.split('.').next().and_then(|major| major.parse::<u32>().ok());
        let frozen = version == "18" || version.starts_with("18.");
        return ("iOS", if frozen && major.is_some_and(|major| major >= 26) { safari } else { version });
    }
    if has(source, "OpenHarmony") {
        return ("HarmonyOS", first(source, r"OpenHarmony\s+(\d+(\.\d+)*)"));
    }
    if is_android(source) {
        return ("Android", first(source, r"android[\s/-](\d+(\.\d+)*)"));
    }
    if has(source, "(web|hpw)[o0]s") {
        return ("WebOS", first(source, r"(?:web|hpw)[o0]s/(\d+(\.\d+)*)"));
    }
    if has(source, r"blackberry|\bbb\d+|rim\stablet") {
        let patterns = [r"rim\stablet\sos\s(\d+(\.\d+)*)", r"blackberry\d+/(\d+([_\s]\d+)*)", r"\bbb(\d+)"];
        return ("BlackBerry", patterns.iter().map(|pattern| first(source, pattern)).find(|version| !version.is_empty()).unwrap_or_default());
    }
    if has(source, "bada") {
        return ("Bada", first(source, r"bada/(\d+(\.\d+)*)"));
    }
    if has(source, "tizen") {
        return ("Tizen", first(source, r"tizen[/\s](\d+(\.\d+)*)"));
    }
    if has(source, "linux") {
        return ("Linux", String::new());
    }
    if source.contains("CrOS") {
        return ("Chrome OS", String::new());
    }
    if source.contains("PlayStation 4") {
        return ("PlayStation 4", first(source, r"PlayStation 4[/\s](\d+(\.\d+)*)"));
    }
    ("", String::new())
}

fn engine(source: &str, browser: &str) -> (&'static str, String) {
    let webkit = || ("WebKit", first(source, r"webkit/(\d+(\.?_?\d+)+)"));
    if browser == "Microsoft Edge" {
        if has(source, r"\sedgios/") {
            webkit()
        } else if has(source, r"\sedga?/") {
            ("Blink", String::new())
        } else {
            ("EdgeHTML", first(source, r"edge/(\d+(\.?_?\d+)+)"))
        }
    } else if browser == "Ladybird" {
        ("LibWeb", String::new())
    } else if has(source, "trident") {
        ("Trident", first(source, r"trident/(\d+(\.?_?\d+)+)"))
    } else if has(source, "presto") {
        ("Presto", first(source, r"presto/(\d+(\.?_?\d+)+)"))
    } else if has(source, "gecko") && !has(source, "like gecko") {
        // Its version is always the same date.
        ("Gecko", String::new())
    } else if has(source, r"(apple)?webkit/537\.36") {
        ("Blink", String::new())
    } else if has(source, "webkit") {
        webkit()
    } else {
        ("", String::new())
    }
}

const BOTS: &[&str] = &[
    "googlebot",
    "linespider",
    "amazonbot",
    "gptbot",
    "chatgpt-user",
    "oai-searchbot",
    "baiduspider",
    "bingbot",
    "duckduckbot",
    "claudebot|claude-web|claude-user|claude-searchbot",
    "omgilibot|webzio-extended",
    "diffbot",
    "perplexitybot",
    "perplexity-user",
    "youbot",
    "ia_archiver",
    "meta-webindexer|meta-externalads|meta-externalagent|meta-externalfetcher",
    "facebookexternalhit|facebookcatalog",
    "slackbot|slack-imgproxy",
    "yahoo",
    "yandexbot|yandexmobilebot",
    "pingdom",
];

const COMPUTER: &str = "Computadora";
const PHONE: &str = "Teléfono";
const TABLET: &str = "Tableta";
const TELEVISION: &str = "Televisor";
const BOT: &str = "Programa automático";

/// Type of device and its maker with the model, or "" for each one unknown.
fn platform(source: &str, browser: &str, system: &str, version: &str) -> (&'static str, String) {
    let only = |kind| (kind, String::new());
    let made = |kind, maker: &str| (kind, maker.to_owned());
    let has = |pattern| has(source, pattern);
    if BOTS.iter().any(|&bot| has(bot)) {
        return only(BOT);
    }
    if has("huawei") {
        return made(PHONE, if has("can-l01") { "Huawei Nova" } else { "Huawei" });
    }
    if has(r"nexus\s*(?:7|8|9|10)") {
        return made(TABLET, "Nexus");
    }
    if has("ipad") || is_firefox_on_ipad(source) {
        return made(TABLET, "Apple iPad");
    }
    if has("kftt build") {
        return made(TABLET, "Amazon Kindle Fire HD 7");
    }
    if has("silk") {
        return made(TABLET, "Amazon");
    }
    let lower = source.to_ascii_lowercase();
    if lower.match_indices("tablet").any(|(at, _)| !lower[at..].starts_with("tablet pc")) {
        return only(TABLET);
    }
    if has("ipod|iphone") && !has("like (ipod|iphone)") {
        return (PHONE, format!("Apple {}", first(source, "(ipod|iphone)")));
    }
    if has(r"nexus\s*[0-6]|galaxy nexus") {
        return made(PHONE, "Nexus");
    }
    if has("nokia") {
        return (PHONE, format!("Nokia {}", first(source, r"Nokia\s+([0-9]+(\.[0-9]+)?)")).trim_end().to_owned());
    }
    if has("[^-]mobi") {
        return only(PHONE);
    }
    match browser {
        "BlackBerry" => return made(PHONE, "BlackBerry"),
        "Bada" => return only(PHONE),
        _ => {}
    }
    match system {
        "Android" => only(if version.split('.').next().and_then(|major| major.parse().ok()).unwrap_or(0) >= 3 { TABLET } else { PHONE }),
        _ if has("smart-?tv|netcast") => only(TELEVISION),
        "macOS" => made(COMPUTER, "Apple"),
        "Windows" | "Linux" | "Chrome OS" => only(COMPUTER),
        "PlayStation 4" | "Roku" => only(TELEVISION),
        _ => only(""),
    }
}

const ARCHITECTURES: [(&str, &str); 4] = [
    (r"\b(?:x86_64|x64|win64|wow64|amd64)\b", "x86 de 64 bits"),
    (r"\b(?:aarch64|arm64|armv8\w*)\b", "ARM de 64 bits"),
    (r"\barmv?[67]\w*\b", "ARM de 32 bits"),
    (r"\bi[3-6]86\b", "x86 de 32 bits"),
];

fn join(parts: &[&str]) -> Option<String> {
    let parts: Vec<_> = parts.iter().copied().filter(|part| !part.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn parse_user_agent(text: &str) -> UserAgent {
    static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^user-agent:[\s\x{feff}]*").unwrap());
    // Command line tools and libraries: "curl/8.5.0".
    static PRODUCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([0-9A-Za-z_.+-]+)/([0-9][0-9A-Za-z_.]*)").unwrap());
    // "Linux; Android 14; Pixel 8 Build/AP1A": the model goes after the version.
    static MODEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)Android [0-9.]+;\s*(?:[a-z]{2}-[a-z]{2};\s*)?([^;)]+?)(?:\s+Build/[^;)]*)?(?:;\s*wv)?\)").unwrap());

    let source = HEADER.replace(js::trim(text), "").into_owned();
    let has = |pattern| has(&source, pattern);
    let (browser_name, browser_version) = browser(&source);
    let (engine_name, engine_version) = engine(&source, &browser_name);
    let (system_name, system_version) = system(&source);
    let (kind, maker) = platform(&source, &browser_name, system_name, &system_version);

    let mut name = join(&[&browser_name, &browser_version]);
    if name.is_none() {
        name = PRODUCT.captures(&source).filter(|found| &found[1] != "Mozilla").map(|found| format!("{} {}", &found[1], &found[2]));
    }
    static WEB_VIEW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";\s*wv\)").unwrap());
    if WEB_VIEW.is_match(&source) {
        name = Some(format!("{} (WebView, dentro de una app)", name.unwrap_or_else(|| "Navegador".into())));
    }
    let is_bot = kind == BOT || has(r"\b\w*(?:bot|crawler|spider|slurp)\b");
    let model = MODEL.captures(&source).map(|found| found[1].to_owned()).filter(|model| model != "K").unwrap_or_default();
    let shown = |text: &str| if text.is_empty() { String::new() } else { format!("({text})") };

    let mut cautions = Vec::new();
    if source.contains("Windows NT 10.0") {
        cautions.push("Windows 11 también dice «Windows NT 10.0»: no se pueden distinguir");
    }
    if source.contains("Mac OS X 10_15_7") || source.contains("Mac OS X 10.15.7") {
        cautions.push("macOS dice «10_15_7» también en versiones más nuevas, y «Intel» también en equipos con Apple Silicon");
    }
    if source.contains("Android 10; K)") {
        cautions.push("Chrome dice «Android 10; K» en cualquier teléfono para no revelar el modelo ni la versión");
    }
    static ROUNDED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:Chrome|Edg|OPR)/[0-9]+\.0\.0\.0").unwrap());
    if ROUNDED.is_match(&source) {
        cautions.push("El navegador oculta su versión exacta: solo es real el primer número");
    }
    static DESKTOP_SAFARI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Version/[0-9.]+ Safari").unwrap());
    if DESKTOP_SAFARI.is_match(&source) && source.contains("Macintosh") {
        cautions.push("Un iPad con la vista de escritorio se identifica como Mac");
    }
    if is_bot {
        cautions.push("Cualquiera puede decir que es un buscador; para confirmarlo hay que comprobar su dirección IP");
    }
    UserAgent {
        browser: name,
        engine: join(&[engine_name, &engine_version]),
        system: join(&[system_name, &system_version]),
        device: if is_bot { Some(BOT.into()) } else { join(&[kind, &shown(&maker), &shown(&model)]) },
        architecture: if source.contains("Macintosh") { None } else { ARCHITECTURES.iter().find(|(pattern, _)| has(pattern)).map(|(_, name)| *name) },
        is_bot,
        cautions,
    }
}

const EXAMPLE: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

pub fn show(ui: &mut Ui) {
    if ui.clicked("example") {
        ui.set_text("source", EXAMPLE);
    }
    ui.panel("source", "User-Agent").lines(4).placeholder("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 …");
    let source = ui.text("source");
    if js::is_blank(&source) {
        ui.flow(|ui| {
            ui.button("example", "Usar un ejemplo", "");
        });
    } else {
        let agent = parse_user_agent(&source);
        let rows = [
            ("Navegador o programa", agent.browser),
            ("Motor", agent.engine),
            ("Sistema", agent.system),
            ("Dispositivo", agent.device),
            ("Arquitectura", agent.architecture.map(str::to_owned)),
        ];
        let rows = rows.map(|(name, value)| {
            let value = value.map_or_else(|| Cell::new("no lo dice").tone(Tone::Muted), Cell::new);
            Row::from(vec![Cell::new(name).tone(Tone::Muted), value])
        });
        ui.table("parts", &[], &[165.0, 1.0], rows.into());
        ui.warnings(agent.cautions.into_iter().map(str::to_owned).collect());
    }
    ui.note("Es una estimación: el User-Agent lo escribe el propio cliente, puede ser falso y los navegadores ocultan parte de los datos. No lo uses para decidir permisos ni qué funciones hay disponibles.");
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEBKIT: &str = "AppleWebKit/537.36 (KHTML, like Gecko)";

    #[test]
    fn reads_browsers() {
        for (source, browser, system, device, architecture, cautions) in [
            (
                format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) {WEBKIT} Chrome/130.0.0.0 Safari/537.36 Edg/130.0.0.0"),
                "Microsoft Edge 130.0.0.0",
                "Windows 10",
                "Computadora",
                Some("x86 de 64 bits"),
                2,
            ),
            (
                "Mozilla/5.0 (X11; Ubuntu; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0".into(),
                "Firefox 132.0",
                "Linux",
                "Computadora",
                Some("x86 de 64 bits"),
                0,
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1".into(),
                "Safari 18.1",
                "iOS 18.1",
                "Teléfono (Apple iPhone)",
                None,
                0,
            ),
            (
                format!("Mozilla/5.0 (Linux; Android 14; Pixel 8 Build/AP1A; wv) {WEBKIT} Version/4.0 Chrome/130.0.6723.58 Mobile Safari/537.36"),
                "Chrome 130.0.6723.58 (WebView, dentro de una app)",
                "Android 14",
                "Teléfono (Pixel 8)",
                None,
                0,
            ),
            (format!("Mozilla/5.0 (Linux; Android 10; K) {WEBKIT} Chrome/130.0.0.0 Mobile Safari/537.36"), "Chrome 130.0.0.0", "Android 10", "Teléfono", None, 2),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Safari/605.1.15".into(),
                "Safari 17.4",
                "macOS 10.15.7",
                "Computadora (Apple)",
                None,
                2,
            ),
        ] {
            let agent = parse_user_agent(&source);
            assert_eq!(agent.browser.as_deref(), Some(browser));
            assert_eq!(agent.system.as_deref(), Some(system));
            assert_eq!(agent.device.as_deref(), Some(device));
            assert_eq!(agent.architecture, architecture);
            assert_eq!(agent.cautions.len(), cautions);
            assert!(!agent.is_bot);
        }
    }

    #[test]
    fn recognizes_bots_and_command_line_tools() {
        let google = parse_user_agent("Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)");
        assert_eq!((google.browser.as_deref(), google.is_bot, google.device.as_deref()), (Some("Googlebot 2.1"), true, Some("Programa automático")));
        let crawler = parse_user_agent("MiCrawler/1.0");
        assert_eq!((crawler.browser.as_deref(), crawler.is_bot), (Some("MiCrawler 1.0"), true));
        let curl = parse_user_agent("User-Agent: curl/8.5.0");
        assert_eq!((curl.browser.as_deref(), curl.system, curl.is_bot), (Some("curl 8.5.0"), None, false));
    }

    #[test]
    fn says_nothing_when_there_is_nothing_to_say() {
        for source in ["hola", "Mozilla/5.0", "()[]{}\\"] {
            assert_eq!(parse_user_agent(source), UserAgent::default(), "{source}");
        }
    }

    #[test]
    fn every_rule_is_a_valid_pattern() {
        for (test, _, versions) in BROWSERS {
            pattern(test);
            versions.iter().for_each(|text| drop(pattern(text)));
        }
    }
}
