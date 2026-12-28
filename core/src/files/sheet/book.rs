//! The parts of a workbook: a ZIP with an XML for the list of sheets, the
//! styles, the texts and each sheet.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::ops::ControlFlow;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use zip::ZipArchive;

use super::format::{Format, built_in};
use super::{MAX_COLUMNS, MAX_ROWS, Place, Sheet};
use crate::error::{Error, Result};
use crate::files::{Input, Job};

const DAMAGED: &str = "está dañado: no se puede leer";
/// More than any normal workbook, and still a list that fits in memory.
const MAX_SHEETS: usize = 10_000;
const MAX_STYLES: usize = 100_000;

pub struct Book {
    name: String,
    zip: ZipArchive<BufReader<File>>,
    pub sheets: Vec<Sheet>,
    /// Path of each one, or None when it only has a chart.
    paths: Vec<Option<String>>,
    shared: Option<String>,
    styles: Styles,
}

/// What a cell has, before its format.
pub enum Kind {
    Number(f64),
    /// Position in the shared texts.
    Shared(usize),
    Text,
    Logical(bool),
}

pub struct RawCell<'a> {
    pub place: Place,
    pub kind: Kind,
    style: usize,
    text: &'a str,
}

#[derive(Default)]
pub struct Styles {
    formats: Vec<Format>,
    /// The first day is in 1904 and not in 1900.
    is_1904: bool,
    general: Format,
}

impl Styles {
    fn of(&self, cell: &RawCell) -> &Format {
        self.formats.get(cell.style).unwrap_or(&self.general)
    }

    /// As Excel shows it. The shared texts are not here.
    pub fn shown(&self, cell: &RawCell) -> String {
        match cell.kind {
            Kind::Number(value) => self.of(cell).number(value, self.is_1904),
            Kind::Logical(value) => if value { "VERDADERO" } else { "FALSO" }.into(),
            Kind::Text | Kind::Shared(_) => self.of(cell).text(cell.text),
        }
    }

    /// For other programs.
    pub fn plain(&self, cell: &RawCell) -> String {
        match cell.kind {
            Kind::Number(value) => self.of(cell).plain(value, self.is_1904),
            Kind::Logical(value) => if value { "TRUE" } else { "FALSE" }.into(),
            Kind::Text | Kind::Shared(_) => cell.text.to_owned(),
        }
    }
}

/// Widths of the columns, in characters.
pub struct Widths {
    ranges: Vec<(u32, u32, f32)>,
    default: f32,
}

impl Widths {
    pub fn get(&self, column: u32) -> f32 {
        self.ranges.iter().find(|(from, to, _)| (*from..=*to).contains(&column)).map_or(self.default, |range| range.2)
    }
}

/// Elements whose end matters.
const ENDS: [&str; 8] = ["c", "cellXfs", "rPh", "row", "sheetData", "si", "t", "v"];

/// Reads an XML bit by bit.
struct Xml<R> {
    reader: Reader<R>,
    buffer: Vec<u8>,
}

enum Node<'a> {
    /// With its attributes, and whether it has nothing inside.
    Open(BytesStart<'a>, bool),
    /// One of [`ENDS`], or "".
    Close(&'static str),
    Text(std::borrow::Cow<'a, str>),
    End,
}

impl<R: BufRead> Xml<R> {
    fn new(source: R) -> Self {
        Self { reader: Reader::from_reader(source), buffer: Vec::new() }
    }

    fn next(&mut self) -> std::result::Result<Node<'_>, quick_xml::Error> {
        self.buffer.clear();
        Ok(match self.reader.read_event_into(&mut self.buffer)? {
            Event::Start(tag) => Node::Open(tag, false),
            Event::Empty(tag) => Node::Open(tag, true),
            Event::End(tag) => {
                let name = tag.local_name();
                Node::Close(ENDS.into_iter().find(|&end| end == name.as_ref()).unwrap_or_default())
            }
            Event::Text(text) => Node::Text(text.into_inner()),
            Event::CData(text) => Node::Text(text.into_inner()),
            Event::GeneralRef(name) => {
                let found = match name.resolve_char_ref()? {
                    Some(c) => c.to_string(),
                    None => quick_xml::escape::resolve_predefined_entity(&name.into_inner()).unwrap_or_default().to_owned(),
                };
                Node::Text(found.into())
            }
            Event::Eof => Node::End,
            _ => Node::Text("".into()),
        })
    }
}

/// Value of an attribute, whatever its prefix.
fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    tag.attributes().with_checks(false).flatten().find(|found| found.key.local_name().as_ref() == name).and_then(|found| Some(found.normalized_value(XmlVersion::Implicit1_0).ok()?.into_owned()))
}

fn number<T: std::str::FromStr>(tag: &BytesStart, name: &str) -> Option<T> {
    attribute(tag, name)?.trim().parse().ok()
}

fn is_true(tag: &BytesStart, name: &str) -> bool {
    matches!(attribute(tag, name).as_deref(), Some("1" | "true"))
}

/// Excel writes some characters as "_x000D_".
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        let code = rest.get(at + 2..at + 7).and_then(|code| code.strip_suffix('_')).filter(|code| code.bytes().all(|c| c.is_ascii_hexdigit()));
        out.push_str(&rest[..at]);
        match code.and_then(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?)) {
            Some(c) => {
                if c != '\r' {
                    out.push(c);
                }
                rest = &rest[at + 7..];
            }
            None => {
                out.push_str("_x");
                rest = &rest[at + 2..];
            }
        }
    }
    out + rest
}

/// Path of a part from the one that names it.
fn resolve(from: &str, target: &str) -> String {
    let mut path: Vec<&str> = if target.starts_with('/') { Vec::new() } else { from.split('/').collect() };
    path.pop();
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => drop(path.pop()),
            step => path.push(step),
        }
    }
    path.join("/")
}

/// Id, kind and path of what a part uses.
type Relation = (String, String, String);

impl Book {
    pub fn open(input: &Input) -> Result<Self> {
        let named = |text: &str| Error::new(format!("«{}» {text}", input.name));
        let mut file = input.open()?;
        let mut start = [0; 8];
        let count = file.read(&mut start).map_err(|_| named(DAMAGED))?;
        if count == 0 {
            return Err(named("está vacío"));
        }
        // The container of the old formats, and of the new ones with a password.
        if start == [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1] {
            return Err(named("tiene contraseña o es un .xls antiguo. Ábrelo con Excel o LibreOffice y guárdalo como .xlsx sin contraseña."));
        }
        if !start.starts_with(b"PK") {
            return Err(named("no es una hoja de cálculo .xlsx"));
        }
        let zip = ZipArchive::new(BufReader::new(input.open()?)).map_err(|_| named(DAMAGED))?;
        let mut book = Self { name: input.name.clone(), zip, sheets: Vec::new(), paths: Vec::new(), shared: None, styles: Styles::default() };
        let main = book.relations("")?.into_iter().find(|(_, kind, _)| kind == "officeDocument").map(|(_, _, path)| path);
        let main = main.filter(|path| path.ends_with(".xml") && book.part(path).is_some()).ok_or_else(|| named("no es una hoja de cálculo .xlsx"))?;
        let relations = book.relations(&main)?;
        book.read_sheets(&main, &relations)?;
        if book.sheets.is_empty() {
            return Err(named("no tiene hojas"));
        }
        let path = |wanted: &str| relations.iter().find(|(_, kind, _)| kind == wanted).map(|(_, _, path)| path.clone());
        book.shared = path("sharedStrings");
        if let Some(path) = path("styles") {
            book.read_styles(&path)?;
        }
        Ok(book)
    }

    fn damaged(&self) -> Error {
        Error::new(format!("«{}» {DAMAGED}", self.name))
    }

    /// Position of a part. Some programs do not respect the case of the names.
    fn part(&self, path: &str) -> Option<usize> {
        self.zip.index_for_name(path).or_else(|| self.zip.file_names().position(|name| name.is_ok_and(|name| name.eq_ignore_ascii_case(path))))
    }

    fn xml(&mut self, path: &str) -> Result<Xml<impl BufRead>> {
        let damaged = self.damaged();
        let at = self.part(path).ok_or_else(|| damaged.clone())?;
        Ok(Xml::new(BufReader::with_capacity(64 * 1024, self.zip.by_index(at).map_err(|_| damaged)?)))
    }

    /// Of a part, or of the whole file.
    fn relations(&mut self, of: &str) -> Result<Vec<Relation>> {
        let (folder, file) = of.rsplit_once('/').unwrap_or(("", of));
        let path = if folder.is_empty() { format!("_rels/{file}.rels") } else { format!("{folder}/_rels/{file}.rels") };
        let mut out = Vec::new();
        if self.part(&path).is_none() {
            return Ok(out);
        }
        let damaged = self.damaged();
        let mut xml = self.xml(&path)?;
        while out.len() < MAX_SHEETS {
            match xml.next().map_err(|_| damaged.clone())? {
                Node::Open(tag, _) if tag.local_name().as_ref() == "Relationship" => {
                    if let (Some(id), Some(kind), Some(target)) = (attribute(&tag, "Id"), attribute(&tag, "Type"), attribute(&tag, "Target")) {
                        out.push((id, kind.rsplit('/').next().unwrap_or_default().to_owned(), resolve(of, &target)));
                    }
                }
                Node::End => break,
                _ => {}
            }
        }
        Ok(out)
    }

    fn read_sheets(&mut self, path: &str, relations: &[Relation]) -> Result<()> {
        let damaged = self.damaged();
        let (mut sheets, mut paths, mut is_1904) = (Vec::new(), Vec::new(), false);
        let mut xml = self.xml(path)?;
        while sheets.len() < MAX_SHEETS {
            match xml.next().map_err(|_| damaged.clone())? {
                Node::Open(tag, _) => match tag.local_name().as_ref() {
                    "workbookPr" => is_1904 = is_true(&tag, "date1904"),
                    "sheet" => {
                        // Its number is called "sheetId", and its relation, "r:id".
                        let relation = attribute(&tag, "id").and_then(|id| relations.iter().find(|relation| relation.0 == id));
                        sheets.push(Sheet { name: attribute(&tag, "name").unwrap_or_default(), is_hidden: attribute(&tag, "state").is_some_and(|state| state != "visible") });
                        paths.push(relation.filter(|relation| relation.1 == "worksheet").map(|relation| relation.2.clone()));
                    }
                    _ => {}
                },
                Node::End => break,
                _ => {}
            }
        }
        drop(xml);
        (self.sheets, self.paths, self.styles.is_1904) = (sheets, paths, is_1904);
        Ok(())
    }

    fn read_styles(&mut self, path: &str) -> Result<()> {
        if self.part(path).is_none() {
            return Ok(());
        }
        let damaged = self.damaged();
        let mut codes = std::collections::HashMap::new();
        let mut formats = Vec::new();
        let mut is_inside = false;
        let mut xml = self.xml(path)?;
        while formats.len() < MAX_STYLES && codes.len() < MAX_STYLES {
            match xml.next().map_err(|_| damaged.clone())? {
                Node::Open(tag, is_empty) => match tag.local_name().as_ref() {
                    "numFmt" => {
                        if let (Some(id), Some(code)) = (number::<u32>(&tag, "numFmtId"), attribute(&tag, "formatCode")) {
                            codes.insert(id, code);
                        }
                    }
                    "cellXfs" => is_inside = !is_empty,
                    "xf" if is_inside => {
                        let id = number(&tag, "numFmtId").unwrap_or(0);
                        formats.push(Format::parse(codes.get(&id).map_or_else(|| built_in(id), String::as_str)));
                    }
                    _ => {}
                },
                Node::Close("cellXfs") => break,
                Node::End => break,
                _ => {}
            }
        }
        drop(xml);
        self.styles.formats = formats;
        Ok(())
    }

    /// Gives each shared text with its position.
    pub fn read_shared(&mut self, job: &Job, mut visit: impl FnMut(usize, &str) -> Result<ControlFlow<()>>) -> Result<()> {
        let Some(path) = self.shared.clone().filter(|path| self.part(path).is_some()) else { return Ok(()) };
        let damaged = self.damaged();
        let mut xml = self.xml(&path)?;
        let (mut at, mut text) = (0, String::new());
        let (mut is_text, mut is_reading) = (false, false);
        loop {
            match xml.next().map_err(|_| damaged.clone())? {
                Node::Open(tag, is_empty) => match tag.local_name().as_ref() {
                    "si" if is_empty => at += 1,
                    "si" => text.clear(),
                    "t" => is_text = !is_empty,
                    // How to pronounce it, which is not part of it.
                    "rPh" => is_reading = !is_empty,
                    _ => {}
                },
                Node::Text(part) if is_text && !is_reading => text.push_str(&part),
                Node::Close("t") => is_text = false,
                Node::Close("rPh") => is_reading = false,
                Node::Close("si") => {
                    if visit(at, &unescape(&text))?.is_break() {
                        return Ok(());
                    }
                    at += 1;
                    if at % 1024 == 0 {
                        job.progress(0, 0, "Leyendo los textos")?;
                    }
                }
                Node::End => return Ok(()),
                _ => {}
            }
        }
    }

    /// Gives each cell of a sheet that has something, and tells the widths of its columns.
    pub fn read(&mut self, sheet: usize, job: &Job, mut visit: impl FnMut(&Styles, &RawCell) -> Result<ControlFlow<()>>) -> Result<Widths> {
        let mut widths = Widths { ranges: Vec::new(), default: 0.0 };
        let changed = || Error::new("El archivo cambió: vuelve a elegirlo");
        let Some(path) = self.paths.get(sheet).ok_or_else(changed)?.clone() else {
            return Err(Error::new(format!("La hoja «{}» solo tiene un gráfico", self.sheets[sheet].name)));
        };
        let damaged = self.damaged();
        let styles = std::mem::take(&mut self.styles);
        let mut read = || -> Result<()> {
            let mut xml = self.xml(&path)?;
            let mut next = (0, 0);
            let mut count = 0_u64;
            let (mut kind, mut style, mut text) = (String::new(), 0, String::new());
            let (mut is_inside, mut is_value, mut is_reading) = (false, false, false);
            loop {
                match xml.next().map_err(|_| damaged.clone())? {
                    Node::Open(tag, is_empty) => match tag.local_name().as_ref() {
                        "c" => {
                            if let Some(place) = attribute(&tag, "r").and_then(|name| super::place(&name)) {
                                next = place;
                            }
                            if is_empty {
                                next.1 += 1;
                            } else {
                                kind = attribute(&tag, "t").unwrap_or_default();
                                style = number(&tag, "s").unwrap_or(0);
                                text.clear();
                                is_inside = true;
                            }
                        }
                        "v" | "t" if is_inside => is_value = !is_empty,
                        "rPh" => is_reading = !is_empty,
                        "row" => {
                            next = (number::<u32>(&tag, "r").map_or(next.0, |row| row.saturating_sub(1)), 0);
                            if is_empty {
                                next.0 += 1;
                            }
                        }
                        "col" if widths.ranges.len() < MAX_COLUMNS as usize => {
                            if let (Some(from), Some(to), Some(width)) = (number::<u32>(&tag, "min"), number::<u32>(&tag, "max"), number(&tag, "width")) {
                                widths.ranges.push((from.saturating_sub(1), to.saturating_sub(1), width));
                            }
                        }
                        "sheetFormatPr" => widths.default = number(&tag, "defaultColWidth").unwrap_or(0.0),
                        _ => {}
                    },
                    Node::Text(part) if is_value && !is_reading => text.push_str(&part),
                    Node::Close("v" | "t") => is_value = false,
                    Node::Close("rPh") => is_reading = false,
                    Node::Close("c") => {
                        is_inside = false;
                        let place = next;
                        next.1 += 1;
                        count += 1;
                        if count % 4096 == 0 {
                            job.progress(0, 0, "Leyendo la hoja")?;
                        }
                        if text.is_empty() || place.0 >= MAX_ROWS || place.1 >= MAX_COLUMNS {
                            continue;
                        }
                        let (kind, text) = match kind.as_str() {
                            "s" => (text.trim().parse().map_or(Kind::Text, Kind::Shared), text.as_str().into()),
                            "b" => (Kind::Logical(matches!(text.trim(), "1" | "true")), text.as_str().into()),
                            "inlineStr" | "str" => (Kind::Text, std::borrow::Cow::Owned(unescape(&text))),
                            "e" | "d" => (Kind::Text, text.as_str().into()),
                            _ => (text.trim().parse().ok().filter(|value: &f64| value.is_finite()).map_or(Kind::Text, Kind::Number), text.as_str().into()),
                        };
                        if visit(&styles, &RawCell { place, kind, style, text: &text })?.is_break() {
                            return Ok(());
                        }
                    }
                    Node::Close("row") => next = (next.0 + 1, 0),
                    Node::Close("sheetData") | Node::End => return Ok(()),
                    _ => {}
                }
            }
        };
        let result = read();
        self.styles = styles;
        result.map(|()| widths)
    }
}
