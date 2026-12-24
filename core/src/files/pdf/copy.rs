//! Takes pages from documents into a new one, with only what they use.

use std::collections::{HashMap, HashSet, VecDeque};

use hayro_syntax::Pdf;
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::Rotation;

use super::write::{self, Writer};
use crate::error::{Error, Result};
use crate::files::{Job, unwritable};

/// Pages of one document.
pub struct Part<'a> {
    pub pdf: &'a Pdf,
    pub title: String,
    pub pages: Vec<usize>,
    /// Pages to turn, and how many degrees to the right.
    pub turned: HashSet<usize>,
    pub degrees: i32,
}

/// Changes a stream while it is copied: gives its new entries, without the
/// length, and its new data.
pub type Change<'c> = dyn FnMut(&Stream<'_>, &mut dyn FnMut(&MaybeRef<Object<'_>>, &mut Vec<u8>)) -> Option<(Vec<u8>, Vec<u8>)> + 'c;

type Id = ObjectIdentifier;

/// Broken documents can have endless trees.
const MAX_DEPTH: usize = 64;
const MAX_BOOKMARKS: usize = 50_000;

struct Copier<'a> {
    pdf: &'a Pdf,
    /// New number of each object, or none when it is left out.
    known: HashMap<Id, Option<u32>>,
    waiting: VecDeque<(Id, u32)>,
    /// Places with a name, which only the original document knows.
    places: HashMap<Vec<u8>, Object<'a>>,
    /// New name of the forms fields that would repeat one.
    renamed: HashMap<Id, Vec<u8>>,
}

fn id_of(value: &MaybeRef<Object>) -> Option<Id> {
    value.as_obj_ref().map(Into::into)
}

fn direct<'a>(value: MaybeRef<Object<'a>>, pdf: &'a Pdf) -> Option<Object<'a>> {
    match value {
        MaybeRef::NotRef(object) => Some(object),
        MaybeRef::Ref(reference) => pdf.xref().get(reference.into()),
    }
}

fn catalog(pdf: &Pdf) -> Dict<'_> {
    pdf.xref().get::<Dict>(pdf.xref().root_id()).unwrap_or_else(Dict::empty)
}

pub fn is_signed(pdf: &Pdf) -> bool {
    catalog(pdf).get::<Dict>("AcroForm").and_then(|form| form.get::<i32>("SigFlags")).is_some_and(|flags| flags & 1 != 0)
}

impl<'a> Copier<'a> {
    fn new(pdf: &'a Pdf) -> Self {
        let mut copier = Self { pdf, known: HashMap::new(), waiting: VecDeque::new(), places: HashMap::new(), renamed: HashMap::new() };
        let root = catalog(pdf);
        if let Some(old) = root.get::<Dict>("Dests") {
            for (name, value) in old.entries() {
                if let Some(value) = direct(value, pdf) {
                    copier.places.insert(name.as_ref().to_vec(), value);
                }
            }
        }
        if let Some(tree) = root.get::<Dict>("Names").and_then(|names| names.get::<Dict>("Dests")) {
            let mut seen = HashSet::new();
            let mut stack = vec![tree];
            while let Some(node) = stack.pop() {
                if let Some(names) = node.get::<Array>("Names") {
                    let mut items = names.raw_iter();
                    while let (Some(name), Some(value)) = (items.next(), items.next()) {
                        if let (Some(Object::String(name)), Some(value)) = (direct(name, pdf), direct(value, pdf)) {
                            copier.places.insert(name.as_bytes().to_vec(), value);
                        }
                    }
                }
                for kid in node.get::<Array>("Kids").iter().flat_map(Array::raw_iter) {
                    if id_of(&kid).is_none_or(|id| seen.insert(id))
                        && let Some(Object::Dict(kid)) = direct(kid, pdf)
                    {
                        stack.push(kid);
                    }
                }
            }
        }
        copier
    }

    /// New number of an object, which will be copied if it was not.
    fn reference(&mut self, id: Id, writer: &mut Writer) -> Option<u32> {
        if let Some(&known) = self.known.get(&id) {
            return known;
        }
        let object = self.pdf.xref().get::<Object>(id);
        // Through these it would reach the whole document.
        let is_left_out = match &object {
            None => true,
            Some(Object::Dict(dict)) => dict.get::<Name>("Type").is_some_and(|kind| matches!(kind.as_ref(), b"Page" | b"Pages" | b"Catalog")),
            Some(_) => false,
        };
        let new = (!is_left_out).then(|| writer.reserve());
        self.known.insert(id, new);
        if let Some(new) = new {
            self.waiting.push_back((id, new));
        }
        new
    }

    fn value(&mut self, value: &MaybeRef<Object>, out: &mut Vec<u8>, writer: &mut Writer) {
        match value {
            MaybeRef::Ref(reference) => match self.reference((*reference).into(), writer) {
                Some(new) => out.extend(format!(" {new} 0 R").as_bytes()),
                None => out.extend(b" null"),
            },
            MaybeRef::NotRef(object) => self.object(object, out, writer),
        }
    }

    fn object(&mut self, object: &Object, out: &mut Vec<u8>, writer: &mut Writer) {
        match object {
            Object::Null(_) => out.extend(b" null"),
            Object::Boolean(value) => out.extend(if *value { &b" true"[..] } else { b" false" }),
            Object::Number(value) => {
                out.push(b' ');
                write::number(out, value.as_f64());
            }
            Object::String(value) => write::string(out, value.as_bytes()),
            Object::Name(value) => write::name(out, value.as_ref()),
            Object::Array(array) => self.array(array, out, writer, false),
            Object::Dict(dict) => {
                out.extend(b"<<");
                self.entries(dict, out, writer, &[]);
                out.extend(b">>");
            }
            // It cannot be inside another object.
            Object::Stream(_) => out.extend(b" null"),
        }
    }

    fn array(&mut self, array: &Array, out: &mut Vec<u8>, writer: &mut Writer, skip_missing: bool) {
        out.push(b'[');
        for item in array.raw_iter() {
            let is_missing = skip_missing && id_of(&item).is_some_and(|id| self.reference(id, writer).is_none());
            if !is_missing {
                self.value(&item, out, writer);
            }
        }
        out.push(b']');
    }

    fn entries(&mut self, dict: &Dict, out: &mut Vec<u8>, writer: &mut Writer, skip: &[&[u8]]) {
        let is_jump = dict.get::<Name>("S").is_some_and(|kind| kind.as_ref() == b"GoTo");
        for (key, value) in dict.entries() {
            if skip.contains(&key.as_ref()) {
                continue;
            }
            write::name(out, key.as_ref());
            if key.as_ref() == b"Dest" || (is_jump && key.as_ref() == b"D") {
                self.place(value, out, writer);
                continue;
            }
            match &value {
                // The widgets and notes of the pages that were left out.
                MaybeRef::NotRef(Object::Array(array)) if matches!(key.as_ref(), b"Kids" | b"Annots") => self.array(array, out, writer, true),
                _ => self.value(&value, out, writer),
            }
        }
    }

    /// Destination of a link. The names of the original document become places.
    fn place(&mut self, value: MaybeRef<Object>, out: &mut Vec<u8>, writer: &mut Writer) {
        let key = match &value {
            MaybeRef::NotRef(Object::String(text)) => Some(text.as_bytes().to_vec()),
            MaybeRef::NotRef(Object::Name(name)) => Some(name.as_ref().to_vec()),
            _ => None,
        };
        let Some(found) = key.and_then(|key| self.places.get(&key).cloned()) else {
            return self.value(&value, out, writer);
        };
        // It can be in a dictionary, with its own actions.
        let found = match &found {
            Object::Dict(dict) => dict.get::<Object>("D").unwrap_or(found),
            _ => found,
        };
        match found {
            Object::Array(place) => self.array(&place, out, writer, false),
            _ => out.extend(b" null"),
        }
    }

    /// Copies everything that was mentioned and is still missing.
    fn drain(&mut self, writer: &mut Writer, change: &mut Option<&mut Change<'_>>, step: &mut dyn FnMut() -> Result<()>) -> Result<()> {
        while let Some((id, new)) = self.waiting.pop_front() {
            step()?;
            let object = self.pdf.xref().get::<Object>(id);
            let mut out = Vec::new();
            match &object {
                Some(Object::Stream(stream)) => {
                    let changed = change.as_mut().and_then(|change| change(stream, &mut |value, out| self.value(value, out, writer)));
                    match changed {
                        Some((dict, data)) => writer.stream(new, &dict, &data),
                        None => {
                            self.entries(stream.dict(), &mut out, writer, &[b"Length"]);
                            writer.stream(new, &out, &stream.raw_data())
                        }
                    }
                }
                Some(Object::Dict(dict)) if self.renamed.contains_key(&id) => {
                    out.extend(b"<<");
                    self.entries(dict, &mut out, writer, &[b"T"]);
                    out.extend(b"/T");
                    write::string(&mut out, &self.renamed[&id]);
                    out.extend(b">>");
                    writer.object(new, out)
                }
                Some(Object::Array(array)) => {
                    // The list of notes of a page can be an object of its own.
                    self.array(array, &mut out, writer, false);
                    writer.object(new, out)
                }
                Some(object) => {
                    self.object(object, &mut out, writer);
                    writer.object(new, out)
                }
                None => writer.object(new, b"null".to_vec()),
            }
            .map_err(|error| unwritable(&error))?;
        }
        Ok(())
    }

    /// The value of a page, or the one that it takes from the group it is in.
    fn inherited(&self, page: &Dict<'a>, key: &str) -> Option<MaybeRef<Object<'a>>> {
        let mut node = page.clone();
        for _ in 0..MAX_DEPTH {
            if let Some(value) = node.get_raw::<Object>(key) {
                return Some(value);
            }
            node = node.get::<Dict>("Parent")?;
        }
        None
    }

    fn page(&mut self, number: usize, parent: u32, turn: i32, keeps_structure: bool, writer: &mut Writer) -> Vec<u8> {
        let page = &self.pdf.pages()[number];
        let dict = page.raw().clone();
        let mut out = format!("<</Type/Page/Parent {parent} 0 R").into_bytes();
        let area = |out: &mut Vec<u8>, name: &str, area: hayro_syntax::object::Rect| {
            out.extend(format!("/{name}[").as_bytes());
            for value in [area.x0, area.y0, area.x1, area.y1] {
                write::number(out, value);
                out.push(b' ');
            }
            out.push(b']');
        };
        area(&mut out, "MediaBox", page.media_box());
        area(&mut out, "CropBox", page.crop_box());
        let known = match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 90,
            Rotation::Flipped => 180,
            Rotation::FlippedHorizontal => 270,
        };
        let turn = (known + turn).rem_euclid(360);
        if turn != 0 {
            out.extend(format!("/Rotate {turn}").as_bytes());
        }
        out.extend(b"/Resources");
        match self.inherited(&dict, "Resources") {
            Some(resources) => self.value(&resources, &mut out, writer),
            None => out.extend(b"<<>>"),
        }
        let mut skip: Vec<&[u8]> = vec![b"Type", b"Parent", b"MediaBox", b"CropBox", b"Rotate", b"Resources", b"Annots"];
        if !keeps_structure {
            skip.extend([&b"StructParents"[..], b"B"]);
        }
        self.entries(&dict, &mut out, writer, &skip);
        if let Some(Object::Array(notes)) = dict.get::<Object>("Annots") {
            out.extend(b"/Annots");
            self.array(&notes, &mut out, writer, true);
        }
        out.extend(b">>");
        out
    }

    /// Notes and form widgets of the pages that are not kept, so that the
    /// fields of the form do not bring them.
    fn leave_out(&mut self, kept: &HashSet<usize>) {
        let pages = self.pdf.pages();
        let notes = |is_kept: bool| -> Vec<Id> {
            let pages = pages.iter().enumerate().filter(|(number, _)| kept.contains(number) == is_kept);
            pages.filter_map(|(_, page)| page.raw().get::<Array>("Annots")).flat_map(|notes| notes.raw_iter().filter_map(|note| id_of(&note)).collect::<Vec<_>>()).collect()
        };
        let used: HashSet<Id> = notes(true).into_iter().collect();
        for id in notes(false) {
            if !used.contains(&id) {
                self.known.entry(id).or_insert(None);
            }
        }
    }

    /// Whether some widget of a form field is in the new document.
    fn is_used(&self, field: Id) -> bool {
        let mut seen = HashSet::new();
        let mut stack = vec![field];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) || matches!(self.known.get(&id), Some(None)) {
                continue;
            }
            let Some(dict) = self.pdf.xref().get::<Dict>(id) else { continue };
            match dict.get::<Array>("Kids") {
                Some(kids) => stack.extend(kids.raw_iter().filter_map(|kid| id_of(&kid))),
                None => return true,
            }
        }
        false
    }

    /// The bookmarks that go somewhere in the new document.
    fn bookmarks(&mut self, writer: &mut Writer) -> Vec<Bookmark> {
        let Some(first) = catalog(self.pdf).get::<Dict>("Outlines").and_then(|root| root.get_raw::<Object>("First")) else { return Vec::new() };
        let mut seen = HashSet::new();
        self.bookmarks_from(first, &mut seen, 0, writer)
    }

    fn bookmarks_from(&mut self, first: MaybeRef<Object<'a>>, seen: &mut HashSet<Id>, depth: usize, writer: &mut Writer) -> Vec<Bookmark> {
        let mut out = Vec::new();
        let mut next = Some(first);
        while let Some(id) = next.as_ref().and_then(id_of) {
            if !seen.insert(id) || seen.len() > MAX_BOOKMARKS || depth > MAX_DEPTH {
                break;
            }
            let Some(item) = self.pdf.xref().get::<Dict>(id) else { break };
            next = item.get_raw::<Object>("Next");
            let kids = item.get_raw::<Object>("First").map(|first| self.bookmarks_from(first, seen, depth + 1, writer)).unwrap_or_default();
            let mut action = Vec::new();
            let is_link = item.get::<Dict>("A").is_some_and(|action| action.get::<Name>("S").is_some_and(|kind| kind.as_ref() == b"URI"));
            if is_link {
                action.extend(b"/A");
                self.value(&item.get_raw::<Object>("A").expect("it is there"), &mut action, writer);
            } else {
                let place = item.get_raw::<Object>("Dest").or_else(|| item.get::<Dict>("A")?.get_raw::<Object>("D"));
                let mut text = Vec::new();
                if let Some(place) = place {
                    self.place(place, &mut text, writer);
                }
                // Places start with the page, which is missing if it was left out.
                if text.starts_with(b"[ ") && !text.starts_with(b"[ null") {
                    action.extend(b"/Dest");
                    action.extend(text);
                }
            }
            if !action.is_empty() || !kids.is_empty() {
                let mut title = Vec::new();
                write::string(&mut title, item.get::<hayro_syntax::object::String>("Title").as_ref().map_or(b"", |title| title.as_bytes()));
                out.push(Bookmark { title, action, kids });
            }
        }
        out
    }
}

struct Bookmark {
    /// Already written, with its marks.
    title: Vec<u8>,
    action: Vec<u8>,
    kids: Vec<Bookmark>,
}

fn write_bookmarks(items: &[Bookmark], parent: u32, writer: &mut Writer) -> std::io::Result<(u32, u32)> {
    let ids: Vec<u32> = items.iter().map(|_| writer.reserve()).collect();
    for (at, item) in items.iter().enumerate() {
        let mut out = b"<</Title".to_vec();
        out.extend(&item.title);
        out.extend(&item.action);
        out.extend(format!("/Parent {parent} 0 R").as_bytes());
        if at > 0 {
            out.extend(format!("/Prev {} 0 R", ids[at - 1]).as_bytes());
        }
        if let Some(next) = ids.get(at + 1) {
            out.extend(format!("/Next {next} 0 R").as_bytes());
        }
        if !item.kids.is_empty() {
            let (first, last) = write_bookmarks(&item.kids, ids[at], writer)?;
            // Negative: closed until the reader opens it.
            out.extend(format!("/First {first} 0 R/Last {last} 0 R/Count -{}", item.kids.len()).as_bytes());
        }
        out.extend(b">>");
        writer.object(ids[at], out)?;
    }
    Ok((ids[0], ids[ids.len() - 1]))
}

/// Lists that are joined from all the documents.
#[derive(Default)]
struct Joined {
    fields: Vec<u8>,
    field_names: HashSet<Vec<u8>>,
    order: Vec<u8>,
    fonts: Vec<u8>,
    font_names: HashSet<Vec<u8>>,
    /// Other entries of the form, from the first document that has one.
    form: Option<Vec<u8>>,
    layers: Vec<u8>,
    hidden: Vec<u8>,
    bookmarks: Vec<Bookmark>,
}

/// Writes a document with these pages. `bookmark_files` adds a bookmark for each part.
pub fn assemble(parts: &[Part], mut writer: Writer, bookmark_files: bool, mut change: Option<&mut Change<'_>>, job: &Job, label: &str) -> Result<()> {
    let failed = |error: std::io::Error| unwritable(&error);
    let (root, tree) = (writer.reserve(), writer.reserve());
    let total: u64 = parts.iter().map(|part| part.pdf.len() as u64 + part.pages.len() as u64).sum();
    let mut done = 0;
    let (mut kids, mut count) = (Vec::new(), 0);
    let mut joined = Joined::default();
    let mut catalog_entries = Vec::new();

    for part in parts {
        let whole = parts.len() == 1 && part.pages.iter().copied().eq(0..part.pdf.pages().len());
        let mut copier = Copier::new(part.pdf);
        let new: Vec<u32> = part.pages.iter().map(|_| writer.reserve()).collect();
        for (&number, &id) in part.pages.iter().zip(&new) {
            if let Some(old) = part.pdf.pages()[number].raw().obj_id() {
                copier.known.entry(old).or_insert(Some(id));
            }
        }
        if !whole {
            copier.leave_out(&part.pages.iter().copied().collect());
        }
        for (&number, &id) in part.pages.iter().zip(&new) {
            done += 1;
            job.progress(done, total, label)?;
            let page = copier.page(number, tree, if part.turned.contains(&number) { part.degrees } else { 0 }, whole, &mut writer);
            writer.object(id, page).map_err(failed)?;
            kids.extend(format!("{id} 0 R ").as_bytes());
            count += 1;
        }
        let old = catalog(part.pdf);
        if whole {
            copier.entries(&old, &mut catalog_entries, &mut writer, &[b"Type", b"Pages", b"Perms", b"Version"]);
        } else {
            join(&mut copier, &old, &mut joined, &mut writer);
            let mut own = copier.bookmarks(&mut writer);
            if bookmark_files && let Some(first) = new.first() {
                let mut title = Vec::new();
                write::text(&mut title, &part.title);
                own = vec![Bookmark { title, action: format!("/Dest[{first} 0 R/Fit]").into_bytes(), kids: own }];
            }
            joined.bookmarks.extend(own);
            if catalog_entries.is_empty() {
                for key in ["Lang", "ViewerPreferences", "PageLayout", "OutputIntents"] {
                    if let Some(value) = old.get_raw::<Object>(key) {
                        write::name(&mut catalog_entries, key.as_bytes());
                        copier.value(&value, &mut catalog_entries, &mut writer);
                    }
                }
            }
        }
        copier.drain(&mut writer, &mut change, &mut || {
            done += 1;
            job.progress(done, total, label)
        })?;
    }

    if !joined.bookmarks.is_empty() {
        let outlines = writer.reserve();
        let (first, last) = write_bookmarks(&joined.bookmarks, outlines, &mut writer).map_err(failed)?;
        writer.object(outlines, format!("<</Type/Outlines/First {first} 0 R/Last {last} 0 R/Count {}>>", joined.bookmarks.len()).into_bytes()).map_err(failed)?;
        catalog_entries.extend(format!("/Outlines {outlines} 0 R").as_bytes());
    }
    if !joined.fields.is_empty() {
        for piece in [b"/AcroForm<</Fields[", &joined.fields[..], b"]/DR<</Font<<", &joined.fonts, b">>>>", &joined.form.unwrap_or_default()] {
            catalog_entries.extend(piece);
        }
        if !joined.order.is_empty() {
            for piece in [b"/CO[", &joined.order[..], b"]"] {
                catalog_entries.extend(piece);
            }
        }
        catalog_entries.extend(b">>");
    }
    if !joined.layers.is_empty() {
        for piece in [b"/OCProperties<</OCGs[", &joined.layers[..], b"]/D<</Order[", &joined.layers, b"]/OFF[", &joined.hidden, b"]>>>>"] {
            catalog_entries.extend(piece);
        }
    }
    writer.object(tree, [format!("<</Type/Pages/Count {count}/Kids[").as_bytes(), &kids, b"]>>"].concat()).map_err(failed)?;
    writer.object(root, [&format!("<</Type/Catalog/Pages {tree} 0 R").into_bytes()[..], &catalog_entries, b">>"].concat()).map_err(failed)?;

    let mut info = b"<<".to_vec();
    if let [part] = parts {
        let known = part.pdf.metadata();
        for (key, value) in [("Title", &known.title), ("Author", &known.author), ("Subject", &known.subject), ("Keywords", &known.keywords), ("Creator", &known.creator)] {
            if let Some(value) = value {
                write::name(&mut info, key.as_bytes());
                write::string(&mut info, value);
            }
        }
    }
    info.extend(b"/Producer(Tools Slint)>>");
    let info_id = writer.reserve();
    writer.object(info_id, info).map_err(failed)?;
    writer.finish(root, Some(info_id)).map_err(failed)
}

/// Adds the form and the layers of a document to the ones of the new one.
fn join(copier: &mut Copier, catalog: &Dict, joined: &mut Joined, writer: &mut Writer) {
    let pdf = copier.pdf;
    if let Some(form) = catalog.get::<Dict>("AcroForm") {
        for field in form.get::<Array>("Fields").iter().flat_map(Array::raw_iter) {
            let Some(id) = id_of(&field).filter(|&id| copier.is_used(id)) else { continue };
            // Two fields with the same name would share their value.
            let name = pdf.xref().get::<Dict>(id).and_then(|field| field.get::<hayro_syntax::object::String>("T")).map(|name| name.as_bytes().to_vec());
            if let Some(name) = name
                && !joined.field_names.insert(name.clone())
            {
                let is_wide = name.starts_with(&[0xfe, 0xff]);
                let other = (2..).map(|copy| {
                    let suffix = format!("_{copy}");
                    let suffix: Vec<u8> = if is_wide { suffix.encode_utf16().flat_map(u16::to_be_bytes).collect() } else { suffix.into_bytes() };
                    [name.clone(), suffix].concat()
                });
                let other = other.into_iter().find(|other| !joined.field_names.contains(other)).expect("there is always another number");
                joined.field_names.insert(other.clone());
                copier.renamed.insert(id, other);
            }
            copier.value(&field, &mut joined.fields, writer);
        }
        for item in form.get::<Array>("CO").iter().flat_map(Array::raw_iter) {
            if id_of(&item).is_some_and(|id| copier.reference(id, writer).is_some()) {
                copier.value(&item, &mut joined.order, writer);
            }
        }
        for (name, font) in form.get::<Dict>("DR").and_then(|resources| resources.get::<Dict>("Font")).iter().flat_map(|fonts| fonts.entries().collect::<Vec<_>>()) {
            if joined.font_names.insert(name.as_ref().to_vec()) {
                write::name(&mut joined.fonts, name.as_ref());
                copier.value(&font, &mut joined.fonts, writer);
            }
        }
        if joined.form.is_none() {
            let mut rest = Vec::new();
            copier.entries(&form, &mut rest, writer, &[b"Fields", b"DR", b"CO", b"XFA", b"SigFlags"]);
            joined.form = Some(rest);
        }
    }
    if let Some(layers) = catalog.get::<Dict>("OCProperties") {
        let default = layers.get::<Dict>("D").unwrap_or_else(Dict::empty);
        let ids = |dict: &Dict, key: &str| -> Vec<Id> { dict.get::<Array>(key).iter().flat_map(Array::raw_iter).filter_map(|item| id_of(&item)).collect() };
        let shown: HashSet<Id> = ids(&default, "ON").into_iter().collect();
        let mut hidden: HashSet<Id> = ids(&default, "OFF").into_iter().collect();
        let all = ids(&layers, "OCGs");
        if default.get::<Name>("BaseState").is_some_and(|state| state.as_ref() == b"OFF") {
            hidden.extend(all.iter().filter(|id| !shown.contains(id)));
        }
        for id in all {
            if let Some(new) = copier.reference(id, writer) {
                let text = format!("{new} 0 R ");
                joined.layers.extend(text.as_bytes());
                if hidden.contains(&id) {
                    joined.hidden.extend(text.as_bytes());
                }
            }
        }
    }
}

/// Checks a finished document by reading it again.
pub fn verify(path: &std::path::Path, pages: usize) -> Result<()> {
    let wrong = || Error::new("El resultado no quedó bien formado, así que no se guardó. El PDF original no cambió.");
    let input = crate::files::Input::from_path(path);
    let pdf = Pdf::new(std::sync::Arc::new(input.map()?)).map_err(|_| wrong())?;
    if pdf.pages().len() == pages { Ok(()) } else { Err(wrong()) }
}
