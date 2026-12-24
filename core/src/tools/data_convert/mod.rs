mod toml;
mod xml;

use crate::json::{self, Node, PRETTY};
use crate::ui::Ui;
use crate::warnings::Warnings;
use crate::{Result, js, yaml};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Yaml,
    Toml,
    Xml,
}

const FORMATS: [Format; 4] = [Format::Json, Format::Yaml, Format::Toml, Format::Xml];
const LABELS: [&str; 4] = ["JSON", "YAML", "TOML", "XML"];

/// `detect_types` reads numbers and booleans in XML, where everything is text.
pub fn convert(source: &str, from: Format, to: Format, detect_types: bool) -> Result<(String, Vec<String>)> {
    let mut warnings = Warnings::default();
    let node = read(source, from, detect_types, &mut warnings)?;
    let imprecise = yaml::imprecise_numbers(&node);
    if !imprecise.is_empty() {
        let shown = imprecise[..imprecise.len().min(3)].join(", ");
        let more = if imprecise.len() > 3 { "…" } else { "" };
        warnings.add("precision", format!("{shown}{more}: aquí se conservan todas las cifras, pero muchos programas los redondean al leerlos"));
    }
    let output = match to {
        Format::Json => json::stringify(&node, PRETTY),
        Format::Yaml => yaml::from_json(&node, 2),
        Format::Toml => toml::write(&node, &mut warnings)?,
        Format::Xml => xml::write(&node, &mut warnings),
    };
    Ok((output, warnings.into_messages()))
}

fn read(source: &str, from: Format, detect_types: bool, warnings: &mut Warnings) -> Result<Node> {
    match from {
        Format::Json => Ok(json::without_duplicates(json::parse(source)?, &mut |path| {
            warnings.add("duplicates", format!("{path}: clave repetida, se usó el último valor"));
        })),
        Format::Yaml => yaml::to_json(source, warnings),
        Format::Toml => toml::read(source, warnings),
        Format::Xml => xml::read(source, warnings, detect_types),
    }
}

pub fn show(ui: &mut Ui) {
    ui.default_choice("to", 1);
    if ui.clicked("swap") {
        let (from, to) = (ui.choice("from"), ui.choice("to"));
        let source = ui.text("source");
        if !js::is_blank(&source)
            && let Ok((output, _)) = convert(&source, FORMATS[from], FORMATS[to], ui.is_checked("types"))
            && !output.is_empty()
        {
            ui.set_text("source", &output);
        }
        ui.set_choice("from", to);
        ui.set_choice("to", from);
    }
    let (from, to, detect_types) = ui.flow(|ui| {
        let from = FORMATS[ui.labelled("from", "De", &LABELS)];
        let to = FORMATS[ui.labelled("to", "A", &LABELS)];
        ui.button("swap", "Invertir", "swap");
        (from, to, from == Format::Xml && ui.check("types", "Detectar números y booleanos", false))
    });
    let source = ui.text("source");
    let result = if js::is_blank(&source) { Ok(Default::default()) } else { convert(&source, from, to, detect_types) };
    let is_invalid = result.is_err();
    let output = match result {
        Ok((output, warnings)) => {
            ui.warnings(warnings);
            output
        }
        Err(error) => {
            ui.error(&error, "source");
            String::new()
        }
    };
    ui.split(|ui| {
        let placeholder = match from {
            Format::Json => r#"{"nombre": "demo", "puertos": [80, 443]}"#,
            Format::Yaml => "nombre: demo\npuertos:\n  - 80\n  - 443",
            Format::Toml => "nombre = \"demo\"\npuertos = [80, 443]",
            Format::Xml => "<app version=\"1\">\n  <puerto>80</puerto>\n  <puerto>443</puerto>\n</app>",
        };
        ui.panel("source", "Entrada").lines(18).invalid(is_invalid).placeholder(placeholder);
        ui.output("Resultado", output).lines(18);
    });
    if ui.details("losses", "Qué no se puede conservar") {
        ui.bullets(&[
            "Los comentarios se pierden en todos los formatos.",
            "XML: los atributos pasan a claves con @, el texto junto a atributos o etiquetas a #text, y las etiquetas repetidas a una lista. Una etiqueta que aparece una sola vez no se convierte en lista. Todo es texto, salvo que actives la detección.",
            "TOML: no tiene null (se quita) y la raíz debe ser un objeto. Los enteros de más de 64 bits quedan como texto.",
            "JSON: no tiene fechas, inf ni nan; quedan como texto.",
            "YAML: los alias y << se expanden. Varios documentos se convierten en una lista.",
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::Format::{Json, Toml, Xml, Yaml};
    use super::*;
    use crate::json::MINIFIED;
    use crate::ui::Driver;

    fn run(source: &str, from: Format, to: Format) -> (String, Vec<String>) {
        convert(source, from, to, false).unwrap()
    }

    fn min(json: &str) -> String {
        json::stringify(&json::parse(json).unwrap(), MINIFIED)
    }

    #[test]
    fn round_trips_from_json() {
        let sample = r#"{"title":"Ñ \"x\" \\ \n\t🚀","count":3,"ratio":0.5,"on":true,"odd key.x":"a: b # c","list":[1,2,3],"nested":{"mixed":[1,"a",[true],{"k":1}],"deep":{"value":"no","empty":{}}},"people":[{"name":"a","tags":["x","y"],"address":{"city":"Lima"}},{"name":"b"}]}"#;
        for format in [Yaml, Toml] {
            let (output, warnings) = run(sample, Json, format);
            assert_eq!(warnings, [""; 0]);
            assert_eq!(min(&run(&output, format, Json).0), sample, "{format:?}");
        }
        let value = r##"{"doc":{"@id":7,"title":" ñ <&> ","item":[1,2],"flag":true,"note":{"@lang":"es\n","#text":"hola"}}}"##;
        let (output, _) = run(value, Json, Xml);
        assert_eq!(min(&convert(&output, Xml, Json, true).unwrap().0), value);
        assert!(min(&run(&output, Xml, Json).0).contains(r#""@id":"7""#));
    }

    #[test]
    fn keeps_big_numbers_and_says_that_others_may_not() {
        let (output, warnings) = run(r#"{"id":12345678901234567890,"p":1.10}"#, Json, Yaml);
        assert_eq!(output, "id: 12345678901234567890\np: 1.10\n");
        assert!(warnings.len() == 1 && warnings[0].contains("12345678901234567890"));
        assert!(run("id: 12345678901234567890", Yaml, Json).0.contains(": 12345678901234567890"));
    }

    #[test]
    fn handles_the_ranges_of_toml() {
        assert_eq!(run(r#"{"a":9223372036854775807,"b":1e5,"c":-1.50}"#, Json, Toml).0, "a = 9223372036854775807\nb = 1e5\nc = -1.50\n");
        let (output, warnings) = run(r#"{"a":9223372036854775808}"#, Json, Toml);
        assert_eq!(output, "a = \"9223372036854775808\"\n");
        assert!(warnings.concat().contains("64 bits"));
        assert_eq!(run("a = 9223372036854775807\nb = 1.0\nc = 1_000\nd = 0xff", Toml, Yaml).0, "a: 9223372036854775807\nb: 1.0\nc: 1000\nd: 255\n");
        assert_eq!(min(&run("a = 0xffffffffffffffffffffffff", Toml, Json).0), r#"{"a":79228162514264337593543950335}"#);
    }

    #[test]
    fn removes_null_in_toml_with_a_warning() {
        let (output, warnings) = run(r#"{"a":null,"b":[1,null,2],"c":{"d":null}}"#, Json, Toml);
        assert_eq!(output, "b = [1, 2]\n\n[c]\n");
        assert!(warnings.len() == 3 && warnings[0].contains("$.a"));
        assert!(convert("[1]", Json, Toml, false).unwrap_err().message.contains("raíz"));
    }

    #[test]
    fn turns_toml_dates_and_inf_into_text() {
        let (output, warnings) = run("d = 2024-01-02\nt = 2024-01-02T03:04:05Z\ni = inf\nl = 07:32\no = 1979-05-27 00:32:00.99999-07:00", Toml, Json);
        assert_eq!(min(&output), r#"{"d":"2024-01-02","t":"2024-01-02T03:04:05.000Z","i":"Infinity","l":"07:32:00.000","o":"1979-05-27T00:32:00.999-07:00"}"#);
        assert_eq!(warnings.len(), 5);
    }

    #[test]
    fn warns_about_repeated_keys_and_groups_many_warnings() {
        let (output, warnings) = run(r#"{"a":1,"a":2}"#, Json, Yaml);
        assert_eq!(output, "a: 2\n");
        assert!(warnings.len() == 1 && warnings[0].contains("$.a"));
        let many: Vec<_> = (0..10).map(|i| format!("\"k{i}\":null")).collect();
        let (_, warnings) = run(&format!("{{{}}}", many.join(",")), Json, Toml);
        assert!(warnings.len() == 4 && warnings[3].contains("7 más"));
    }

    #[test]
    fn writes_tables_and_arrays_of_tables() {
        let source = r#"{"z":{"y":{"x":1}},"a":1,"s":[{"n":1,"t":{"u":2},"v":[{"w":1}]},{}],"m":[{"a":1},2]}"#;
        let (output, _) = run(source, Json, Toml);
        assert_eq!(output, "a = 1\nm = [{ a = 1 }, 2]\n\n[z.y]\nx = 1\n\n[[s]]\nn = 1\n\n[s.t]\nu = 2\n\n[[s.v]]\nw = 1\n\n[[s]]\n");
        assert_eq!(min(&run(&output, Toml, Json).0), r#"{"a":1,"m":[{"a":1},2],"z":{"y":{"x":1}},"s":[{"n":1,"t":{"u":2},"v":[{"w":1}]},{}]}"#);
    }

    #[test]
    fn maps_xml_attributes_repeated_elements_cdata_and_mixed_text() {
        let (output, warnings) = run(r#"<a x="1"><b>1</b><c/><b k="&amp;"/>t<![CDATA[<z>]]><!-- c --></a>"#, Xml, Json);
        assert_eq!(min(&output), r##"{"a":{"@x":"1","b":["1",{"@k":"&"}],"c":"","#text":"t<z>"}}"##);
        assert_eq!(warnings.len(), 3);
        let detected = convert("<a><b>007</b><c>1.50</c><d>true</d><e> x </e></a>", Xml, Json, true).unwrap().0;
        assert_eq!(min(&detected), r#"{"a":{"b":"007","c":1.50,"d":true,"e":" x "}}"#);
        let (output, warnings) = run("<!DOCTYPE a [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><a>&x;</a>", Xml, Json);
        assert_eq!(min(&output), r#"{"a":"&x;"}"#);
        assert!(warnings.concat().contains("DOCTYPE"));
    }

    #[test]
    fn writes_xml_with_valid_names_and_one_root() {
        let (output, warnings) = run(r#"{"1 a":null,"b":[1]}"#, Json, Xml);
        assert_eq!(output, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<root>\n  <_1_a/>\n  <b>1</b>\n</root>\n");
        assert_eq!(warnings.len(), 4);
        assert!(run(r#"{"m":{"r":[[1,2],[]]}}"#, Json, Xml).0.contains("<r>\n    <item>1</item>\n    <item>2</item>\n  </r>\n  <r/>"));
    }

    #[test]
    fn reports_syntax_errors_with_their_position() {
        for (format, source) in [(Json, "{\n\"a\" 1}"), (Yaml, "a: 1\nb: 'x"), (Toml, "a = 1\nb = "), (Xml, "<a>\n</b>")] {
            let error = convert(source, format, if format == Json { Yaml } else { Json }, false).unwrap_err();
            assert!(error.message.starts_with("Línea 2, columna "), "{error}");
        }
    }

    #[test]
    fn swaps_the_formats() {
        let mut tool = Driver::new(show);
        tool.type_in("source", r#"{"a":1}"#).click("swap");
        assert_eq!(&*tool.view.find("source").unwrap().text, "a: 1\n");
        assert_eq!(tool.output("Resultado"), "{\n  \"a\": 1\n}");
        tool.check("losses", true);
        assert!(tool.view.find("bullets").is_some());
    }
}
