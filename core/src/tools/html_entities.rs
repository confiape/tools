use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::ui::Ui;

/// How much is written as an entity. Every style but the first also covers non-ASCII text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Only what is unsafe in markup.
    Minimal,
    /// By name when one exists.
    Named,
    Decimal,
    Hex,
}

struct Entity {
    /// Without "&". Some old ones also work without the final ";".
    name: &'static str,
    text: &'static str,
    /// The one used to write this text.
    preferred: bool,
}

/// The list of the HTML standard, sorted by name.
static ENTITIES: LazyLock<Vec<Entity>> = LazyLock::new(|| {
    let lines = include_str!("../../data/entities.txt").lines();
    let mut entities: Vec<Entity> = lines
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (name, text) = (parts.next()?, parts.next()?);
            let text = match text {
                "<LF>" => "\n",
                "<TAB>" => "\t",
                _ => text,
            };
            Some(Entity { name, text, preferred: parts.next().is_some() })
        })
        .collect();
    entities.sort_unstable_by_key(|entity| entity.name);
    entities
});

fn by_name(name: &str) -> Option<&'static str> {
    ENTITIES.binary_search_by_key(&name, |entity| entity.name).ok().map(|at| ENTITIES[at].text)
}

pub fn encode(text: &str, style: Style) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    // Entities by the text they stand for, longest first.
    let names = (style == Style::Named).then(|| {
        let mut names: Vec<(&str, &str)> = ENTITIES.iter().filter(|entity| entity.preferred).map(|entity| (entity.text, entity.name)).collect();
        names.sort_unstable();
        names
    });
    let name_of = |text: &str| names.as_ref().and_then(|names| names.binary_search_by_key(&text, |(text, _)| text).ok().map(|at| names[at].1));
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let unsafe_char = matches!(c, '&' | '<' | '>' | '"' | '\'');
        if let Some(&(next, second)) = chars.peek()
            && !second.is_ascii()
            && let Some(name) = name_of(&text[at..next + second.len_utf8()])
        {
            chars.next();
            out.push_str(&format!("&{name}"));
        } else if c.is_ascii() && !unsafe_char {
            out.push(c);
        } else {
            match style {
                Style::Minimal if unsafe_char => out.push_str(match c {
                    '&' => "&amp;",
                    '<' => "&lt;",
                    '>' => "&gt;",
                    '"' => "&quot;",
                    _ => "&#39;",
                }),
                Style::Minimal => out.push(c),
                Style::Hex => out.push_str(&format!("&#x{:X};", c as u32)),
                _ => match name_of(&text[at..at + c.len_utf8()]) {
                    Some(name) => out.push_str(&format!("&{name}")),
                    None => out.push_str(&format!("&#{};", c as u32)),
                },
            }
        }
    }
    out
}

/// Meaning of the numbers 128 to 159, which browsers read as Windows-1252.
const WINDOWS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

fn from_number(digits: &str, radix: u32) -> char {
    match u32::from_str_radix(digits, radix) {
        Ok(code @ 128..=159) => WINDOWS[code as usize - 128],
        Ok(0) | Err(_) => '\u{fffd}',
        Ok(code) => char::from_u32(code).unwrap_or('\u{fffd}'),
    }
}

/// Follows the HTML standard, so unknown entities are left untouched.
pub fn decode(text: &str) -> Cow<'_, str> {
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(?:#[xX]([0-9a-fA-F]+);?|#([0-9]+);?|([0-9A-Za-z]+;?))").unwrap());
    ENTITY.replace_all(text, |found: &Captures| {
        if let Some(digits) = found.get(1) {
            return from_number(digits.as_str(), 16).to_string();
        }
        if let Some(digits) = found.get(2) {
            return from_number(digits.as_str(), 10).to_string();
        }
        let name = &found[3];
        // Without ";", an old entity can be the beginning of a longer word.
        match (1..=name.len()).rev().find_map(|end| by_name(&name[..end]).map(|text| (text, end))) {
            Some((text, end)) => format!("{text}{}", &name[end..]),
            None => found[0].to_owned(),
        }
    })
}

pub fn show(ui: &mut Ui) {
    let (encoding, style) = ui.flow(|ui| {
        let encoding = ui.segmented("action", "Acción", &["Codificar", "Decodificar"]) == 0;
        let style = if encoding { ui.segmented("style", "Estilo", &["Solo < > & \" '", "Con nombre", "Decimal", "Hex"]) } else { 0 };
        (encoding, [Style::Minimal, Style::Named, Style::Decimal, Style::Hex][style])
    });
    let source = ui.text("source");
    ui.split(|ui| {
        ui.panel("source", "Entrada").placeholder(if encoding { "<b>Año</b>" } else { "&lt;b&gt;A&ntilde;o&lt;/b&gt;" });
        ui.output("Resultado", if encoding { encode(&source, style) } else { decode(&source).into_owned() });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "<a href=\"x\">Ñandú & 'té' © 🚀</a>";

    #[test]
    fn escapes_only_markup_in_minimal_mode() {
        assert_eq!(encode(SAMPLE, Style::Minimal), "&lt;a href=&quot;x&quot;&gt;Ñandú &amp; &#39;té&#39; © 🚀&lt;/a&gt;");
    }

    #[test]
    fn uses_names_when_they_exist() {
        assert_eq!(encode("ñ © € < 🚀 '", Style::Named), "&ntilde; &copy; &euro; &lt; &#128640; &apos;");
        assert_eq!(encode("a\n\u{a0}≂\u{338} ≂ xfj ñ\u{303}", Style::Named), "a\n&nbsp;&nesim; &esim; xfj &ntilde;&#771;");
    }

    #[test]
    fn uses_code_points_in_numeric_modes() {
        assert_eq!(encode("é🚀&a", Style::Decimal), "&#233;&#128640;&#38;a");
        assert_eq!(encode("é🚀&a", Style::Hex), "&#xE9;&#x1F680;&#x26;a");
    }

    #[test]
    fn round_trips_in_every_mode() {
        for style in [Style::Minimal, Style::Named, Style::Decimal, Style::Hex] {
            assert_eq!(decode(&encode(SAMPLE, style)), SAMPLE);
        }
    }

    #[test]
    fn decodes_named_and_numeric_entities() {
        assert_eq!(decode("&lt;p&gt; &aacute;&#241;&#xF1; &hellip; &#128640;"), "<p> áññ … 🚀");
        assert_eq!(decode("&amp;lt;"), "&lt;");
        assert_eq!(decode("&noexiste; a & b &#; &"), "&noexiste; a & b &#; &");
        assert_eq!(decode("&#x110000; &#0; &#150; &#65 &notit; &copy2020 &NewLine;"), "\u{fffd} \u{fffd} – A ¬it; ©2020 \n");
    }
}
