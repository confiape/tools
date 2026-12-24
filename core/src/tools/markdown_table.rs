use std::sync::LazyLock;

use regex::Regex;

use crate::ui::{Event, Ui};
use crate::{Error, Result, js};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    None,
    Left,
    Center,
    Right,
}

const ALIGNMENTS: [Align; 4] = [Align::None, Align::Left, Align::Center, Align::Right];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// The first row is the header. Every row has one cell per column.
    pub rows: Vec<Vec<String>>,
    pub align: Vec<Align>,
}

impl Default for Table {
    fn default() -> Self {
        Self::empty(3, 3)
    }
}

impl Table {
    pub fn empty(columns: usize, rows: usize) -> Self {
        Self { rows: vec![vec![String::new(); columns]; rows], align: vec![Align::None; columns] }
    }

    fn add_row(&mut self) {
        self.rows.push(vec![String::new(); self.align.len()]);
    }
}

/// A cell has to stay on one line, and its pipes cannot end it.
pub fn escape_cell(text: &str) -> String {
    let text = js::trim(text).replace("\r\n", "<br>").replace(['\r', '\n'], "<br>");
    // Renderers disagree about "\\|", so those two characters are written as entities.
    text.split("\\|").map(|part| part.replace('|', "\\|")).collect::<Vec<_>>().join("&#92;&#124;")
}

pub fn to_markdown(table: &Table, pretty: bool) -> String {
    let cells: Vec<Vec<String>> = table.rows.iter().map(|row| row.iter().map(|cell| escape_cell(cell)).collect()).collect();
    let length = |text: &str| text.chars().count();
    let width = |column: usize| cells.iter().map(|row| length(&row[column])).max().unwrap_or(0).max(3);
    let widths: Vec<usize> = (0..table.align.len()).map(|column| if pretty { width(column) } else { 3 }).collect();
    let pad = |(column, text): (usize, &String)| {
        let missing = if pretty { widths[column] - length(text) } else { 0 };
        let before = match table.align[column] {
            Align::Right => missing,
            Align::Center => missing / 2,
            _ => 0,
        };
        format!("{}{text}{}", " ".repeat(before), " ".repeat(missing - before))
    };
    let rule = |(column, align): (usize, &Align)| {
        let left = if matches!(align, Align::Left | Align::Center) { ':' } else { '-' };
        let right = if matches!(align, Align::Right | Align::Center) { ':' } else { '-' };
        format!("{left}{}{right}", "-".repeat(widths[column] - 2))
    };
    let line = |parts: Vec<String>| format!("| {} |\n", parts.join(" | "));
    let mut out = String::new();
    for (i, row) in cells.iter().enumerate() {
        out.push_str(&line(row.iter().enumerate().map(pad).collect()));
        if i == 0 {
            out.push_str(&line(table.align.iter().enumerate().map(rule).collect()));
        }
    }
    out
}

fn split_row(line: &str) -> Vec<String> {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
    let line = js::trim(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = line.strip_prefix('|').unwrap_or(line).chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('|') => cell.push('|'),
                other => {
                    cell.push('\\');
                    cell.extend(other);
                }
            },
            '|' => cells.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    // A final pipe closes the last cell instead of opening another one.
    if !js::is_blank(&cell) || cells.is_empty() {
        cells.push(cell);
    }
    cells.iter().map(|cell| BREAK.replace_all(&js::trim(cell).replace("&#124;", "|").replace("&#92;", "\\"), "\n").into_owned()).collect()
}

/// Reads the first table found in a Markdown text.
pub fn parse_table(markdown: &str) -> Result<Table> {
    static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?\s*$").unwrap());
    let lines = js::lines(markdown);
    for (i, pair) in lines.windows(2).enumerate() {
        let [header, rule] = pair else { continue };
        if !header.contains('|') || !RULE.is_match(rule) {
            continue;
        }
        let align = |cell: String| match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::None,
        };
        let align: Vec<Align> = split_row(rule).into_iter().map(align).collect();
        let names = split_row(header);
        if names.len() != align.len() {
            continue;
        }
        let mut rows = vec![names];
        for line in lines[i + 2..].iter().take_while(|line| !js::is_blank(line)) {
            let mut cells = split_row(line);
            // As in GitHub: missing cells are empty and the extra ones are dropped.
            cells.resize(align.len(), String::new());
            rows.push(cells);
        }
        return Ok(Table { rows, align });
    }
    Err(Error::new("No se encontró ninguna tabla. Debe tener una fila de títulos y, debajo, una de guiones: | --- | --- |"))
}

#[derive(Default)]
struct State {
    table: Table,
    error: Option<Error>,
    /// Changes when the cells do without the user typing in them.
    revision: u32,
}

pub fn show(ui: &mut Ui) {
    let mut state = ui.state::<State>();
    let table = &mut state.table;
    let index = |id: Option<String>| id.and_then(|id| id.parse::<usize>().ok());
    if ui.clicked("add-row") {
        table.add_row();
    } else if ui.clicked("add-column") {
        table.align.push(Align::None);
        table.rows.iter_mut().for_each(|row| row.push(String::new()));
    } else if ui.clicked("empty") {
        *table = Table::default();
    } else if let Some(row) = index(ui.clicked_with("remove-row:")).filter(|row| (1..table.rows.len()).contains(row)) {
        table.rows.remove(row);
    } else if let Some(column) = index(ui.clicked_with("remove-column:")).filter(|&column| column < table.align.len() && table.align.len() > 1) {
        table.align.remove(column);
        table.rows.iter_mut().for_each(|row| {
            row.remove(column);
        });
    }
    let is_typing = matches!(ui.event_of("grid"), Some(Event::Cell(..)));
    let mut focus = None;
    match ui.event_of("grid") {
        Some(Event::Cell(row, column, text)) => {
            if let Some(cell) = table.rows.get_mut(*row).and_then(|row| row.get_mut(*column)) {
                text.clone_into(cell);
            }
        }
        Some(Event::Enter(row, column)) => {
            if row + 1 >= table.rows.len() {
                table.add_row();
            }
            focus = Some(format!("grid:{}:{column}", row + 1));
        }
        _ => {}
    }
    for column in 0..table.align.len() {
        if let Some(Event::Choose(choice)) = ui.event_of(&format!("align:{column}")) {
            table.align[column] = ALIGNMENTS[(*choice).min(3)];
        }
    }
    if ui.changed("markdown") {
        state.error = None;
    }
    if ui.clicked("import") {
        match parse_table(&ui.text("markdown")) {
            Ok(new) => {
                *table = new;
                state.error = None;
                ui.set_text("markdown", "");
            }
            Err(error) => state.error = Some(error),
        }
    }
    if !is_typing {
        state.revision += 1;
    }
    let table = &state.table;
    let align = table.align.iter().map(|align| ALIGNMENTS.iter().position(|known| known == align).unwrap_or(0) as f32).collect();
    ui.grid("grid", &table.rows, &["Sin alinear", "Izquierda", "Centro", "Derecha"], align, state.revision);
    if let Some(id) = focus {
        ui.focus(&id, 0, 0);
    }
    let pretty = ui.flow(|ui| {
        ui.button("add-row", "Fila", "plus");
        ui.button("add-column", "Columna", "plus");
        ui.button("empty", "Vaciar", "");
        ui.check("pretty", "Alinear el texto", true)
    });
    ui.note("Enter pasa a la fila de abajo y Mayús+Enter agrega una línea dentro de la celda.");
    ui.output("Markdown", to_markdown(table, pretty)).lines(8);
    if ui.details("importing", "Importar una tabla de Markdown") {
        if let Some(error) = &state.error {
            ui.error(error, "");
        }
        let is_blank = js::is_blank(&ui.text("markdown"));
        ui.panel("markdown", "Tabla para importar").lines(6).invalid(state.error.is_some()).placeholder("| a | b |\n| --- | --- |\n| 1 | 2 |");
        ui.flow(|ui| {
            ui.button("import", "Importar y reemplazar la tabla", "").disabled(is_blank);
        });
    }
    ui.keep(state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn table(rows: &[&[&str]], align: &[Align]) -> Table {
        Table { rows: rows.iter().map(|row| row.iter().map(|&cell| cell.into()).collect()).collect(), align: align.to_vec() }
    }

    #[test]
    fn aligns_the_columns() {
        let rows: &[&[&str]] = &[&["a", "bb"], &["ccccc", "1"]];
        assert_eq!(to_markdown(&table(rows, &[Align::None, Align::Right]), true), "| a     |  bb |\n| ----- | --: |\n| ccccc |   1 |\n");
        assert_eq!(to_markdown(&table(rows, &[Align::Left, Align::Center]), false), "| a | bb |\n| :-- | :-: |\n| ccccc | 1 |\n");
    }

    #[test]
    fn escapes_pipes_and_line_breaks() {
        assert_eq!(escape_cell(" a|b\nc "), "a\\|b<br>c");
        assert_eq!(escape_cell("a\\|b"), "a&#92;&#124;b");
    }

    #[test]
    fn is_read_by_a_real_parser_as_the_same_cells() {
        use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
        let source = to_markdown(&table(&[&["h", "i"], &["a|b|", "\\|"], &["`x|y`", "\\"]], &[Align::None; 2]), true);
        let mut cells = Vec::new();
        for event in Parser::new_ext(&source, Options::ENABLE_TABLES) {
            match event {
                Event::Start(Tag::TableCell) => cells.push(String::new()),
                Event::Text(text) | Event::Code(text) => cells.last_mut().unwrap().push_str(&text),
                Event::End(TagEnd::Table) => break,
                _ => {}
            }
        }
        assert_eq!(cells, ["h", "i", "a|b|", "\\|", "x|y", "\\"]);
    }

    #[test]
    fn round_trips() {
        let sample = table(
            &[&["Nombre", "Año", "x"], &["a|b", "2024", "línea 1\nlínea 2"], &["", "ñ🚀", "c:\\dir\\"]],
            &[Align::None, Align::Right, Align::Center],
        );
        for table in [sample, Table::empty(3, 2)] {
            for pretty in [true, false] {
                assert_eq!(parse_table(&to_markdown(&table, pretty)).unwrap(), table);
            }
        }
    }

    #[test]
    fn accepts_text_around_no_outer_pipes_and_uneven_rows() {
        let found = parse_table("# x\n\na | b\n:-- | --:\n1\n1 | 2 | 3\n\nfin | x").unwrap();
        assert_eq!(found, table(&[&["a", "b"], &["1", ""], &["1", "2"]], &[Align::Left, Align::Right]));
        for text in ["", "hola", "a | b\n1 | 2", "| a |\n| --- | --- |", "título\n---"] {
            assert!(parse_table(text).unwrap_err().message.contains("ninguna tabla"), "{text}");
        }
    }

    #[test]
    fn edits_the_table() {
        let mut tool = Driver::new(show);
        tool.send("grid", Event::Cell(2, 1, "z".into())).send("grid", Event::Enter(2, 1));
        assert_eq!(tool.view.focus.as_ref().unwrap().id, "grid:3:1");
        assert_eq!(tool.output("Markdown").lines().count(), 5);
        tool.click("add-column").check("pretty", false);
        assert!(tool.output("Markdown").contains("|  | z |  |  |"));
        tool.check("importing", true).type_in("markdown", "x").click("import");
        assert!(tool.error().is_some());
        tool.type_in("markdown", "| a |\n| -: |").click("import");
        assert_eq!(tool.output("Markdown"), "| a |\n| --: |\n");
        assert_eq!(tool.error(), None);
    }
}
