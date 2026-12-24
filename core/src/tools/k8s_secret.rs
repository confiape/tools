use std::collections::HashMap;
use std::sync::Arc;

use crate::encoding::{format_size, from_base64, printable_text, to_base64, to_hex};
use crate::ui::{Cell, Content as FileContent, Tone, Ui};
use crate::yaml::{self, Content, Document, Node, Pair, Value};
use crate::{Error, Result, js};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Data,
    StringData,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::StringData => "stringData",
        }
    }
}

pub struct Entry {
    /// Unique across the whole input.
    pub id: String,
    pub key: String,
    pub field: Field,
    pub bytes: Result<Vec<u8>>,
}

impl Entry {
    /// Decoded text, or `None` when the value is binary or could not be decoded.
    pub fn text(&self) -> Option<&str> {
        let bytes = self.bytes.as_ref().ok()?;
        match self.field {
            Field::Data => printable_text(bytes),
            Field::StringData => std::str::from_utf8(bytes).ok(),
        }
    }
}

pub struct Secret {
    pub id: String,
    pub name: String,
    pub namespace: String,
    pub kind: String,
    pub entries: Vec<Entry>,
}

pub struct Parsed {
    documents: Vec<Document>,
    pub secrets: Vec<Secret>,
    /// Kinds of the objects that are not Secrets.
    pub skipped: Vec<String>,
}

pub fn parse(source: &str) -> Result<Parsed> {
    let documents = yaml::parse(source, true)?;
    if let Some(problem) = documents.iter().find_map(|document| document.errors.first()) {
        return Err(problem.error(source));
    }
    let mut secrets = Vec::new();
    let mut skipped = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        let targets = yaml::alias_targets(document);
        for (map, id) in objects_in(&document.content, index) {
            let kind = map.get("kind").map(text_of).unwrap_or_default();
            if kind == "Secret" {
                secrets.push(read_secret(map, id, &targets));
            } else {
                skipped.push(if kind.is_empty() { "objeto sin kind".into() } else { kind });
            }
        }
    }
    Ok(Parsed { documents, secrets, skipped })
}

/// Places of the Kubernetes objects of a document: itself, or the items of a List.
fn object_places(root: &Node, index: usize) -> Vec<(Option<usize>, String)> {
    if root.pairs().is_none() {
        return Vec::new();
    }
    match root.get("items").and_then(Node::items) {
        Some(items) if root.get("kind").is_some_and(|kind| text_of(kind).ends_with("List")) => {
            let maps = items.iter().enumerate().filter(|(_, item)| item.pairs().is_some());
            maps.map(|(i, _)| (Some(i), format!("{index}.{i}"))).collect()
        }
        _ => vec![(None, index.to_string())],
    }
}

fn objects_in(root: &Node, index: usize) -> Vec<(&Node, String)> {
    let items = root.get("items").and_then(Node::items);
    let object = |place: Option<usize>| place.and_then(|i| items?.get(i)).unwrap_or(root);
    object_places(root, index).into_iter().map(|(place, id)| (object(place), id)).collect()
}

fn text_of(node: &Node) -> String {
    match &node.content {
        Content::Scalar { value: Value::Text(text) | Value::Other(text), .. } => text.clone(),
        Content::Scalar { value: Value::Null, .. } => String::new(),
        Content::Scalar { source, .. } => source.clone(),
        _ => String::new(),
    }
}

fn read_secret(map: &Node, id: String, targets: &HashMap<usize, &Node>) -> Secret {
    let meta = |key: &str| map.get("metadata").and_then(|metadata| metadata.get(key)).map(text_of).unwrap_or_default();
    let mut entries = Vec::new();
    for field in [Field::Data, Field::StringData] {
        for pair in map.get(field.name()).and_then(Node::pairs).into_iter().flatten() {
            let key = key_of(pair);
            let bytes = value_of(pair, targets).and_then(|value| match field {
                Field::Data => from_base64(&value),
                Field::StringData => Ok(value.into_bytes()),
            });
            entries.push(Entry { id: entry_id(&id, field, &key), key, field, bytes });
        }
    }
    let name = Some(meta("name")).filter(|name| !name.is_empty()).unwrap_or_else(|| "(sin nombre)".into());
    let kind = map.get("type").map(text_of).filter(|kind| !kind.is_empty()).unwrap_or_else(|| "Opaque".into());
    Secret { id, name, namespace: meta("namespace"), kind, entries }
}

fn key_of(pair: &Pair) -> String {
    match &pair.key.content {
        Content::Scalar { source, .. } if !source.is_empty() => source.clone(),
        _ => text_of(&pair.key),
    }
}

/// The value as written, so an unquoted `1234` or `true` is not reinterpreted.
fn value_of(pair: &Pair, targets: &HashMap<usize, &Node>) -> Result<String> {
    let Some(value) = &pair.value else { return Ok(String::new()) };
    let value = targets.get(&value.start).filter(|_| matches!(value.content, Content::Alias(_))).copied().unwrap_or(value);
    match &value.content {
        Content::Empty | Content::Scalar { .. } => Ok(text_of(value)),
        _ => Err(Error::new("El valor no es un texto")),
    }
}

fn entry_id(secret: &str, field: Field, key: &str) -> String {
    format!("{secret}/{}/{key}", field.name())
}

/// Writes the documents back with `edits` (entry id to new text) applied.
///
/// - `Data`: every value as Base64 under `data`. As in Kubernetes, `stringData` wins over `data`.
/// - `StringData`: text in the clear under `stringData`; binary values stay in `data`.
///
/// Values that could not be decoded are left as they were.
pub fn encode(parsed: &Parsed, edits: &HashMap<String, Arc<str>>, mode: Field) -> String {
    let write = |(index, original): (usize, &Document)| {
        let mut document = original.clone();
        // The separator is added by the join below.
        document.directives.start = false;
        for (place, id) in object_places(&original.content, index) {
            let Some(secret) = parsed.secrets.iter().find(|secret| secret.id == id) else { continue };
            let root = &mut document.content;
            let map = match place {
                Some(i) => match child_mut(root, "items").map(|items| &mut items.content) {
                    Some(Content::Seq(items)) => &mut items[i],
                    _ => continue,
                },
                None => root,
            };
            rewrite(map, secret, edits, mode);
        }
        yaml::stringify(&document)
    };
    parsed.documents.iter().enumerate().map(write).collect::<Vec<_>>().join("---\n")
}

fn child_mut<'a>(map: &'a mut Node, key: &str) -> Option<&'a mut Node> {
    let Content::Map(pairs) = &mut map.content else { return None };
    pairs.iter_mut().find(|pair| pair.key.as_text() == Some(key))?.value.as_mut()
}

fn rewrite(map: &mut Node, secret: &Secret, edits: &HashMap<String, Arc<str>>, mode: Field) {
    let mut originals: HashMap<String, Pair> = HashMap::new();
    for field in [Field::Data, Field::StringData] {
        for pair in map.get(field.name()).and_then(Node::pairs).into_iter().flatten() {
            originals.insert(entry_id(&secret.id, field, &key_of(pair)), pair.clone());
        }
    }
    let mut data: Vec<(&str, Pair)> = Vec::new();
    let mut string_data: Vec<(&str, Pair)> = Vec::new();
    for entry in &secret.entries {
        let Some(mut pair) = originals.remove(&entry.id) else { continue };
        let text = edits.get(&entry.id).map(|text| &**text).or_else(|| entry.text());
        let value = match (text, &entry.bytes) {
            (Some(text), _) if mode == Field::StringData => Some((Field::StringData, text.to_owned())),
            (Some(text), _) => Some((Field::Data, to_base64(text.as_bytes()))),
            (None, Ok(bytes)) => Some((Field::Data, to_base64(bytes))),
            (None, Err(_)) => None,
        };
        let field = match value {
            None => entry.field,
            Some((field, value)) => {
                // Later entries come from stringData, which overrides data.
                data.retain(|(key, _)| *key != entry.key);
                string_data.retain(|(key, _)| *key != entry.key);
                let mut node = Node::text(&value);
                if let Some(Node { content: Content::Scalar { .. }, comment, anchor, .. }) = &pair.value {
                    node.comment.clone_from(comment);
                    node.anchor.clone_from(anchor);
                }
                pair.value = Some(node);
                field
            }
        };
        let list = if field == Field::Data { &mut data } else { &mut string_data };
        list.push((&entry.key, pair));
    }
    write_field(map, "data", data);
    write_field(map, "stringData", string_data);
}

fn write_field(map: &mut Node, field: &str, pairs: Vec<(&str, Pair)>) {
    let pairs: Vec<Pair> = pairs.into_iter().map(|(_, pair)| pair).collect();
    let target = child_mut(map, field);
    if pairs.is_empty() {
        // An alias or something odd stays.
        if target.is_none_or(|target| target.is_null() || target.pairs().is_some())
            && let Content::Map(all) = &mut map.content
        {
            all.retain(|pair| pair.key.as_text() != Some(field));
        }
        return;
    }
    match target {
        Some(target) if target.pairs().is_some() => target.content = Content::Map(pairs),
        Some(target) => *target = Node { content: Content::Map(pairs), ..Node::default() },
        None => {
            if let Content::Map(all) = &mut map.content {
                all.retain(|pair| pair.key.as_text() != Some(field));
                all.push(Pair { key: Node::text(field), value: Some(Node { content: Content::Map(pairs), ..Node::default() }) });
            }
        }
    }
}

const PREVIEW_BYTES: usize = 24;
const PLACEHOLDER: &str = "apiVersion: v1\nkind: Secret\nmetadata:\n  name: ejemplo\ndata:\n  clave: dmFsb3I=";

pub fn show(ui: &mut Ui) {
    let source = ui.text("source");
    let parsed = (!js::is_blank(&source)).then(|| parse(&source));
    ui.panel("source", "YAML del Secret").lines(9).invalid(matches!(parsed, Some(Err(_)))).placeholder(PLACEHOLDER);
    let parsed = match parsed {
        None => return,
        Some(Err(error)) => {
            ui.error(&error, "source");
            return;
        }
        Some(Ok(parsed)) => parsed,
    };
    if parsed.secrets.is_empty() {
        let found = if parsed.skipped.is_empty() { String::new() } else { format!(". Se encontró: {}", parsed.skipped.join(", ")) };
        ui.error(&Error::new(format!("No hay ningún objeto con kind: Secret{found}")), "");
        return;
    }
    // Edits belong to the YAML they were made on, so new input discards them.
    let is_new = ui.changed("source");
    let mut edits = HashMap::new();
    for entry in parsed.secrets.iter().flat_map(|secret| &secret.entries) {
        if let Some(text) = entry.text() {
            let id = format!("value:{}", entry.id);
            if is_new { ui.set_text(&id, text) } else { ui.default_text(&id, text) }
            edits.insert(entry.id.clone(), ui.text(&id));
        }
    }
    let visible = ui.flow(|ui| {
        let visible = ui.check("visible", "Mostrar valores", true);
        if !parsed.skipped.is_empty() {
            ui.note(&format!("Sin mostrar: {}", parsed.skipped.join(", ")));
        }
        visible
    });
    for secret in &parsed.secrets {
        ui.heading(&secret.name);
        let place = [&*secret.namespace, &*secret.kind].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(", ");
        ui.note(&place);
        if secret.entries.is_empty() {
            ui.note("Este Secret no tiene datos.");
        }
        for entry in &secret.entries {
            show_entry(ui, entry, edits.get(&entry.id), visible);
        }
    }
    ui.heading("YAML recodificado");
    let mode = ui.flow(|ui| ui.labelled("mode", "Escribir valores en", &["data (Base64)", "stringData (texto)"]));
    let output = encode(&parsed, &edits, if mode == 0 { Field::Data } else { Field::StringData });
    if visible {
        ui.output("Resultado", output);
    } else {
        let row = vec![Cell::new("Oculto junto con los valores.").tone(Tone::Muted), Cell::copy(output)];
        ui.table("hidden", &[], &[1.0, 0.0], vec![row.into()]);
    }
}

fn show_entry(ui: &mut Ui, entry: &Entry, text: Option<&Arc<str>>, visible: bool) {
    let label = match entry.field {
        Field::Data => entry.key.clone(),
        Field::StringData => format!("{} (stringData)", entry.key),
    };
    let mut row = |value: Cell, copied: Option<String>| {
        let mut cells = vec![Cell { bold: true, ..Cell::mono(&label) }, value];
        cells.extend(copied.map(Cell::copy));
        let columns: &[f32] = if cells.len() == 3 { &[1.0, 2.0, 0.0] } else { &[1.0, 2.0] };
        ui.table(&format!("entry:{}", entry.id), &[], columns, vec![cells.into()]);
    };
    match (&entry.bytes, text) {
        (Err(error), _) => row(Cell::new(&error.message).tone(Tone::Danger), None),
        (Ok(_), Some(text)) if visible => {
            let lines = text.split('\n').count().min(10) as u16;
            ui.panel(&format!("value:{}", entry.id), &label).lines(lines).placeholder("(vacío)");
        }
        (Ok(bytes), text) => {
            let copied = text.map_or_else(|| to_base64(bytes), |text| text.to_string());
            let more = if bytes.len() > PREVIEW_BYTES { " …" } else { "" };
            let value = if visible {
                Cell::new(format!("Binario, {}", format_size(bytes.len()))).note(to_hex(&bytes[..bytes.len().min(PREVIEW_BYTES)]) + more)
            } else {
                Cell::new("••••••••").tone(Tone::Muted)
            };
            row(value, Some(copied));
            if text.is_none() {
                ui.save(&format!("Guardar {}", entry.key), &entry.key, FileContent::Bytes(bytes.as_slice().into()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{MINIFIED, stringify};
    use crate::ui::Driver;
    use crate::warnings::Warnings;

    const SECRET: &str = "# credenciales
apiVersion: v1
kind: Secret
metadata:
  name: db
  namespace: prod
type: Opaque
data:
  user: YWRtaW4= # admin
  password: w7FhbmTDug==
  cert.der: MIIBAP8A
stringData:
  url: postgres://db
";

    fn wrap(data: &str) -> String {
        format!("kind: Secret\nmetadata: {{name: x}}\n{data}")
    }

    fn text(source: &str, id: &str) -> Option<String> {
        let parsed = parse(source).unwrap();
        let entry = parsed.secrets.iter().flat_map(|secret| &secret.entries).find(|entry| entry.id == id).unwrap();
        entry.text().map(str::to_owned)
    }

    fn encoded(source: &str, mode: Field) -> String {
        encode(&parse(source).unwrap(), &HashMap::new(), mode)
    }

    fn json(yaml: &str) -> String {
        stringify(&yaml::to_json(yaml, &mut Warnings::default()).unwrap(), MINIFIED)
    }

    #[test]
    fn decodes_data_and_keeps_string_data_as_is() {
        let parsed = parse(SECRET).unwrap();
        assert_eq!(parsed.secrets.len(), 1);
        let secret = &parsed.secrets[0];
        assert_eq!((&*secret.name, &*secret.namespace, &*secret.kind), ("db", "prod", "Opaque"));
        assert_eq!(text(SECRET, "0/data/user").unwrap(), "admin");
        assert_eq!(text(SECRET, "0/data/password").unwrap(), "ñandú");
        assert_eq!(text(SECRET, "0/stringData/url").unwrap(), "postgres://db");
        assert_eq!(text(SECRET, "0/data/cert.der"), None);
        assert_eq!(secret.entries[2].bytes.as_ref().unwrap(), &[0x30, 0x82, 0x01, 0x00, 0xff, 0x00]);
    }

    #[test]
    fn reads_several_documents_and_lists_skipping_other_kinds() {
        let list = "kind: List\nitems:\n- kind: Secret\n  metadata: {name: a}\n  data: {k: MQ==}\n- kind: Service\n";
        let parsed = parse(&format!("---\n{SECRET}---\nkind: ConfigMap\ndata: {{a: b}}\n---\n{list}")).unwrap();
        assert_eq!(parsed.secrets.iter().map(|secret| &*secret.name).collect::<Vec<_>>(), ["db", "a"]);
        assert_eq!(parsed.skipped, ["ConfigMap", "Service"]);
        assert_eq!(parsed.secrets[1].entries[0].id, "2.0/data/k");
        assert!(encode(&parsed, &HashMap::from([("2.0/data/k".into(), "2".into())]), Field::Data).contains("data: { k: Mg== }"));
    }

    #[test]
    fn does_not_reinterpret_scalars_and_accepts_wrapped_empty_and_aliased_values() {
        let source = wrap("data:\n  num: 1234\n  wrapped: |\n    YWRt\n    aW4=\n  empty: ''\n  nothing:\n  a: &x MQ==\n  b: *x\n");
        assert_eq!(parse(&source).unwrap().secrets[0].entries[0].bytes.as_ref().unwrap(), &[0xd7, 0x6d, 0xf8]);
        for (key, expected) in [("wrapped", "admin"), ("empty", ""), ("nothing", ""), ("b", "1")] {
            assert_eq!(text(&source, &format!("0/data/{key}")).unwrap(), expected);
        }
    }

    #[test]
    fn reports_a_bad_value_on_its_own_key() {
        let source = wrap("data: {bad: '***', nested: {a: 1}, ok: MQ==}");
        let parsed = parse(&source).unwrap();
        let error = |i: usize| parsed.secrets[0].entries[i].bytes.as_ref().unwrap_err().message.clone();
        assert!(error(0).contains("no válido"));
        assert!(error(1).contains("no es un texto"));
        assert_eq!(text(&source, "0/data/ok").unwrap(), "1");
    }

    #[test]
    fn reports_yaml_errors_with_their_position_also_in_later_documents() {
        let error = |source| parse(source).err().unwrap().message;
        assert!(error("kind: Secret\ndata: {a: b").starts_with("Línea 2"));
        assert!(error("kind: Secret\n---\nkind: Secret\nkind: Secret\n").starts_with("Línea 4, columna 1"));
        assert!(parse("").unwrap().secrets.is_empty() && parse("solo texto").unwrap().secrets.is_empty());
    }

    #[test]
    fn merges_everything_into_data_keeping_comments_and_structure() {
        let output = encoded(SECRET, Field::Data);
        assert_eq!(output, SECRET.replace("stringData:\n  url: postgres://db", "  url: cG9zdGdyZXM6Ly9kYg=="));
    }

    #[test]
    fn writes_text_to_string_data_and_leaves_binary_in_data() {
        let output = json(&encoded(SECRET, Field::StringData));
        assert!(output.ends_with(r#""data":{"cert.der":"MIIBAP8A"},"stringData":{"user":"admin","password":"ñandú","url":"postgres://db"}}"#), "{output}");
    }

    #[test]
    fn applies_edits() {
        let parsed = parse(SECRET).unwrap();
        let edits = HashMap::from([("0/data/user".into(), "root".into()), ("0/stringData/url".into(), "".into())]);
        let output = json(&encode(&parsed, &edits, Field::Data));
        assert!(output.contains(r#""user":"cm9vdA==""#) && output.contains(r#""url":"""#), "{output}");
    }

    #[test]
    fn lets_string_data_win_and_creates_the_missing_field() {
        assert!(json(&encoded(&wrap("data: {a: MQ==}\nstringData: {a: '2'}"), Field::Data)).ends_with(r#""data":{"a":"Mg=="}}"#));
        let long = "x y ".repeat(200);
        let output = encoded(&wrap(&format!("stringData: {{a: \"{long}\"}}")), Field::Data);
        assert!(json(&output).contains(&to_base64(long.as_bytes())));
        assert!(output.lines().count() < 8);
    }

    #[test]
    fn keeps_undecodable_values_untouched() {
        let output = json(&encoded(&wrap("data: {bad: '***', ok: MQ==}"), Field::StringData));
        assert!(output.ends_with(r#""data":{"bad":"***"},"stringData":{"ok":"1"}}"#), "{output}");
    }

    #[test]
    fn keeps_every_document_and_stays_stable_when_encoded_again() {
        let once = encoded(&format!("---\n{SECRET}---\nkind: ConfigMap\ndata: {{a: b}}\n"), Field::Data);
        assert_eq!(yaml::parse(&once, true).unwrap().len(), 2);
        assert_eq!(encoded(&once, Field::Data), once);
    }

    #[test]
    fn edits_on_the_screen_until_the_input_changes() {
        let mut tool = Driver::new(show);
        tool.type_in("source", SECRET).type_in("value:0/data/user", "root");
        assert!(tool.output("Resultado").contains("user: cm9vdA== # admin"));
        tool.check("visible", false);
        assert!(tool.view.find("out:Resultado").is_none() && tool.view.find("value:0/data/user").is_none());
        tool.check("visible", true).type_in("source", &SECRET.replace("prod", "dev"));
        assert!(tool.output("Resultado").contains("user: YWRtaW4= # admin"));
        tool.type_in("source", "kind: Pod");
        assert_eq!(tool.error(), Some("No hay ningún objeto con kind: Secret. Se encontró: Pod"));
    }
}
