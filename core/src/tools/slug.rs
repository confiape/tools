use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::js;
use crate::text::remove_accents;
use crate::ui::Ui;

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub separator: char,
    pub lowercase: bool,
    /// Keeps letters of other alphabets. Otherwise only a-z and 0-9 remain.
    pub unicode: bool,
    /// Repeated slugs get a number, so each can be a file name or an id.
    pub unique: bool,
    /// Longest slug, cut between words when possible. 0 for no limit.
    pub max_length: usize,
}

pub fn slugify(text: &str, options: Options) -> String {
    static APOSTROPHE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{L})['’](\p{L})").unwrap());
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{M}\p{N}]+").unwrap());
    // "l'eau" and "100%" lose the sign without leaving a gap.
    let plain = remove_accents(text);
    let plain = APOSTROPHE.replace_all(&plain, "$1$2");
    let plain = APOSTROPHE.replace_all(&plain, "$1$2").replace('&', " y ");
    let words: Vec<&str> = if options.unicode {
        WORDS.find_iter(&plain).map(|word| word.as_str()).collect()
    } else {
        plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect()
    };
    let slug = words.join(&options.separator.to_string());
    let slug = if options.lowercase { slug.to_lowercase() } else { slug };
    if options.max_length == 0 || slug.chars().count() <= options.max_length {
        return slug;
    }
    match js::head(&slug, options.max_length + 1).rfind(options.separator) {
        Some(last) if last > 0 => slug[..last].to_owned(),
        _ => js::head(&slug, options.max_length).to_owned(),
    }
}

pub fn slugify_lines(text: &str, options: Options) -> Vec<String> {
    let mut used = HashSet::new();
    let slugs = js::lines(text).into_iter().map(|line| {
        let slug = slugify(line, options);
        if slug.is_empty() || !options.unique {
            return slug;
        }
        let mut name = slug.clone();
        let mut number = 2;
        while !used.insert(name.clone()) {
            name = format!("{slug}{}{number}", options.separator);
            number += 1;
        }
        name
    });
    slugs.collect()
}

pub fn show(ui: &mut Ui) {
    let options = ui.flow(|ui| {
        let separator = ['-', '_'][ui.labelled("separator", "Separador", &["guion -", "guion bajo _"])];
        let lowercase = ui.check("lowercase", "Minúsculas", true);
        let unicode = ui.check("unicode", "Conservar otros alfabetos", false);
        let unique = ui.check("unique", "Numerar los repetidos", false);
        ui.input("limit", "Largo máximo", 110).placeholder("sin límite");
        let limit = ui.text("limit");
        let limit = js::trim(&limit);
        let max_length = if limit.len() <= 4 { limit.parse().unwrap_or(0) } else { 0 };
        Options { separator, lowercase, unicode, unique, max_length }
    });
    let source = ui.text("source");
    let slugs = slugify_lines(&source, options);
    let lost = js::lines(&source).iter().zip(&slugs).any(|(line, slug)| slug.is_empty() && !js::is_blank(line));
    ui.split(|ui| {
        ui.panel("source", "Títulos, uno por línea").lines(8).placeholder("¿Qué hay de nuevo en 2026?");
        ui.output("Slug", slugs.join("\n")).lines(8);
    });
    if lost {
        ui.note("Alguna línea no tiene letras sin acento ni números, por eso su slug quedó vacío. Prueba con «Conservar otros alfabetos».");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: Options = Options { separator: '-', lowercase: true, unicode: false, unique: false, max_length: 0 };

    #[test]
    fn converts_titles() {
        for (text, slug) in [
            ("¡Hola, Mundo!", "hola-mundo"),
            ("Año nuevo: ¿qué hacer?", "ano-nuevo-que-hacer"),
            ("  --Pingüino & Ñandú--  ", "pinguino-y-nandu"),
            ("Straße nach Łódź", "strasse-nach-lodz"),
            ("C++ 17/20 (v1.2)", "c-17-20-v1-2"),
            ("l'eau d’or", "leau-dor"),
            ("🚀", ""),
            ("", ""),
            ("a\u{301}rbol", "arbol"),
        ] {
            assert_eq!(slugify(text, OPTIONS), slug, "{text}");
        }
    }

    #[test]
    fn follows_the_options() {
        assert_eq!(slugify("Hola Mundo", Options { separator: '_', lowercase: false, ..OPTIONS }), "Hola_Mundo");
        assert_eq!(slugify("Привет мир", OPTIONS), "");
        assert_eq!(slugify("Привет, мир й", Options { unicode: true, ..OPTIONS }), "привет-мир-й");
    }

    #[test]
    fn cuts_between_words() {
        for (text, max_length, slug) in [("uno dos tres", 7, "uno-dos"), ("uno dos tres", 9, "uno-dos"), ("larguisimo", 5, "largu"), ("uno dos", 7, "uno-dos")] {
            assert_eq!(slugify(text, Options { max_length, ..OPTIONS }), slug);
        }
    }

    #[test]
    fn makes_one_slug_per_line() {
        assert_eq!(slugify_lines("A\nb c\n\na\nA-2", Options { unique: true, ..OPTIONS }), ["a", "b-c", "", "a-2", "a-2-2"]);
        assert_eq!(slugify_lines("A\na", OPTIONS), ["a", "a"]);
    }
}
