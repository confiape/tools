use std::collections::{HashMap, HashSet};

use crate::error::Lines;
use crate::json::{self, PRETTY};
use crate::ui::{Cell, Row, Tone, Ui};
use crate::warnings::Warnings;
use crate::yaml::{Content, Document, Node, Style, Value, parse, to_json};
use crate::{Error, Result, js};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub is_error: bool,
    pub line: usize,
    pub column: usize,
    pub offset: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Line where the document starts.
    pub line: usize,
    /// For Kubernetes objects, kind and name; otherwise, what the document holds.
    pub description: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub problems: Vec<Problem>,
    pub documents: Vec<Summary>,
}

impl Report {
    pub fn errors(&self) -> usize {
        self.problems.iter().filter(|problem| problem.is_error).count()
    }
}

pub fn validate(source: &str) -> Result<Report> {
    let lines = Lines::new(source);
    // Repeated keys are checked below, to say where the first one is.
    let documents = parse(source, false)?;
    let mut problems = Vec::new();
    let mut add = |is_error, offset, message| {
        let (line, column) = lines.position(source, offset);
        problems.push(Problem { is_error, line, column, offset, message });
    };
    for document in &documents {
        document.errors.iter().for_each(|problem| add(true, problem.offset, problem.reason()));
        document.warnings.iter().for_each(|problem| add(false, problem.offset, problem.reason()));
        let mut checker = Checker { source, lines: &lines, anchors: HashSet::new(), report: &mut add };
        checker.visit(&document.content, false);
    }
    problems.sort_by_key(|problem| problem.offset);
    let summary = |document: &Document| Summary { line: lines.position(source, document.content.start).0, description: describe(&document.content) };
    Ok(Report { problems, documents: documents.iter().map(summary).collect() })
}

/// What the parser accepts but is wrong or misleading: repeated keys, unknown
/// aliases and old booleans.
struct Checker<'a, F> {
    source: &'a str,
    lines: &'a Lines,
    anchors: HashSet<&'a str>,
    report: &'a mut F,
}

impl<'a, F: FnMut(bool, usize, String)> Checker<'a, F> {
    fn visit(&mut self, node: &'a Node, is_key: bool) {
        if !node.anchor.is_empty() {
            self.anchors.insert(&node.anchor);
        }
        match &node.content {
            Content::Alias(name) if !self.anchors.contains(&**name) => {
                (self.report)(true, node.start, format!("el alias *{name} no tiene un ancla &{name} antes"));
            }
            Content::Scalar { value: Value::Text(text), style: Style::Plain, .. } => {
                // Only values: "on:" as a key is normal in GitHub Actions.
                let is_old_boolean = ["yes", "no", "on", "off"].iter().any(|word| text.eq_ignore_ascii_case(word));
                if !is_key && is_old_boolean {
                    let message = format!("«{text}» es texto en YAML 1.2, pero un booleano en YAML 1.1; usa comillas o true/false");
                    (self.report)(false, node.start, message);
                }
            }
            Content::Seq(items) => items.iter().for_each(|item| self.visit(item, false)),
            Content::Map(pairs) => {
                let mut seen: HashMap<String, usize> = HashMap::new();
                for pair in pairs {
                    if let Content::Scalar { value, source, .. } = &pair.key.content {
                        self.check_key(&mut seen, value, source, pair.key.start);
                    }
                    self.visit(&pair.key, true);
                    if let Some(value) = &pair.value {
                        self.visit(value, false);
                    }
                }
            }
            _ => {}
        }
    }

    fn check_key(&mut self, seen: &mut HashMap<String, usize>, value: &Value, name: &str, start: usize) {
        // Several "<<" are common and accepted by most programs.
        if matches!(value, Value::Text(text) if text == "<<") {
            return;
        }
        match seen.get(&format!("{value:?}")) {
            None => {
                seen.insert(format!("{value:?}"), start);
            }
            Some(&first) => {
                let line = self.lines.position(self.source, first).0;
                let message = format!("la clave «{name}» ya está en la línea {line}; muchos programas lo rechazan y otros usan solo el último valor");
                (self.report)(false, start, message);
            }
        }
    }
}

fn describe(node: &Node) -> String {
    let count = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    match &node.content {
        Content::Map(pairs) => match node.get("kind").and_then(Node::as_text) {
            Some(kind) => match node.get("metadata").and_then(|metadata| metadata.get("name")).and_then(Node::as_text) {
                Some(name) => format!("{kind} {name}"),
                None => kind.to_owned(),
            },
            None => format!("mapa con {}", count(pairs.len(), "clave", "claves")),
        },
        Content::Seq(items) => format!("lista con {}", count(items.len(), "elemento", "elementos")),
        Content::Alias(_) => "alias".into(),
        _ if node.is_null() => "vacío".into(),
        _ => "un solo valor".into(),
    }
}

/// What the YAML means once read, as JSON, with warnings.
pub fn interpret(source: &str) -> Result<(String, Vec<String>)> {
    let mut warnings = Warnings::default();
    let node = to_json(source, &mut warnings)?;
    Ok((json::stringify(&node, PRETTY), warnings.into_messages()))
}

const LIMIT: usize = 100;

pub fn show(ui: &mut Ui) {
    let source = ui.text("source");
    let report: Option<std::result::Result<Report, Error>> = (!js::is_blank(&source)).then(|| validate(&source));
    if let Some(Ok(report)) = &report
        && let Some(index) = ui.clicked_with("problem:").and_then(|index| index.parse::<usize>().ok())
        && let Some(problem) = report.problems.get(index)
    {
        let next = source[problem.offset..].chars().next().map_or(0, char::len_utf8);
        ui.focus("source", problem.offset, problem.offset + next);
    }
    let errors = report.as_ref().map_or(0, |report| report.as_ref().map_or(1, Report::errors));
    ui.panel("source", "YAML").lines(14).invalid(errors > 0).placeholder("clave: valor\nlista:\n  - uno\n  - dos\n---\notro: documento");
    let report = match report {
        None => return,
        Some(Err(error)) => {
            ui.error(&error, "");
            return;
        }
        Some(Ok(report)) => report,
    };
    let warnings = report.problems.len() - errors;
    let count = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    let extra = if warnings > 0 { format!(", {}", count(warnings, "aviso", "avisos")) } else { String::new() };
    if errors > 0 {
        ui.error(&Error::new(format!("No es válido: {}{extra}", count(errors, "error", "errores"))), "");
    } else {
        ui.success(&format!("YAML válido, {}{extra}", count(report.documents.len(), "documento", "documentos")));
    }
    if !report.problems.is_empty() {
        let row = |(i, problem): (usize, &Problem)| {
            let (name, tone) = if problem.is_error { ("Error", Tone::Danger) } else { ("Aviso", Tone::Warning) };
            let place = Cell { button: format!("problem:{i}"), ..Cell::mono(format!("{}:{}", problem.line, problem.column)) };
            Row::from(vec![Cell::bold(name).tone(tone), place, Cell::new(&problem.message)])
        };
        ui.table("problems", &[], &[56.0, 90.0, 1.0], report.problems.iter().enumerate().take(LIMIT).map(row).collect());
        if report.problems.len() > LIMIT {
            ui.note(&format!("Y {} más.", report.problems.len() - LIMIT));
        }
    }
    if report.documents.len() > 1 {
        ui.heading("Documentos");
        let row = |(i, document): (usize, &Summary)| {
            Row::from(vec![Cell::new(format!("{}.", i + 1)), Cell::new(&document.description), Cell::new(format!("línea {}", document.line)).tone(Tone::Muted)])
        };
        ui.table("documents", &[], &[40.0, 1.0, 90.0], report.documents.iter().enumerate().take(LIMIT).map(row).collect());
    }
    if errors == 0 {
        // With repeated keys the text has no single meaning.
        match interpret(&source) {
            Ok((json, messages)) => {
                ui.warnings(messages);
                ui.output("Cómo se interpreta (JSON)", json);
            }
            Err(error) if warnings == 0 => {
                ui.error(&error, "");
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn brief(source: &str) -> Vec<String> {
        let name = |problem: &Problem| if problem.is_error { "error" } else { "warning" };
        validate(source).unwrap().problems.iter().map(|problem| format!("{} {}:{}", name(problem), problem.line, problem.column)).collect()
    }

    #[test]
    fn accepts_valid_documents_and_describes_them() {
        let report = validate("apiVersion: v1\nkind: Service\nmetadata:\n  name: web\n---\n- 1\n- 2\n---\n# nothing\n---\nhola").unwrap();
        assert_eq!(report.problems, []);
        let documents: Vec<_> = report.documents.iter().map(|document| (document.line, &*document.description)).collect();
        assert_eq!(documents[..2], [(1, "Service web"), (6, "lista con 2 elementos")]);
        assert_eq!(documents[2].1, "vacío");
        assert_eq!(documents[3], (11, "un solo valor"));
    }

    #[test]
    fn finds_errors_in_every_document() {
        assert!(validate("a: 1\nb: \"x\n---\nok: 1\n---\nc:\n\t- 1\n").unwrap().errors() > 0);
        let found = brief("a: 1\n---\nb: [1\n");
        assert!(found.len() == 1 && (found[0].starts_with("error 3:") || found[0].starts_with("error 4:")), "{found:?}");
        let found = brief("a: b: c");
        assert!(found.len() == 1 && found[0].starts_with("error 1:"), "{found:?}");
        assert_eq!(brief("a: *nope\nb: &nope 1\nc: *nope"), ["error 1:4"]);
    }

    #[test]
    fn warns_about_every_repeated_key() {
        let report = validate("a: 1\nb:\n  c: 1\n  c: 2\na: 3\na: 4\n<<: {}\n<<: {}").unwrap();
        assert_eq!(report.errors(), 0);
        let places: Vec<_> = report.problems.iter().map(|problem| (problem.line, problem.column)).collect();
        assert_eq!(places, [(4, 3), (5, 1), (6, 1)]);
        assert!(report.problems[0].message.contains("«c» ya está en la línea 3"));
    }

    #[test]
    fn warns_about_old_booleans_in_values_only() {
        assert_eq!(brief("on: push\na: no\nb: \"no\"\nc: [off]"), ["warning 2:4", "warning 4:5"]);
    }

    #[test]
    fn warns_about_unknown_tags() {
        assert_eq!(brief("a: !Ref x"), ["warning 1:4"]);
    }

    #[test]
    fn fails_cleanly_on_extreme_nesting() {
        // With the stack that the app gives to each tool. The one of a test is too small for this on Windows.
        let work = || assert!(validate(&"[".repeat(100_000)).unwrap_err().message.contains("anidamiento"));
        std::thread::Builder::new().stack_size(64 << 20).spawn(work).unwrap().join().unwrap();
    }

    #[test]
    fn accepts_an_empty_text() {
        assert_eq!(validate("").unwrap().errors(), 0);
    }

    #[test]
    fn shows_how_it_is_read() {
        assert_eq!(interpret("a: &x 1\nb: *x").unwrap().0, "{\n  \"a\": 1,\n  \"b\": 1\n}");
        let mut tool = Driver::new(show);
        tool.type_in("source", "a: 1\na: 2");
        assert_eq!(tool.view.find("success").unwrap().text.as_ref(), "YAML válido, 1 documento, 1 aviso");
        tool.click("problem:0");
        assert_eq!(tool.view.focus.as_ref().map(|focus| (focus.start, focus.end)), Some((5, 6)));
        tool.type_in("source", "a: [1");
        assert_eq!(tool.error(), Some("No es válido: 1 error"));
    }
}
