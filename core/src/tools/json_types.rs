//! Types for a JSON sample, written by the JavaScript library quicktype-core.

use std::sync::LazyLock;

use regex::Regex;

use crate::json::{self, MINIFIED};
use crate::script::{Argument, Library, Script};
use crate::ui::Ui;
use crate::warnings::Warnings;
use crate::{Error, Result, js};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    TypeScript,
    Rust,
    CSharp,
    Kotlin,
    Go,
}

#[derive(Debug, Default, Clone)]
pub struct Generated {
    pub code: String,
    pub warnings: Vec<String>,
}

impl Language {
    pub const ALL: [Self; 5] = [Self::TypeScript, Self::Rust, Self::CSharp, Self::Kotlin, Self::Go];

    /// Name in the script and options of the library.
    fn target(self, plain: bool) -> (&'static str, String) {
        match self {
            Self::TypeScript => ("typescript", r#"{"just-types":"true"}"#.into()),
            Self::Rust => ("rust", r#"{"leading-comments":"false"}"#.into()),
            Self::CSharp => ("csharp", format!(r#"{{"features":"attributes-only","just-types":"{plain}","namespace":"Modelos"}}"#)),
            Self::Kotlin => ("kotlin", format!(r#"{{"framework":"kotlinx","just-types":"{plain}","package":"modelos"}}"#)),
            Self::Go => ("go", r#"{"just-types-and-package":"true","package":"modelos"}"#.into()),
        }
    }

    /// Whether `plain` changes the result.
    fn has_plain_option(self) -> bool {
        matches!(self, Self::CSharp | Self::Kotlin)
    }
}

/// `plain` leaves out the attributes and code that read and write JSON.
pub fn generate_types(script: impl FnOnce() -> Result<Script>, source: &str, language: Language, name: &str, plain: bool) -> (Option<Script>, Result<Generated>) {
    let prepared = match prepare(source, name) {
        Ok(prepared) => prepared,
        Err(error) => return (None, Err(error)),
    };
    let script = match script() {
        Ok(script) => script,
        Err(error) => return (None, Err(error)),
    };
    let result = write(&script, prepared, language, plain);
    (Some(script), result)
}

struct Prepared {
    json: String,
    name: String,
    warnings: Warnings,
}

fn prepare(source: &str, name: &str) -> Result<Prepared> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}_][\p{L}\p{N}_]*$").unwrap());
    static NULL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":\s*null\b|[\[,]\s*null\b").unwrap());
    let mut warnings = Warnings::default();
    let root = json::without_duplicates(json::parse(source)?, &mut |path| {
        warnings.add("duplicates", format!("{path}: clave repetida, se usó el último valor"));
    });
    let name = js::trim(name);
    let name = if name.is_empty() { "Root" } else { name };
    if !NAME.is_match(name) {
        return Err(Error::new("El nombre del tipo solo puede tener letras, números y «_», y no puede empezar por un número"));
    }
    let is_integer = |raw: &&&str| raw.bytes().all(|byte| byte == b'-' || byte.is_ascii_digit());
    if let Some(raw) = json::imprecise_numbers(&root).iter().find(is_integer) {
        warnings.add("big", format!("{raw} no cabe en un número de doble precisión: revisa el tipo de ese campo (por ejemplo, texto o entero de 64 bits)"));
    }
    if NULL.is_match(source) {
        warnings.add("null", "Con un null no se sabe el tipo real del campo; agrega un ejemplo con valor si puedes");
    }
    Ok(Prepared { json: json::stringify(&root, MINIFIED), name: name.into(), warnings })
}

fn write(script: &Script, prepared: Prepared, language: Language, plain: bool) -> Result<Generated> {
    let Prepared { json, name, mut warnings } = prepared;
    let (target, options) = language.target(plain);
    let arguments = [
        Argument::Text(&json),
        Argument::Text(&name),
        Argument::Text(target),
        Argument::Text(&options),
        // JSON.parse gives strings, so a Date would be wrong in types without conversion code.
        Argument::Bool(language != Language::TypeScript),
    ];
    let code = script.call("generateTypes", &arguments).map_err(|error| Error::new(format!("No se pudieron generar los tipos: {error}")))?;
    let mut code = format!("{}\n", js::trim(&code));
    if language == Language::CSharp {
        code = drop_date_converters(code);
    }
    if let Some(warning) = union_warning(&code, language, plain) {
        warnings.add("union", warning);
    }
    Ok(Generated { code, warnings: warnings.into_messages() })
}

/// How each language writes a field that holds values of several types, and what it needs to be read.
fn union_warning(code: &str, language: Language, plain: bool) -> Option<String> {
    static POINTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\t\w+ +\*\w+$").unwrap());
    match language {
        Language::CSharp if code.contains("public partial struct ") => {
            let needed = if plain { "necesitan un JsonConverter propio" } else { "pasa Converter.Settings a JsonSerializer" };
            Some(format!("Hay campos con valores de varios tipos (partial struct): {needed}"))
        }
        Language::Kotlin if code.lines().any(|line| line.starts_with("sealed class ")) => {
            Some("Hay campos con valores de varios tipos (sealed class): necesitan un serializador propio".into())
        }
        Language::Go if POINTER.is_match(code) => Some("Hay campos con valores de varios tipos (struct con punteros): necesitan su propio UnmarshalJSON".into()),
        _ => None,
    }
}

/// quicktype adds over 100 lines of date converters that System.Text.Json does
/// not need. Removed unless the code also has a converter of its own.
fn drop_date_converters(code: String) -> String {
    static OWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^ {16}\w+Converter\.Singleton,").unwrap());
    match code.find("\n    internal static class Converter") {
        Some(start) if !OWN.is_match(&code) => format!("{}\n}}\n", code[..start].trim_end()),
        _ => code,
    }
}

pub fn show(ui: &mut Ui) {
    ui.default_text("name", "Root");
    let mut script = ui.state::<Option<Script>>();
    let language = ui.flow(|ui| {
        let language = Language::ALL[ui.segmented("language", "Lenguaje", &["TypeScript", "Rust", "C#", "Kotlin", "Go"])];
        ui.input("name", "Tipo principal", 140);
        if language.has_plain_option() {
            ui.check("plain", "Sin código de JSON", false);
        }
        language
    });
    let source = ui.text("source");
    let result = if js::is_blank(&source) {
        Ok(Generated::default())
    } else {
        let mut kept = script.take();
        let load = || kept.take().map_or_else(|| Script::load(Library::Types).map_err(Error::new), Ok);
        let (used, result) = generate_types(load, &source, language, &ui.text("name"), ui.is_checked("plain"));
        script = used.or(kept);
        result
    };
    ui.keep(script);
    let is_invalid = result.is_err();
    let code = match result {
        Ok(result) => {
            ui.warnings(result.warnings);
            result.code
        }
        Err(error) => {
            ui.error(&error, "source");
            String::new()
        }
    };
    ui.split(|ui| {
        ui.panel("source", "JSON de ejemplo").lines(18).invalid(is_invalid).placeholder(r#"{"id": 1, "nombre": "Ana", "tags": ["a"]}"#);
        ui.output("Tipos", code).lines(18);
    });
    ui.note("Los tipos se deducen del ejemplo. Para que un campo salga opcional, incluye una lista con elementos que lo tengan y otros que no.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    const SAMPLE: &str = r#"{"id":1,"user-name":"a","when":"2024-01-01T00:00:00Z","items":[{"price":1,"note":"x"},{"price":2.5}],"class":true}"#;

    fn try_run(source: &str, language: Language, name: &str, plain: bool) -> Result<Generated> {
        generate_types(|| Script::load(Library::Types).map_err(Error::new), source, language, name, plain).1
    }

    fn run(source: &str, language: Language, plain: bool) -> Generated {
        try_run(source, language, "Pedido", plain).unwrap()
    }

    #[test]
    fn writes_every_language() {
        for (language, parts) in [
            (Language::TypeScript, &["export interface Pedido {", "\"user-name\": string;", "when:        string;", "note?: string;", "items:       Item[];"][..]),
            (Language::Rust, &["pub struct Pedido {", "pub id: i64,", "pub price: f64,", "pub note: Option<String>,", "Deserialize"]),
            (Language::CSharp, &["public partial class Pedido", "[JsonPropertyName(\"user-name\")]", "public DateTimeOffset When", "public long Id"]),
            (Language::Kotlin, &["data class Pedido (", "@SerialName(\"user-name\")", "val note: String? = null"]),
            (Language::Go, &["type Pedido struct {", "`json:\"user-name\"`", "time.Time", "omitempty"]),
        ] {
            let Generated { code, warnings } = run(SAMPLE, language, false);
            for part in parts {
                assert!(code.contains(part), "{language:?}: {part}\n{code}");
            }
            assert_eq!(warnings, [""; 0]);
        }
    }

    #[test]
    fn can_leave_out_the_serialization_attributes() {
        assert!(!run(SAMPLE, Language::CSharp, true).code.contains("JsonPropertyName"));
        assert!(!run(SAMPLE, Language::Kotlin, true).code.contains("Serializable"));
    }

    #[test]
    fn removes_the_csharp_converters_only_when_nothing_needs_them() {
        let simple = run(SAMPLE, Language::CSharp, false).code;
        assert!(!simple.contains("Converter"));
        assert_eq!(simple.matches('{').count(), simple.matches('}').count());
        let union = run(r#"{"m":[1,"x"]}"#, Language::CSharp, false);
        assert!(union.code.contains("MConverter.Singleton"));
        assert_eq!(union.warnings.len(), 1);
    }

    #[test]
    fn warns_about_unions_big_integers_and_null() {
        for language in [Language::Kotlin, Language::Go] {
            assert_eq!(run(r#"{"m":[1,"x"]}"#, language, false).warnings.len(), 1);
        }
        assert!(run(r#"{"a":12345678901234567890}"#, Language::Rust, false).warnings[0].contains("12345678901234567890"));
        assert!(run(r#"{"a": null}"#, Language::Rust, false).warnings[0].contains("null"));
    }

    #[test]
    fn accepts_any_root_and_odd_names() {
        assert_ne!(run("[1,2]", Language::TypeScript, false).code, "");
        assert!(run(r#"[{"a":1}]"#, Language::TypeScript, false).code.contains("export interface Pedido"));
        assert!(run(r#"{"type":1,"self":2,"1x":3,"ñ":4,"__proto__":5}"#, Language::Rust, false).code.contains("struct Pedido"));
    }

    #[test]
    fn rejects_bad_json_and_bad_names() {
        assert!(try_run(r#"{"a":}"#, Language::Go, "A", false).unwrap_err().message.starts_with("Línea 1, columna 6"));
        assert!(try_run("{}", Language::Go, "1 a", false).unwrap_err().message.contains("nombre"));
    }

    #[test]
    fn follows_the_name_and_the_options() {
        let mut tool = Driver::new(show);
        tool.type_in("source", r#"{"a":1}"#).type_in("name", "Caja").choose("language", 3);
        assert!(tool.output("Tipos").contains("data class Caja"));
        tool.type_in("source", "{").type_in("source", "{}").check("plain", true);
        assert!(!tool.output("Tipos").contains("Serializable"));
    }
}
