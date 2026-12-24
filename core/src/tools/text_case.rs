use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::text::remove_accents;
use crate::ui::{Cell, Tone, Ui};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// "año" becomes "ano" in the styles meant for code.
    pub remove_accents: bool,
    /// Starts a new word between letters and digits: "item2" becomes "item 2".
    pub split_digits: bool,
}

/// Splits names in any style into words: "parseHTTPResponse_v2" gives
/// parse, HTTP, Response, v2.
pub fn split_words(text: &str, split_digits: bool) -> Vec<String> {
    static APOSTROPHE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{L})['’](\p{L})").unwrap());
    static LOWER_UPPER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\p{Ll}\p{N}])(\p{Lu})").unwrap());
    static ACRONYM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{Lu})(\p{Lu}\p{M}*\p{Ll})").unwrap());
    static LETTER_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{L}\p{M}*)(\p{N})").unwrap());
    static DIGIT_LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{N})(\p{L})").unwrap());
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}]+").unwrap());

    // Apostrophes belong to the word: don't, l'eau. Twice, as in "a'b'c" the
    // matches share a letter.
    let spaced = APOSTROPHE.replace_all(text, "$1$2");
    let spaced = APOSTROPHE.replace_all(&spaced, "$1$2");
    // userName, but also the end of an acronym: HTTPServer.
    let spaced = LOWER_UPPER.replace_all(&spaced, "$1 $2");
    let mut spaced = ACRONYM.replace_all(&spaced, "$1 $2").into_owned();
    if split_digits {
        spaced = LETTER_DIGIT.replace_all(&spaced, "$1 $2").into_owned();
        spaced = DIGIT_LETTER.replace_all(&spaced, "$1 $2").into_owned();
    }
    WORDS.find_iter(&spaced).map(|word| word.as_str().to_owned()).collect()
}

fn capitalize(word: &str) -> String {
    let lower = word.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars.by_ref()).collect()).unwrap_or_default()
}

/// Small words that a title keeps in lower case, in Spanish and English.
const SMALL: &str = " a al ante con de del e el en la las lo los o para por sin sobre u un una y an and as at but by for in nor of on or the to ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Camel,
    Pascal,
    Snake,
    Constant,
    Kebab,
    Train,
    Dot,
    Path,
    Lower,
    Upper,
    Sentence,
    Title,
    Capitals,
    Invert,
}

/// Code styles join words; text styles keep spaces and punctuation.
pub const GROUPS: [(&str, &[(Style, &str)]); 2] = [
    (
        "Para código",
        &[
            (Style::Camel, "camelCase"),
            (Style::Pascal, "PascalCase"),
            (Style::Snake, "snake_case"),
            (Style::Constant, "CONSTANT_CASE"),
            (Style::Kebab, "kebab-case"),
            (Style::Train, "Train-Case"),
            (Style::Dot, "dot.case"),
            (Style::Path, "path/case"),
        ],
    ),
    (
        "Para texto",
        &[
            (Style::Lower, "minúsculas"),
            (Style::Upper, "MAYÚSCULAS"),
            (Style::Sentence, "Tipo oración"),
            (Style::Title, "Tipo Título"),
            (Style::Capitals, "Cada Palabra"),
            (Style::Invert, "iNVERTIR"),
        ],
    ),
];

fn convert_line(line: &str, style: Style, options: Options) -> String {
    static SENTENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"((?:^|[.!?…][\s\x{feff}]+)[^\p{L}\p{N}]*)(\p{L})").unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}]+(?:['’][\p{L}\p{M}]+)*").unwrap());
    let words = || {
        if options.remove_accents { split_words(&remove_accents(line), options.split_digits) } else { split_words(line, options.split_digits) }
    };
    let capitalized = || words().iter().map(|word| capitalize(word)).collect::<Vec<_>>();
    match style {
        Style::Camel => words().iter().enumerate().map(|(i, word)| if i == 0 { word.to_lowercase() } else { capitalize(word) }).collect(),
        Style::Pascal => capitalized().concat(),
        Style::Snake => words().join("_").to_lowercase(),
        Style::Constant => words().join("_").to_uppercase(),
        Style::Kebab => words().join("-").to_lowercase(),
        Style::Train => capitalized().join("-"),
        Style::Dot => words().join(".").to_lowercase(),
        Style::Path => words().join("/").to_lowercase(),
        Style::Lower => line.to_lowercase(),
        Style::Upper => line.to_uppercase(),
        Style::Sentence => SENTENCE.replace_all(&line.to_lowercase(), |found: &Captures| format!("{}{}", &found[1], found[2].to_uppercase())).into_owned(),
        Style::Title => {
            let mut first = true;
            let title = WORD.replace_all(line, |found: &Captures| {
                let lower = found[0].to_lowercase();
                let small = !first && SMALL.contains(&format!(" {lower} "));
                first = false;
                if small { lower } else { capitalize(&found[0]) }
            });
            title.into_owned()
        }
        Style::Capitals => WORD.replace_all(line, |found: &Captures| capitalize(&found[0])).into_owned(),
        Style::Invert => line.chars().map(|c| if c.to_uppercase().eq([c]) { c.to_lowercase().to_string() } else { c.to_uppercase().to_string() }).collect(),
    }
}

/// Converts each line on its own.
pub fn convert_case(text: &str, style: Style, options: Options) -> String {
    text.split('\n').map(|line| convert_line(line, style, options)).collect::<Vec<_>>().join("\n")
}

pub fn show(ui: &mut Ui) {
    ui.panel("source", "Texto").lines(3).placeholder("parseHTTPResponse, nombre de usuario… Una por línea.");
    let options = ui.flow(|ui| Options {
        remove_accents: ui.check("accents", "Quitar acentos en los de código", true),
        split_digits: ui.check("digits", "Separar letras y números", false),
    });
    let source = ui.text("source");
    for (name, styles) in GROUPS {
        ui.heading(name);
        let rows = styles.iter().map(|&(style, name)| vec![Cell::new(name).tone(Tone::Muted), Cell { copy: true, ..Cell::mono(convert_case(&source, style, options)) }].into());
        let rows = rows.collect();
        ui.table(&format!("table:{name}"), &[], &[130.0, 1.0], rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    const OPTIONS: Options = Options { remove_accents: true, split_digits: false };

    fn to(style: Style, text: &str) -> String {
        convert_case(text, style, OPTIONS)
    }

    #[test]
    fn splits_words() {
        for (text, words) in [
            ("userName", "user Name"),
            ("parseHTTPResponse", "parse HTTP Response"),
            ("XMLHttpRequest", "XML Http Request"),
            ("user_name-with.dots/y espacios", "user name with dots y espacios"),
            ("__private__", "private"),
            ("utf8Decode", "utf8 Decode"),
            ("SHA256Hash", "SHA256 Hash"),
            ("ID", "ID"),
            ("año2024Ñandú", "año2024 Ñandú"),
            ("don't stop", "dont stop"),
            ("a'b'c", "abc"),
            ("", ""),
            ("¡!", ""),
        ] {
            assert_eq!(split_words(text, false).join(" "), words, "{text}");
        }
        assert_eq!(split_words("item2B", true), ["item", "2", "B"]);
    }

    #[test]
    fn converts_to_every_code_style() {
        let text = "Año del HTTPServer v2";
        let expected = [
            "anoDelHttpServerV2",
            "AnoDelHttpServerV2",
            "ano_del_http_server_v2",
            "ANO_DEL_HTTP_SERVER_V2",
            "ano-del-http-server-v2",
            "Ano-Del-Http-Server-V2",
            "ano.del.http.server.v2",
            "ano/del/http/server/v2",
        ];
        for (&(style, _), expected) in GROUPS[0].1.iter().zip(expected) {
            assert_eq!(to(style, text), expected);
        }
        assert_eq!(convert_case(text, Style::Snake, Options { remove_accents: false, ..OPTIONS }), "año_del_http_server_v2");
    }

    #[test]
    fn keeps_accents_and_punctuation_in_text_styles() {
        assert_eq!(to(Style::Upper, "¿qué? ñ"), "¿QUÉ? Ñ");
        assert_eq!(to(Style::Sentence, "HOLA. ¿QUÉ TAL? BIEN 3.5"), "Hola. ¿Qué tal? Bien 3.5");
        assert_eq!(to(Style::Title, "el señor de LOS anillos y el rey"), "El Señor de los Anillos y el Rey");
        assert_eq!(to(Style::Capitals, "el rey-mago don't"), "El Rey-Mago Don't");
        assert_eq!(to(Style::Invert, "Hola Ñu 1"), "hOLA ñU 1");
    }

    #[test]
    fn goes_back_and_forth_between_code_styles() {
        for &(style, name) in GROUPS[0].1 {
            assert_eq!(to(Style::Snake, &to(style, "parse http response")), "parse_http_response", "{name}");
        }
    }

    #[test]
    fn converts_line_by_line() {
        assert_eq!(to(Style::Camel, "foo bar\n\nbaz_qux"), "fooBar\n\nbazQux");
        let mut tool = Driver::new(show);
        tool.type_in("source", "foo bar");
        assert_eq!(tool.view.find("Para código").unwrap().kind, crate::ui::Kind::Heading);
        assert_eq!(tool.view.items().filter(|item| item.rows.len() == 8).count(), 1);
    }
}
