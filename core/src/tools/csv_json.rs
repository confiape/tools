use std::collections::{HashMap, HashSet};

use crate::json::{self, Entry, MINIFIED, Node, PRETTY, Scalar, is_number};
use crate::text::group;
use crate::ui::Ui;
use crate::warnings::Warnings;
use crate::{Error, Result, js};

const DELIMITERS: [char; 4] = [',', ';', '\t', '|'];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Field {
    pub text: String,
    pub quoted: bool,
}

#[derive(Debug, Default)]
pub struct Converted {
    pub output: String,
    pub warnings: Vec<String>,
    pub rows: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct ReadOptions {
    /// Detected when missing.
    pub delimiter: Option<char>,
    /// The first row has the column names.
    pub header: bool,
    /// Unquoted numbers, true, false, null and empty fields stop being text.
    pub detect_types: bool,
    /// Turns "a.b" columns and cells with JSON into nested values.
    pub nested: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct WriteOptions {
    pub delimiter: char,
    pub header: bool,
    /// Writes nested objects as "a.b" columns; otherwise as JSON inside the cell.
    pub flatten: bool,
}

/// RFC 4180, also accepting any line ending and quotes inside unquoted fields.
pub fn parse_csv(source: &str, delimiter: char) -> Result<Vec<Vec<Field>>> {
    let bytes = source.as_bytes();
    let delimiter = delimiter as u8;
    let mut rows = Vec::new();
    let mut row: Vec<Field> = Vec::new();
    let mut pos = if source.starts_with('\u{feff}') { 3 } else { 0 };
    while pos < bytes.len() || !row.is_empty() {
        if bytes.get(pos) == Some(&b'"') {
            let start = pos;
            pos += 1;
            let mut text = String::new();
            loop {
                let Some(length) = source[pos..].find('"') else { return Err(Error::at("comillas sin cerrar", source, start)) };
                text.push_str(&source[pos..pos + length]);
                pos += length + 1;
                if bytes.get(pos) != Some(&b'"') {
                    break;
                }
                text.push('"');
                pos += 1;
            }
            row.push(Field { text, quoted: true });
            if bytes.get(pos).is_some_and(|&next| next != delimiter && next != b'\n' && next != b'\r') {
                return Err(Error::at("sobra texto después de las comillas de cierre; dentro de un campo, escribe las comillas dobles", source, pos));
            }
        } else {
            let length = bytes[pos..].iter().position(|&byte| byte == delimiter || byte == b'\n' || byte == b'\r').unwrap_or(bytes.len() - pos);
            row.push(Field { text: source[pos..pos + length].into(), quoted: false });
            pos += length;
        }
        if bytes.get(pos) == Some(&delimiter) {
            pos += 1;
            if pos < bytes.len() {
                continue;
            }
            // A delimiter at the very end still leaves one empty field.
            row.push(Field::default());
        }
        pos += if source[pos..].starts_with("\r\n") { 2 } else { usize::from(pos < bytes.len()) };
        // Blank lines are not rows.
        if row.len() > 1 || !row[0].text.is_empty() || row[0].quoted {
            rows.push(std::mem::take(&mut row));
        }
        row.clear();
    }
    Ok(rows)
}

/// The delimiter that splits the first rows most consistently.
pub fn detect_delimiter(source: &str) -> char {
    // The sample may cut a quoted field, so it is only counted, not parsed.
    let mut sample = String::new();
    let mut in_quotes = false;
    for c in js::head(source, 20_000).chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                if in_quotes {
                    sample.push('x');
                }
            }
            _ if in_quotes => {}
            _ => sample.push(c),
        }
    }
    let lines: Vec<&str> = js::lines(&sample).into_iter().filter(|line| !line.is_empty()).take(20).collect();
    let mut best = (',', 0.0);
    for delimiter in DELIMITERS {
        let counts: Vec<usize> = lines.iter().map(|line| line.matches(delimiter).count()).collect();
        let Some(&first) = counts.first().filter(|&&first| first > 0) else { continue };
        let equal = counts.iter().filter(|&&count| count == first).count();
        let score = equal as f64 / counts.len() as f64 * 1000.0 + first.min(100) as f64;
        if score > best.1 {
            best = (delimiter, score);
        }
    }
    best.0
}

fn is_word(text: &str) -> bool {
    matches!(text, "true" | "false" | "null")
}

pub fn csv_to_json(source: &str, options: ReadOptions) -> Result<Converted> {
    let rows = parse_csv(source, options.delimiter.unwrap_or_else(|| detect_delimiter(source)))?;
    let mut warnings = Warnings::default();
    let node = |field: Field| -> Node {
        // Not every text that starts like JSON is JSON.
        if options.nested
            && field.text.trim_start_matches(js::is_space).starts_with(['[', '{'])
            && let Ok(node) = json::parse(&field.text)
        {
            return json::without_duplicates(node, &mut |_| {});
        }
        if options.detect_types && !field.quoted {
            if field.text.is_empty() {
                return Node::null();
            }
            if is_number(&field.text) || is_word(&field.text) {
                return Node::Literal(field.text);
            }
        }
        Node::string(&field.text)
    };
    let mut rows = rows.into_iter();
    let items: Vec<Node> = if options.header {
        let names = column_names(rows.next().unwrap_or_default(), &mut warnings);
        let mut items = Vec::with_capacity(rows.len());
        for (i, row) in rows.enumerate() {
            let (found, expected) = (row.len(), names.len());
            if found < expected {
                warnings.add("short", format!("Fila {}: tiene {found} de {expected} campos; los que faltan se omitieron", i + 2));
            }
            if found > expected {
                let message = format!("Fila {}: tiene {found} campos y solo hay {expected} columnas; los que sobran quedaron como columna_N", i + 2);
                warnings.add("long", message);
            }
            let entry = |(column, field): (usize, Field)| Entry::new(names.get(column).cloned().unwrap_or_else(|| format!("columna_{}", column + 1)), node(field));
            let entries: Vec<Entry> = row.into_iter().enumerate().map(entry).collect();
            items.push(Node::Object(if options.nested { nest(entries, &mut warnings) } else { entries }));
        }
        items
    } else {
        rows.map(|row| Node::Array(row.into_iter().map(node).collect())).collect()
    };
    let rows = items.len();
    Ok(Converted { output: json::stringify(&Node::Array(items), PRETTY), warnings: warnings.into_messages(), rows })
}

fn column_names(fields: Vec<Field>, warnings: &mut Warnings) -> Vec<String> {
    let mut used: HashSet<String> = HashSet::new();
    let name_of = |(i, Field { text, .. }): (usize, Field)| {
        let base = if text.is_empty() { format!("columna_{}", i + 1) } else { text.clone() };
        let mut name = base.clone();
        let mut n = 2;
        while used.contains(&name) {
            name = format!("{base}_{n}");
            n += 1;
        }
        if text.is_empty() {
            warnings.add("names", format!("La columna {} no tiene nombre, quedó como «{name}»", i + 1));
        } else if name != text {
            warnings.add("names", format!("La columna «{text}» está repetida, quedó como «{name}»"));
        }
        used.insert(name.clone());
        name
    };
    fields.into_iter().enumerate().map(name_of).collect()
}

fn nest(entries: Vec<Entry>, warnings: &mut Warnings) -> Vec<Entry> {
    let mut root: Vec<Entry> = Vec::with_capacity(entries.len());
    for entry in entries {
        let is_nested = entry.key.contains('.');
        if let Some(entry) = place(&mut root, entry) {
            if is_nested {
                warnings.add("nest", format!("La columna «{}» no se pudo anidar porque choca con otra", entry.key));
            }
            root.push(entry);
        }
    }
    root
}

/// Puts "a.b" inside "a". Gives the entry back when it clashes with another one.
fn place(root: &mut Vec<Entry>, entry: Entry) -> Option<Entry> {
    let parts: Vec<&str> = entry.key.split('.').collect();
    let (last, parents) = parts.split_last()?;
    if parts.contains(&"") {
        return Some(entry);
    }
    let mut target = root;
    for part in parents {
        let at = target.iter().position(|item| item.key == *part).unwrap_or_else(|| {
            target.push(Entry::new(*part, Node::Object(Vec::new())));
            target.len() - 1
        });
        match &mut target[at].value {
            Node::Object(entries) => target = entries,
            _ => return Some(entry),
        }
    }
    if target.iter().any(|item| item.key == *last) {
        return Some(entry);
    }
    let last = (*last).to_owned();
    target.push(Entry::new(last, entry.value));
    None
}

pub fn json_to_csv(source: &str, options: WriteOptions) -> Result<Converted> {
    let mut warnings = Warnings::default();
    let root = json::without_duplicates(json::parse(source)?, &mut |path| {
        warnings.add("duplicates", format!("{path}: clave repetida, se usó el último valor"));
    });
    let items = if let Node::Array(items) = root { items } else { vec![root] };
    let delimiter = options.delimiter;
    if items.is_empty() {
        return Ok(Converted { warnings: vec!["La lista está vacía".into()], ..Converted::default() });
    }
    // Without this, a row with a single empty value would read as a blank line.
    let line = |cells: Vec<String>| {
        let line = cells.join(&delimiter.to_string());
        if line.is_empty() { "\"\"".to_owned() } else { line }
    };
    let mut lines: Vec<String> = Vec::with_capacity(items.len() + 1);
    if items.iter().all(|item| matches!(item, Node::Array(_))) {
        if items.iter().any(|item| matches!(item, Node::Array(cells) if !cells.iter().all(Node::is_literal))) {
            warnings.add("json", "Los valores anidados quedaron como JSON dentro de la celda");
        }
        for item in &items {
            let Node::Array(cells) = item else { continue };
            lines.push(line(cells.iter().map(|cell| format_cell(cell, delimiter, &mut warnings)).collect()));
        }
    } else if items.iter().all(|item| matches!(item, Node::Object(_))) {
        let mut names: Vec<String> = Vec::new();
        let mut columns: HashMap<String, usize> = HashMap::new();
        let mut rows: Vec<Vec<Option<&Node>>> = Vec::with_capacity(items.len());
        for item in &items {
            let Node::Object(entries) = item else { continue };
            let mut row = Vec::new();
            collect(entries, "", options.flatten, &mut warnings, &mut |name, node| {
                let at = *columns.entry(name.to_owned()).or_insert_with(|| {
                    names.push(name.to_owned());
                    names.len() - 1
                });
                if row.len() <= at {
                    row.resize(at + 1, None);
                }
                row[at].replace(node).is_some()
            });
            rows.push(row);
        }
        if rows.iter().any(|row| row.iter().flatten().count() < names.len()) {
            warnings.add("missing", "No todos los objetos tienen las mismas claves: las que faltan quedaron vacías, igual que null");
        }
        if options.header {
            lines.push(names.iter().map(|name| quote(name, delimiter, name.is_empty())).collect::<Vec<_>>().join(&delimiter.to_string()));
        }
        for row in rows {
            let cell = |at: usize| row.get(at).copied().flatten().map(|node| format_cell(node, delimiter, &mut warnings)).unwrap_or_default();
            lines.push(line((0..names.len()).map(cell).collect()));
        }
    } else if items.iter().all(Node::is_literal) {
        if options.header {
            lines.push("valor".into());
        }
        for item in &items {
            lines.push(line(vec![format_cell(item, delimiter, &mut warnings)]));
        }
    } else {
        return Err(Error::new("La lista mezcla objetos, listas y valores sueltos. Debe tener un solo tipo de elemento para formar una tabla."));
    }
    Ok(Converted { output: lines.join("\n") + "\n", warnings: warnings.into_messages(), rows: items.len() })
}

/// Gives each column to `add`, which says whether it already had a value.
fn collect<'a>(entries: &'a [Entry], prefix: &str, flatten: bool, warnings: &mut Warnings, add: &mut dyn FnMut(&str, &'a Node) -> bool) {
    for Entry { key, value, .. } in entries {
        let name = format!("{prefix}{key}");
        match value {
            Node::Object(entries) if flatten && !entries.is_empty() => {
                collect(entries, &format!("{name}."), flatten, warnings, add);
                continue;
            }
            Node::Literal(_) => {}
            _ => warnings.add("json", "Las listas y los objetos que no se aplanan quedaron como JSON dentro de la celda"),
        }
        if add(&name, value) {
            warnings.add("clash", format!("La columna «{name}» sale de dos claves distintas; se usó la última"));
        }
    }
}

fn format_cell(node: &Node, delimiter: char, warnings: &mut Warnings) -> String {
    let Node::Literal(raw) = node else { return quote(&json::stringify(node, MINIFIED), delimiter, false) };
    match json::scalar(raw) {
        Scalar::Null => String::new(),
        Scalar::String(text) => {
            if text.starts_with(['=', '+', '-', '@']) {
                let shown = js::head(&text, 30);
                warnings.add("formula", format!("«{shown}» empieza como una fórmula: Excel y similares pueden ejecutarla al abrir el archivo"));
            }
            // Quoted so it is not mistaken for a number, a boolean or a missing value.
            quote(&text, delimiter, text.is_empty() || is_number(&text) || is_word(&text))
        }
        _ => raw.clone(),
    }
}

fn quote(text: &str, delimiter: char, force: bool) -> String {
    let needed = force || text.contains([delimiter, '"', '\r', '\n']) || text.starts_with(js::is_space) || text.ends_with(js::is_space);
    if needed { format!("\"{}\"", text.replace('"', "\"\"")) } else { text.into() }
}

pub fn show(ui: &mut Ui) {
    const NAMES: [&str; 5] = ["Detectar", "Coma (,)", "Punto y coma (;)", "Tabulador", "Barra (|)"];
    let (to_json, delimiter, header, detect_types, nested) = ui.flow(|ui| {
        let to_json = ui.segmented("direction", "Dirección", &["CSV a JSON", "JSON a CSV"]) == 0;
        let delimiter = if to_json {
            ui.select("read", "Separador", &NAMES).checked_sub(1)
        } else {
            Some(ui.select("write", "Separador", &NAMES[1..]))
        };
        let header = ui.check("header", "Primera fila con nombres", true);
        let detect_types = to_json && ui.check("types", "Detectar tipos", true);
        let nested = ui.check("nested", if to_json { "Anidar columnas a.b y celdas con JSON" } else { "Aplanar objetos en columnas a.b" }, true);
        (to_json, delimiter.map(|at| DELIMITERS[at]), header, detect_types, nested)
    });
    let source = ui.text("source");
    let result = if js::is_blank(&source) {
        Ok(Converted::default())
    } else if to_json {
        csv_to_json(&source, ReadOptions { delimiter, header, detect_types, nested })
    } else {
        json_to_csv(&source, WriteOptions { delimiter: delimiter.unwrap_or(','), header, flatten: nested })
    };
    let is_invalid = result.is_err();
    let result = match result {
        Ok(mut result) => {
            ui.warnings(std::mem::take(&mut result.warnings));
            result
        }
        Err(error) => {
            ui.error(&error, "source");
            Converted::default()
        }
    };
    ui.split(|ui| {
        let placeholder = if to_json { "id,nombre\n1,Ana\n2,\"Pérez, Luis\"" } else { r#"[{"id": 1, "nombre": "Ana"}]"# };
        ui.panel("source", "Entrada").lines(16).invalid(is_invalid).placeholder(placeholder);
        ui.output("Resultado", result.output).lines(16).save(if to_json { "datos.json" } else { "datos.csv" });
    });
    let mut note = String::new();
    if result.rows > 0 {
        note = format!("{} {}. ", group(result.rows as u64), if result.rows == 1 { "fila" } else { "filas" });
    }
    if detect_types {
        note.push_str("Lo que va entre comillas y los números con ceros a la izquierda quedan como texto; un campo vacío sin comillas es null.");
    }
    ui.note(note.trim_end());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    const READ: ReadOptions = ReadOptions { delimiter: None, header: true, detect_types: true, nested: true };
    const WRITE: WriteOptions = WriteOptions { delimiter: ',', header: true, flatten: true };

    fn texts(source: &str) -> Vec<Vec<String>> {
        parse_csv(source, ',').unwrap().into_iter().map(|row| row.into_iter().map(|field| field.text).collect()).collect()
    }

    fn min(json: &str) -> String {
        json::stringify(&json::parse(json).unwrap(), MINIFIED)
    }

    fn read(source: &str, options: ReadOptions) -> (String, Vec<String>) {
        let converted = csv_to_json(source, options).unwrap();
        (min(&converted.output), converted.warnings)
    }

    fn write(source: &str, options: WriteOptions) -> (String, Vec<String>) {
        let converted = json_to_csv(source, options).unwrap();
        (converted.output, converted.warnings)
    }

    #[test]
    fn reads_quotes_delimiters_and_line_breaks_inside_fields() {
        assert_eq!(texts("a,\"b,1\",\"c \"\"x\"\"\"\r\n\"line 1\nline 2\",,\r\n"), [["a", "b,1", "c \"x\""], ["line 1\nline 2", "", ""]]);
    }

    #[test]
    fn handles_every_ending_and_blank_lines() {
        assert_eq!(texts("a\rb\r\n\nc"), [["a"], ["b"], ["c"]]);
        assert_eq!(texts("\u{feff}a,b"), [["a", "b"]]);
        assert_eq!(texts("a,"), [["a", ""]]);
        assert_eq!(texts("\"\""), [[""]]);
        assert!(texts("").is_empty());
    }

    #[test]
    fn reports_broken_quotes_with_their_position() {
        assert_eq!(parse_csv("a\n\"b", ',').unwrap_err().message, "Línea 2, columna 1: comillas sin cerrar");
        assert!(parse_csv("\"a\"b", ',').unwrap_err().message.starts_with("Línea 1, columna 4"));
        assert_eq!(texts("a \"b\" c"), [["a \"b\" c"]]);
    }

    #[test]
    fn detects_the_delimiter_ignoring_quoted_text() {
        assert_eq!(detect_delimiter("a;b\n\"x,y,z\";1,5"), ';');
        assert_eq!(detect_delimiter("a\tb\n1\t2"), '\t');
        assert_eq!(detect_delimiter("solo"), ',');
    }

    #[test]
    fn detects_types_without_touching_codes_or_quoted_text() {
        let (output, _) = read("id,zip,big,ok,none,txt\n1,007,12345678901234567890,true,,\"5\"", READ);
        assert_eq!(output, r#"[{"id":1,"zip":"007","big":12345678901234567890,"ok":true,"none":null,"txt":"5"}]"#);
        assert_eq!(read("a\n1", ReadOptions { detect_types: false, ..READ }).0, r#"[{"a":"1"}]"#);
    }

    #[test]
    fn nests_dotted_columns_and_json_cells() {
        assert_eq!(read("a.b,a.c,d,e\n1,2,\"[1,{\"\"x\"\":2}]\",[no", READ).0, r#"[{"a":{"b":1,"c":2},"d":[1,{"x":2}],"e":"[no"}]"#);
        let (output, warnings) = read("a,a.b\n1,2", READ);
        assert_eq!((&*output, warnings.len()), (r#"[{"a":1,"a.b":2}]"#, 1));
    }

    #[test]
    fn works_without_header() {
        assert_eq!(read("a,1\nb,2", ReadOptions { header: false, ..READ }).0, r#"[["a",1],["b",2]]"#);
    }

    #[test]
    fn warns_about_uneven_rows_and_bad_names() {
        let (output, warnings) = read("a,a,\n1\n1,2,3,4", READ);
        assert_eq!(output, r#"[{"a":1},{"a":1,"a_2":2,"columna_3":3,"columna_4":4}]"#);
        assert_eq!(warnings.len(), 4);
    }

    #[test]
    fn joins_columns_flattens_objects_and_keeps_lists_as_json() {
        let (output, warnings) = write(r#"[{"a":{"b":1},"t":[1,"x"]},{"c":"x,\"y\"\nz","a":{"b":null}}]"#, WRITE);
        assert_eq!(output, "a.b,t,c\n1,\"[1,\"\"x\"\"]\",\n,,\"x,\"\"y\"\"\nz\"\n");
        assert_eq!(warnings.len(), 2);
        assert_eq!(write(r#"[{"a":{"b":1}}]"#, WriteOptions { flatten: false, ..WRITE }).0, "a\n\"{\"\"b\"\":1}\"\n");
    }

    #[test]
    fn round_trips() {
        let value = r#"[{"id":1,"name":"ñ \"q\", ; | \t","code":"007","num":"5","t":"true","empty":"","none":null,"nested":{"x":[1,{"y":2}],"z":{"w":false}},"multi":"a\r\nb\n"},{"id":-2.5,"name":" x ","code":"","num":"","t":"null","empty":"a","none":1,"nested":{"x":[],"z":{"w":true}},"multi":"{"}]"#;
        for delimiter in DELIMITERS {
            let (csv, _) = write(value, WriteOptions { delimiter, ..WRITE });
            assert_eq!(read(&csv, ReadOptions { delimiter: Some(delimiter), ..READ }).0, value);
        }
    }

    #[test]
    fn accepts_one_object_lists_of_lists_and_plain_values() {
        assert_eq!(write(r#"{"a":1}"#, WRITE).0, "a\n1\n");
        assert_eq!(write(r#"[[1,2],["x",null]]"#, WRITE).0, "1,2\nx,\n");
        assert_eq!(write("[1,null]", WRITE).0, "valor\n1\n\"\"\n");
        assert_eq!(write(r#"[{"a":1}]"#, WriteOptions { header: false, ..WRITE }).0, "1\n");
        assert!(json_to_csv(r#"[1,{"a":1}]"#, WRITE).unwrap_err().message.contains("mezcla"));
    }

    #[test]
    fn warns_about_formulas() {
        assert!(write(r#"[{"a":"=1+1"}]"#, WRITE).1.concat().contains("fórmula"));
        assert_eq!(write(r#"[{"a":-1}]"#, WRITE).1, [""; 0]);
    }

    #[test]
    fn shows_the_options_of_each_direction() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "a;b\n1;2");
        assert_eq!(min(tool.output("Resultado")), r#"[{"a":1,"b":2}]"#);
        assert!(tool.view.find("note").unwrap().text.starts_with("1 fila. Lo que va"));
        tool.choose("direction", 1).type_in("source", r#"[{"a":1}]"#);
        assert_eq!(tool.output("Resultado"), "a\n1\n");
        assert!(tool.view.find("types").is_none());
    }
}
