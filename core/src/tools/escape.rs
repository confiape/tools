use std::sync::LazyLock;

use regex::Regex;

use crate::ui::Ui;
use crate::{Error, Result, js, json, shell};

/// `quotes`: with the surrounding double quotes. `ascii`: \uXXXX for everything else.
pub fn escape_json(text: &str, quotes: bool, ascii: bool) -> String {
    let mut out = json::quote(text);
    if ascii {
        let mut plain = String::with_capacity(out.len());
        for c in out.chars() {
            if c < '\x7f' {
                plain.push(c);
            } else {
                c.encode_utf16(&mut [0; 2]).iter().for_each(|unit| plain.push_str(&format!("\\u{unit:04x}")));
            }
        }
        out = plain;
    }
    if quotes { out } else { out[1..out.len() - 1].to_owned() }
}

/// Accepts the string with or without its quotes.
pub fn unescape_json(source: &str) -> Result<String> {
    static ESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)\\(u[0-9a-fA-F]{4}|.?)|""#).unwrap());
    let trimmed = js::trim(source);
    let inside = trimmed.strip_prefix('"').and_then(|rest| rest.strip_suffix('"'));
    // The last quote closes the string only if it is not escaped.
    let quoted = inside.filter(|body| (body.len() - body.trim_end_matches('\\').len()).is_multiple_of(2));
    let body = quoted.unwrap_or(source);
    let start = if quoted.is_some() { source.find('"').unwrap_or(0) + 1 } else { 0 };
    for found in ESCAPE.captures_iter(body) {
        let at = start + found.get(0).map_or(0, |whole| whole.start());
        match found.get(1).map(|escape| escape.as_str()) {
            None => return Err(Error::at("comillas sin escapar dentro del texto", source, at)),
            Some("u") => return Err(Error::at("\\u necesita 4 dígitos hexadecimales", source, at)),
            Some(escape) if escape.starts_with('u') || matches!(escape, "\"" | "\\" | "/" | "b" | "f" | "n" | "r" | "t") => {}
            Some(_) => return Err(Error::at("secuencia de escape no válida en JSON", source, at)),
        }
    }
    // Line breaks and tabs are not valid inside JSON, but are harmless in pasted text.
    let mut valid = String::with_capacity(body.len() + 2);
    valid.push('"');
    for c in body.chars() {
        if c < ' ' { valid.push_str(&format!("\\u{:04x}", c as u32)) } else { valid.push(c) }
    }
    valid.push('"');
    Ok(json::unquote(&valid))
}

/// Backslashes are plain text in standard SQL, but escapes in MySQL and MariaDB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Standard,
    Mysql,
}

/// SQL string literal, with its quotes.
pub fn escape_sql(text: &str, dialect: Dialect) -> Result<String> {
    if dialect == Dialect::Standard {
        if text.contains('\0') {
            return Err(Error::new("El carácter nulo (U+0000) no se puede escribir en un literal de SQL estándar"));
        }
        return Ok(format!("'{}'", text.replace('\'', "''")));
    }
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("''"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            '\x1a' => out.push_str("\\Z"),
            _ => out.push(c),
        }
    }
    out.push('\'');
    Ok(out)
}

pub fn unescape_sql(source: &str, dialect: Dialect) -> Result<String> {
    // N'…' (SQL Server) is the same text. E'…' (PostgreSQL) has backslash escapes.
    static LITERAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)^(?:N|_utf8(?:mb4)?\s*)?'(.*)'$").unwrap());
    let found = LITERAL.captures(js::trim(source));
    let found = found.ok_or_else(|| Error::new("Debe ser un literal de SQL entre comillas simples: 'texto'"))?;
    let body = &found[1];
    let start = source.find('\'').unwrap_or(0) + 1;
    let broken = |at: usize| Error::at("comilla simple sin duplicar dentro del literal", source, start + at);
    let mut out = String::with_capacity(body.len());
    let mut chars = body.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\'' => {
                chars.next_if(|&(_, next)| next == '\'').ok_or_else(|| broken(at))?;
                out.push('\'');
            }
            '\\' if dialect == Dialect::Mysql => match chars.next().ok_or_else(|| broken(at))?.1 {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\x08'),
                '0' => out.push('\0'),
                'Z' => out.push('\x1a'),
                // \% and \_ keep their backslash outside LIKE, as MySQL does.
                like @ ('%' | '_') => out.extend(['\\', like]),
                same => out.push(same),
            },
            _ => out.push(c),
        }
    }
    Ok(out)
}

/// One quoted argument for the whole text, or one for each line.
pub fn escape_shell(text: &str, per_line: bool) -> Result<String> {
    if !per_line {
        return shell::quote(text);
    }
    Ok(text.split('\n').filter(|line| !line.is_empty()).map(shell::quote).collect::<Result<Vec<_>>>()?.join(" "))
}

pub fn unescape_shell(source: &str) -> Result<(String, Vec<String>)> {
    let shell::Command { words, mut warnings } = shell::split(source)?;
    if words.len() > 1 {
        warnings.push(format!("Hay {} argumentos: se muestra uno por línea", words.len()));
    }
    Ok((words.join("\n"), warnings))
}

pub fn show(ui: &mut Ui) {
    let mut quotes = false;
    let mut ascii = false;
    let mut per_line = false;
    let mut dialect = Dialect::Standard;
    let (target, escaping) = ui.flow(|ui| {
        let target = ui.segmented("target", "Para", &["JSON", "SQL", "Shell"]);
        let escaping = ui.segmented("action", "Acción", &["Escapar", "Interpretar"]) == 0;
        match target {
            1 => dialect = [Dialect::Standard, Dialect::Mysql][ui.segmented("dialect", "Dialecto", &["Estándar", "MySQL"])],
            0 if escaping => {
                quotes = ui.check("quotes", "Con comillas", true);
                ascii = ui.check("ascii", "Solo ASCII", false);
            }
            2 if escaping => per_line = ui.check("per-line", "Un argumento por línea", false),
            _ => {}
        }
        (target, escaping)
    });
    let source = ui.text("source");
    let result = if source.is_empty() {
        Ok((String::new(), Vec::new()))
    } else {
        let plain = |text| (text, Vec::new());
        match (target, escaping) {
            (0, true) => Ok(plain(escape_json(&source, quotes, ascii))),
            (0, false) => unescape_json(&source).map(plain),
            (1, true) => escape_sql(&source, dialect).map(plain),
            (1, false) => unescape_sql(&source, dialect).map(plain),
            (_, true) => escape_shell(&source, per_line).map(plain),
            (_, false) => unescape_shell(&source),
        }
    };
    let invalid = result.is_err();
    let output = match result {
        Ok((text, warnings)) => {
            ui.warnings(warnings);
            text
        }
        Err(error) => {
            ui.error(&error, "source");
            String::new()
        }
    };
    let example = if escaping { "Texto tal cual" } else { ["Ella dijo \\\"hola\\\"\\n", "'O''Brien'", "'it'\\''s'"][target] };
    ui.split(|ui| {
        ui.panel("source", "Entrada").invalid(invalid).placeholder(example);
        ui.output("Resultado", output);
    });
    ui.note(match target {
        1 => "Úsalo para pegar un valor en una consola. En el código, usa consultas con parámetros: escapar a mano no protege bien de la inyección de SQL. «Estándar» sirve para PostgreSQL, SQLite, SQL Server y Oracle.",
        2 => "Para sh, bash, zsh y otros shells POSIX; no para cmd ni PowerShell. Los caracteres de control se escriben con printf, porque la terminal podría ejecutarlos al pegar. Si un argumento empieza por «-», pon -- antes para que no se lea como opción.",
        _ => "Funciona también con cadenas de JavaScript y de otros lenguajes que usan los mismos escapes.",
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: [&str; 10] =
        ["", "simple", "\"comillas\" y 'simples'", "a\\b\\", "línea 1\nlínea 2\r\n\tfin", "ñ🚀\u{2028}\x01", "''", "\\\"", "\\n literal", "100% _x_"];

    #[test]
    fn json_round_trips_with_and_without_quotes() {
        for text in SAMPLES {
            for (quotes, ascii) in [(true, true), (true, false), (false, true), (false, false)] {
                assert_eq!(unescape_json(&escape_json(text, quotes, ascii)).unwrap(), text);
            }
        }
        assert_eq!(escape_json("ñ🚀", false, true), "\\u00f1\\ud83d\\ude80");
    }

    #[test]
    fn json_reports_what_is_not_valid() {
        for (source, message) in [
            ("a\\qb", "Línea 1, columna 2: secuencia de escape"),
            ("\\u12G4", "4 dígitos"),
            ("fin\\", "secuencia de escape"),
            ("a \"b\" c", "Línea 1, columna 3: comillas sin escapar"),
            ("\"a\" \"b\"", "comillas sin escapar"),
        ] {
            assert!(unescape_json(source).unwrap_err().message.contains(message), "{source}");
        }
        assert_eq!(unescape_json("a\nb\\tc").unwrap(), "a\nb\tc");
    }

    #[test]
    fn sql_escapes_for_each_dialect() {
        assert_eq!(escape_sql("O'Brien \\ x", Dialect::Standard).unwrap(), "'O''Brien \\ x'");
        assert_eq!(escape_sql("O'Brien \\ x\n", Dialect::Mysql).unwrap(), "'O''Brien \\\\ x\\n'");
        assert!(escape_sql("a\0", Dialect::Standard).unwrap_err().message.contains("nulo"));
    }

    #[test]
    fn sql_round_trips() {
        for text in SAMPLES {
            for dialect in [Dialect::Standard, Dialect::Mysql] {
                assert_eq!(unescape_sql(&escape_sql(text, dialect).unwrap(), dialect).unwrap(), text);
            }
        }
        assert_eq!(unescape_sql(" N'x' ", Dialect::Standard).unwrap(), "x");
        assert_eq!(unescape_sql("'a\\%\\'b'", Dialect::Mysql).unwrap(), "a\\%'b");
    }

    #[test]
    fn sql_rejects_broken_literals() {
        assert!(unescape_sql("abc", Dialect::Standard).unwrap_err().message.contains("comillas simples"));
        for dialect in [Dialect::Standard, Dialect::Mysql] {
            assert!(unescape_sql("'a'b'", dialect).unwrap_err().message.contains("Línea 1, columna 3"));
        }
    }

    #[test]
    fn shell_writes_one_argument_or_one_per_line() {
        assert_eq!(escape_shell("it's\nok", false).unwrap(), "'it'\\''s\nok'");
        assert_eq!(escape_shell("a b\n\nc", true).unwrap(), "'a b' 'c'");
    }

    #[test]
    fn shell_reads_arguments_back() {
        for text in SAMPLES.into_iter().filter(|text| !text.contains(['\x01', '\t', '\r'])) {
            assert_eq!(unescape_shell(&escape_shell(text, false).unwrap()).unwrap().0, text);
        }
        let (text, warnings) = unescape_shell("a 'b c'").unwrap();
        assert_eq!(text, "a\nb c");
        assert!(warnings[0].contains("2 argumentos"));
        assert_eq!(unescape_shell("\"$HOME\"").unwrap().1.len(), 1);
    }
}
