mod dotenv;

use std::sync::LazyLock;

use regex::Regex;

use crate::json::{self, Entry, MINIFIED, Node, PRETTY, Scalar};
use crate::ui::Ui;
use crate::warnings::Warnings;
use crate::{Error, Result, js, yaml};
use dotenv::Variables;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Env,
    Json,
    Yaml,
    ConfigMap,
}

const FORMATS: [Format; 4] = [Format::Env, Format::Json, Format::Yaml, Format::ConfigMap];
const LABELS: [&str; 4] = [".env", "JSON", "YAML", "ConfigMap"];

/// `name` and `namespace` are those of the ConfigMap.
pub fn convert(source: &str, from: Format, to: Format, name: &str, namespace: &str) -> Result<(String, Vec<String>)> {
    let mut warnings = Warnings::default();
    let variables = read(source, from, &mut warnings)?;
    let output = write(&variables, to, name, namespace, &mut warnings)?;
    Ok((output, warnings.into_messages()))
}

fn get<'a>(node: &'a Node, key: &str) -> Option<&'a Node> {
    let Node::Object(entries) = node else { return None };
    entries.iter().find(|entry| entry.key == key).map(|entry| &entry.value)
}

fn text_of(node: Option<&Node>) -> String {
    match node {
        Some(Node::Literal(raw)) => match json::scalar(raw) {
            Scalar::String(text) => text,
            _ => raw.clone(),
        },
        _ => String::new(),
    }
}

fn read(source: &str, from: Format, warnings: &mut Warnings) -> Result<Variables> {
    let root = match from {
        Format::Env => return dotenv::parse(source, warnings),
        Format::ConfigMap => return read_config_maps(yaml::to_json(source, warnings)?, warnings),
        Format::Yaml => yaml::to_json(source, warnings)?,
        Format::Json => json::without_duplicates(json::parse(source)?, &mut |path| {
            warnings.add("duplicates", format!("{path}: clave repetida, se usó el último valor"));
        }),
    };
    let Node::Object(entries) = &root else { return Err(Error::new("Se esperaba un objeto con nombres y valores")) };
    if get(&root, "kind").is_some() && matches!(get(&root, "data"), Some(Node::Object(_))) {
        warnings.add("kind", "Parece un objeto de Kubernetes: elige «ConfigMap» para leer solo sus datos");
    }
    let mut variables = Variables::default();
    flatten(entries, "", "$", &mut variables, warnings);
    Ok(variables)
}

/// Nested values become NAME_CHILD, the usual way to put them in the environment.
fn flatten(entries: &[Entry], prefix: &str, path: &str, out: &mut Variables, warnings: &mut Warnings) {
    for Entry { key, value, .. } in entries {
        let name = format!("{prefix}{key}");
        let mut path = path.to_owned();
        json::push_child_path(&mut path, key);
        let text = match value {
            Node::Object(entries) if !entries.is_empty() => {
                warnings.add("nested", format!("{path}: un .env no tiene niveles; sus claves quedaron como {name}_…"));
                flatten(entries, &format!("{name}_"), &path, out, warnings);
                continue;
            }
            Node::Literal(raw) if raw == "null" => {
                warnings.add("null", format!("{path}: null quedó como texto vacío"));
                String::new()
            }
            Node::Literal(_) => text_of(Some(value)),
            _ => {
                warnings.add("json", format!("{path}: quedó como JSON en una sola variable"));
                json::stringify(value, MINIFIED)
            }
        };
        if out.set(&name, text) {
            warnings.add("clash", format!("{name}: sale de dos claves distintas, se usó la última"));
        }
    }
}

fn read_config_maps(root: Node, warnings: &mut Warnings) -> Result<Variables> {
    let documents = if let Node::Array(items) = root { items } else { vec![root] };
    let mut objects: Vec<&Node> = Vec::new();
    for document in &documents {
        match get(document, "items") {
            Some(Node::Array(items)) if text_of(get(document, "kind")).ends_with("List") => objects.extend(items),
            _ if matches!(document, Node::Object(_)) => objects.push(document),
            _ => {}
        }
    }
    let maps: Vec<&Node> = objects.iter().copied().filter(|object| text_of(get(object, "kind")) == "ConfigMap").collect();
    if maps.is_empty() {
        return Err(Error::new("No hay ningún objeto con kind: ConfigMap. Para un Secret usa la herramienta «Secret de Kubernetes»"));
    }
    if objects.len() > maps.len() {
        warnings.add("others", "Hay otros objetos además de los ConfigMap: se ignoraron");
    }
    if maps.len() > 1 {
        warnings.add("maps", format!("Hay {} ConfigMap: se juntaron sus datos", maps.len()));
    }
    let mut variables = Variables::default();
    for map in maps {
        if get(map, "binaryData").is_some() {
            warnings.add("binary", "binaryData no se convierte");
        }
        let Some(Node::Object(entries)) = get(map, "data") else { continue };
        for Entry { key, value, .. } in entries {
            let Node::Literal(raw) = value else { return Err(Error::new(format!("El valor de «{key}» no es un texto"))) };
            if !raw.starts_with('"') {
                warnings.add("strings", format!("{key}: Kubernetes solo admite texto en data; ponlo entre comillas"));
            }
            if variables.set(key, text_of(Some(value))) {
                warnings.add("duplicates", format!("{key}: está en varios ConfigMap, se usó el último valor"));
            }
        }
    }
    Ok(variables)
}

fn write(variables: &Variables, to: Format, name: &str, namespace: &str, warnings: &mut Warnings) -> Result<String> {
    static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)PASSW|SECRET|TOKEN|PRIVATE|API_?KEY|CREDENTIAL").unwrap());
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9](?:[-a-z0-9.]{0,251}[a-z0-9])?$").unwrap());
    // Everything stays as text: in the environment there is nothing else, and "007" or "no" would change.
    let data = || Node::Object(variables.iter().map(|(name, value)| Entry::new(name, Node::string(value))).collect());
    match to {
        Format::Env => return Ok(dotenv::write(variables, warnings)),
        Format::Json => return Ok(json::stringify(&data(), PRETTY)),
        Format::Yaml if variables.is_empty() => return Ok(String::new()),
        Format::Yaml => return Ok(yaml::from_json(&data(), 2)),
        Format::ConfigMap => {}
    }
    for (name, _) in variables.iter() {
        if name.is_empty() || name.len() > 253 || !name.chars().all(|c| js::is_word(c) || c == '-' || c == '.') {
            warnings.add("keys", format!("«{name}» no es una clave válida en un ConfigMap: solo letras, números, «-», «_» y «.»"));
        }
    }
    for (name, _) in variables.iter().filter(|(name, _)| SENSITIVE.is_match(name)) {
        warnings.add("secret", format!("{name}: parece un dato secreto; en Kubernetes va mejor en un Secret"));
    }
    let name = Some(js::trim(name)).filter(|name| !name.is_empty()).unwrap_or("config");
    if !NAME.is_match(name) {
        return Err(Error::new("El nombre del ConfigMap solo puede tener minúsculas, números, «-» y «.», y debe empezar y terminar por letra o número"));
    }
    let mut metadata = vec![Entry::new("name", Node::string(name))];
    if !js::is_blank(namespace) {
        metadata.push(Entry::new("namespace", Node::string(js::trim(namespace))));
    }
    let root = Node::Object(vec![
        Entry::new("apiVersion", Node::string("v1")),
        Entry::new("kind", Node::string("ConfigMap")),
        Entry::new("metadata", Node::Object(metadata)),
        Entry::new("data", data()),
    ]);
    Ok(yaml::from_json(&root, 2))
}

pub fn show(ui: &mut Ui) {
    ui.default_choice("to", 3);
    ui.default_text("name", "config");
    let convert_now = |ui: &Ui| {
        let source = ui.text("source");
        if js::is_blank(&source) {
            return Ok(Default::default());
        }
        convert(&source, FORMATS[ui.choice("from")], FORMATS[ui.choice("to")], &ui.text("name"), &ui.text("namespace"))
    };
    if ui.clicked("swap") {
        if let Ok((output, _)) = convert_now(ui)
            && !output.is_empty()
        {
            ui.set_text("source", &output);
        }
        let (from, to) = (ui.choice("from"), ui.choice("to"));
        ui.set_choice("from", to);
        ui.set_choice("to", from);
    }
    let (from, to) = ui.flow(|ui| {
        let from = FORMATS[ui.labelled("from", "De", &LABELS)];
        let to = FORMATS[ui.labelled("to", "A", &LABELS)];
        ui.button("swap", "Invertir", "swap");
        (from, to)
    });
    if to == Format::ConfigMap {
        ui.flow(|ui| {
            ui.input("name", "Nombre", 160);
            ui.input("namespace", "Namespace", 160).placeholder("opcional");
        });
    }
    let result = convert_now(ui);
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
            Format::Env => "# Comentario\nPORT=8080\nNAME='mi app'",
            Format::Json => r#"{"PORT": "8080", "NAME": "mi app"}"#,
            Format::Yaml => "PORT: \"8080\"\nNAME: mi app",
            Format::ConfigMap => "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: app\ndata:\n  PORT: \"8080\"",
        };
        ui.panel("source", "Entrada").lines(14).invalid(is_invalid).placeholder(placeholder);
        ui.output("Resultado", output).lines(14);
    });
    ui.note("Todos los valores se tratan como texto. Los comentarios se pierden y las variables ($HOME) no se reemplazan.");
}

#[cfg(test)]
mod tests {
    use super::Format::{ConfigMap, Env, Json, Yaml};
    use super::*;
    use crate::ui::Driver;

    fn run(source: &str, from: Format, to: Format) -> (String, Vec<String>) {
        convert(source, from, to, "app", "").unwrap()
    }

    fn error(source: &str, from: Format, to: Format, name: &str) -> String {
        convert(source, from, to, name, "").unwrap_err().message
    }

    fn min(json: &str) -> String {
        json::stringify(&json::parse(json).unwrap(), MINIFIED)
    }

    #[test]
    fn reads_comments_export_quotes_and_several_lines() {
        let source = "# c\n\nA=1\nexport B = dos palabras  # nota\nC=\"x\\ny \\\"q\\\" # no\"\r\nD='$NO \\n'\nE=\nF=\"l1\nl2\" # fin\nG=a#b\nH=x=y\nI.J-k=`${z}`";
        let expected = r##"{"A":"1","B":"dos palabras","C":"x\ny \"q\" # no","D":"$NO \\n","E":"","F":"l1\nl2","G":"a#b","H":"x=y","I.J-k":"${z}"}"##;
        assert_eq!(min(&run(source, Env, Json).0), expected);
    }

    #[test]
    fn warns_about_variables_and_repeated_names() {
        assert_eq!(run("A=$HOME/x\nA=2", Env, Json).1.len(), 2);
        assert_eq!(run("A='$HOME'", Env, Json).1, [""; 0]);
    }

    #[test]
    fn rejects_bad_lines() {
        for (source, message) in [
            ("A=1\nBAD", "Línea 2, columna 1: «BAD» no tiene «=»"),
            ("1A=2", "nombre de variable"),
            ("=2", "falta el nombre"),
            ("A=\"x", "comillas"),
            ("A=\"x\\", "comillas"),
            ("A=\"x\" y", "sobra texto"),
        ] {
            assert!(error(source, Env, Json, "app").contains(message), "{source}");
        }
    }

    const VALUES: &str = r##"{"PLAIN":"a-b/c","SPACE":" a b ","HASH":"a #b","QUOTES":"it's \"x\"","DOLLAR":"$HOME ${X} \\n","BOTH":"it's $5","EMPTY":"","YES":"yes","ZERO":"007","UNICODE":"ñ🚀","LINES":"a\nb\r\n"}"##;

    #[test]
    fn round_trips_through_every_format() {
        for format in [Env, Yaml, ConfigMap] {
            assert_eq!(min(&run(&run(VALUES, Json, format).0, format, Json).0), VALUES, "{format:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn writes_env_files_that_a_shell_reads_the_same() {
        let one_line = VALUES.replace(r#","LINES":"a\nb\r\n""#, "");
        let env = run(&one_line, Json, Env).0;
        let script = format!("{env}\nprintf '%s\\0' \"$PLAIN\" \"$SPACE\" \"$HASH\" \"$QUOTES\" \"$DOLLAR\" \"$BOTH\" \"$EMPTY\" \"$YES\" \"$ZERO\" \"$UNICODE\"");
        let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "a-b/c\0 a b \0a #b\0it's \"x\"\0$HOME ${X} \\n\0it's $5\0\0yes\x00007\0ñ🚀\0");
    }

    #[test]
    fn writes_a_config_map_with_text_values() {
        assert_eq!(run("A=1\nB=no", Env, ConfigMap).0, "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: app\ndata:\n  A: \"1\"\n  B: \"no\"\n");
        assert!(convert("A=1", Env, ConfigMap, "x", "web").unwrap().0.contains("  namespace: web\n"));
        assert!(run("DB_PASSWORD=x", Env, ConfigMap).1[0].contains("Secret"));
        assert!(error("A=1", Env, ConfigMap, "Mal_Nombre").contains("nombre del ConfigMap"));
    }

    #[test]
    fn flattens_nested_values_and_keeps_lists_as_json() {
        let (output, warnings) = run(r#"{"db":{"host":"h","port":5432},"tags":[1,"a b"],"none":null}"#, Json, Env);
        assert_eq!(output, "db_host=h\ndb_port=5432\ntags='[1,\"a b\"]'\nnone=\n");
        assert_eq!(warnings.len(), 3);
        assert!(error("[1]", Json, Env, "app").contains("objeto"));
    }

    #[test]
    fn joins_the_config_maps_and_ignores_the_rest() {
        let source = "kind: ConfigMap\ndata: {A: '1'}\n---\nkind: List\nitems:\n- kind: ConfigMap\n  data: {B: 2}\n- kind: Service";
        let (output, warnings) = run(source, ConfigMap, Env);
        assert_eq!(output, "A=1\nB=2\n");
        assert!(warnings.concat().contains("solo admite texto"));
        assert!(error("kind: Secret\ndata: {a: YQ==}", ConfigMap, Env, "app").contains("ConfigMap"));
    }

    #[test]
    fn swaps_the_formats() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "A=1").type_in("name", "x").click("swap");
        assert!(tool.view.find("source").unwrap().text.contains("name: x"));
        assert_eq!(tool.output("Resultado"), "A=1\n");
        assert!(tool.view.find("name").is_none());
    }
}
