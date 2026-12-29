use std::io::{Cursor, Write};

use zip::write::{SimpleFileOptions, ZipWriter};

use super::*;
use crate::files::disk::tests::{Scratch, list};
use crate::files::{Task as Any, perform};

const TYPES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Workbook with the XML inside of each sheet, and with styles 1 (date), 2 (percentage) and 3 (money).
pub fn workbook(sheets: &[(&str, &str)], shared: &[&str]) -> Vec<u8> {
    let list: String = sheets.iter().enumerate().map(|(at, (name, _))| format!(r#"<sheet name="{name}" sheetId="{}" r:id="r{at}"{}/>"#, at + 1, if name.starts_with("oculta") { r#" state="hidden""# } else { "" })).collect();
    let relations: String = (0..sheets.len()).map(|at| format!(r#"<Relationship Id="r{at}" Type="{TYPES}/worksheet" Target="worksheets/s{at}.xml"/>"#)).collect();
    let mut parts = vec![
        ("_rels/.rels".to_owned(), format!(r#"<Relationships><Relationship Id="a" Type="{TYPES}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#)),
        ("xl/workbook.xml".into(), format!(r#"<?xml version="1.0"?><workbook xmlns:r="{TYPES}"><sheets>{list}</sheets></workbook>"#)),
        (
            "xl/_rels/workbook.xml.rels".into(),
            format!(r#"<Relationships>{relations}<Relationship Id="s" Type="{TYPES}/styles" Target="/xl/styles.xml"/><Relationship Id="t" Type="{TYPES}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#),
        ),
        (
            "xl/styles.xml".into(),
            r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="&quot;S/&quot; #,##0.00"/></numFmts><cellStyleXfs><xf numFmtId="9"/></cellStyleXfs>
               <cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="9"/><xf numFmtId="164"/></cellXfs><cellStyles/></styleSheet>"#
                .into(),
        ),
        ("xl/sharedStrings.xml".into(), format!("<sst>{}</sst>", shared.iter().map(|text| format!("<si>{text}</si>")).collect::<String>())),
    ];
    parts.extend(sheets.iter().enumerate().map(|(at, (_, content))| (format!("xl/worksheets/s{at}.xml"), format!("<worksheet>{content}</worksheet>"))));
    zipped(&parts.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect::<Vec<_>>())
}

/// Sheet where each cell has a number with its row and its column.
pub fn numbers(rows: u32, columns: u32) -> String {
    let row = |row: u32| format!("<row>{}</row>", (0..columns).map(|column| format!("<c><v>{}</v></c>", (row + 1) * 100 + column)).collect::<String>());
    format!("<sheetData>{}</sheetData>", (0..rows).map(row).collect::<String>())
}

/// A workbook with something of everything.
pub fn sample() -> Vec<u8> {
    let first = r#"<sheetFormatPr defaultColWidth="9"/><cols><col min="2" max="3" width="20.5"/></cols><sheetData>
        <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="D1" t="s"><v>2</v></c></row>
        <row r="3"><c r="A3" s="1"><v>45297</v></c><c r="B3" s="2"><v>0.256</v></c><c r="C3" s="3"><f>A1*2</f><v>1234.5</v></c><c r="D3" t="b"><v>1</v></c></row>
        <row r="4"><c r="A4" t="e"><v>#N/A</v></c><c r="B4" t="str"><f>"a"&amp;"b"</f><v>a&lt;b &#241;</v></c><c r="C4" t="inlineStr"><is><r><t>en </t></r><r><t>línea</t></r></is></c><c r="D4" s="2"/></row>
        </sheetData><mergeCells/>"#;
    let shared = ["<t>Fecha</t>", "<r><t>Avance </t></r><r><t xml:space=\"preserve\">total</t></r><rPh><t>no</t></rPh>", "<t>dos_x000D_\nlíneas, \"sí\"</t>"];
    workbook(&[("Ventas", first), ("oculta", &numbers(2, 2)), ("Números", &numbers(120, 30))], &shared)
}

fn run(scratch: &Scratch, content: impl AsRef<[u8]>, task: Task) -> std::result::Result<Found, String> {
    let path = scratch.file("libro.xlsx", content);
    perform(Any::Sheet(task), &[Input::from_path(&path)], &scratch.0).remove(0)
}

fn shown(content: impl AsRef<[u8]>, sheet: Option<usize>, from: Place, size: Option<Place>) -> Shown {
    match run(&Scratch::new(), content, Task::Show { sheet, from, size }) {
        Ok(Found::Sheet(shown)) => shown,
        other => panic!("{other:?}"),
    }
}

fn error(content: impl AsRef<[u8]>) -> String {
    run(&Scratch::new(), content, Task::Show { sheet: None, from: (0, 0), size: None }).unwrap_err()
}

fn text(shown: &Shown, cell: &str) -> String {
    shown.cells.iter().find(|found| Some(found.place) == place(cell)).map(|cell| cell.text.clone()).unwrap_or_default()
}

#[test]
fn names_the_cells() {
    assert_eq!([0, 25, 26, 701, 702, 16_383].map(letters), ["A", "Z", "AA", "ZZ", "AAA", "XFD"]);
    assert_eq!([(0, 0), (6, 1), (1_048_575, 16_383)].map(name), ["A1", "B7", "XFD1048576"]);
    assert_eq!([" b7 ", "XFD1048576", "12", "C"].map(place), [Some((6, 1)), Some((1_048_575, 16_383)), Some((11, 0)), Some((0, 2))]);
    assert!(["", "A0", "XFE1", "A1048577", "7B", "A1:B2", "ñ1", "ABCD1", "99999999"].iter().all(|name| place(name).is_none()));
}

#[test]
fn shows_every_kind_of_cell() {
    let shown = shown(sample(), None, (0, 0), None);
    assert_eq!(shown.sheets.iter().map(|sheet| (&*sheet.name, sheet.is_hidden)).collect::<Vec<_>>(), [("Ventas", false), ("oculta", true), ("Números", false)]);
    assert_eq!((shown.sheet, shown.size, shown.widths[..4].to_vec()), (0, (4, 4), vec![9.0, 20.5, 20.5, 9.0]));
    let cells = ["A1", "B1", "C1", "D1", "A3", "B3", "C3", "D3", "A4", "B4", "C4", "D4"].map(|cell| text(&shown, cell));
    assert_eq!(cells, ["Fecha", "Avance total", "", "dos\nlíneas, \"sí\"", "06/01/2024", "26%", "S/ 1,234.50", "VERDADERO", "#N/A", "a<b ñ", "en línea", ""]);
    assert!(shown.cells.iter().all(|cell| cell.is_number == (cell.place.0 == 2 && cell.place.1 < 3)));
}

#[test]
fn shows_only_a_part() {
    let part = shown(sample(), Some(2), (100, 20), None);
    assert_eq!((part.size, part.from, part.cells.len()), ((120, 30), (100, 20), 200));
    assert_eq!((text(&part, "U101"), text(&part, "AD120")), ("10120".into(), "12029".into()));
    // Knowing the size, it stops before the end.
    let part = shown(sample(), Some(2), (0, 0), Some((120, 30)));
    assert_eq!((part.size, part.cells.len()), ((120, 30), (ROWS * COLUMNS) as usize));
    assert_eq!(shown(workbook(&[("a", "<sheetData/>")], &[]), None, (0, 0), None).size, (0, 0));
}

#[test]
fn finds_texts_and_numbers() {
    let find = |sheet, text: &str| match run(&Scratch::new(), sample(), Task::Find { sheet, text: text.into() }) {
        Ok(Found::Matches(found)) => (found.total, found.cells.iter().map(|cell| name(cell.place)).collect::<Vec<_>>()),
        other => panic!("{other:?}"),
    };
    assert_eq!(find(0, "LINEA"), (2, vec!["D1".into(), "C4".into()]));
    // As it is seen, and not as it is stored.
    assert_eq!((find(0, "1,234").1, find(0, "45297").0, find(0, "2024").1), (vec!["C3".to_owned()], 0, vec!["A3".to_owned()]));
    let (total, cells) = find(2, "1");
    assert!(total > MAX_MATCHES && cells.len() == MAX_MATCHES);
    assert_eq!(find(0, " ").0, 0);
}

#[test]
fn saves_a_csv() {
    let scratch = Scratch::new();
    let Ok(Found::Made(made)) = run(&scratch, sample(), Task::Csv { sheet: 0, size: (4, 4) }) else { panic!() };
    assert_eq!(made.name, "libro - Ventas.csv");
    let text = std::fs::read_to_string(scratch.0.join(&made.name)).unwrap();
    assert_eq!(text, "Fecha,Avance total,,\"dos\nlíneas, \"\"sí\"\"\"\n,,,\n2024-01-06,0.256,1234.5,TRUE\n#N/A,a<b ñ,en línea,\n");
    let rows = crate::tools::csv_json::parse_csv(&text, ',').unwrap();
    assert!(rows.len() == 4 && rows.iter().all(|row| row.len() == 4));
    // One that is broken leaves nothing.
    let broken = workbook(&[("a", r#"<sheetData><row><c r="B1"><v>1</v></c><c r="A1"><v>1</v></c></row></sheetData>"#)], &[]);
    assert!(run(&scratch, broken, Task::Csv { sheet: 0, size: (1, 2) }).unwrap_err().contains("orden"));
    assert_eq!(list(&scratch.0), ["libro - Ventas.csv", "libro.xlsx"]);
}

#[test]
fn explains_what_it_cannot_read() {
    assert_eq!(error(""), "«libro.xlsx» está vacío");
    assert_eq!(error("a,b"), "«libro.xlsx» no es una hoja de cálculo .xlsx");
    assert!(error(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1...").contains("contraseña"));
    assert_eq!(error(zipped(&[("word/document.xml", "<a/>")])), "«libro.xlsx» no es una hoja de cálculo .xlsx");
    let whole = sample();
    assert!(error(&whole[..whole.len() / 2]).contains("dañado"));
    assert!(error(workbook(&[("a", "<sheetData><row><c><v>1</c></row>")], &[])).contains("dañado"));
    assert_eq!(run(&Scratch::new(), sample(), Task::Show { sheet: Some(9), from: (0, 0), size: None }).unwrap_err(), "El archivo cambió: vuelve a elegirlo");
}

#[test]
fn survives_broken_files() {
    let whole = sample();
    let scratch = Scratch::new();
    let mut seed = 11_u64;
    for _ in 0..400 {
        let mut broken = whole.clone();
        for _ in 0..4 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let at = (seed >> 20) as usize % broken.len();
            broken[at] = (seed >> 50) as u8;
        }
        let _ = run(&scratch, broken, Task::Show { sheet: None, from: (0, 0), size: None });
    }
    // Places out of the sheet, and texts that are not there.
    let odd = r#"<sheetData><row r="0"><c r="A0"><v>1</v></c></row><row r="99999999"><c><v>2</v></c></row><row r="2"><c r="ZZZZ1" t="s"><v>77</v></c><c t="s"><v>-1</v></c><c s="99"><v>3</v></c></row></sheetData>"#;
    let shown = shown(workbook(&[("a", odd)], &[]), None, (0, 0), None);
    assert!(shown.cells.iter().any(|cell| cell.text == "3") && shown.size.0 <= MAX_ROWS);
}
