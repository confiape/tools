use super::super::disk::tests::{Scratch, list};
use super::super::picture::container::tests::{camera_jpeg, camera_png};
use super::super::picture::tests::sample;
use super::super::{Task as Any, perform};
use super::*;
use hayro_syntax::object::{Array, Dict, Object, Stream};

/// A PDF with these objects, numbered from 1. The first one is the catalog.
fn build(objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (at, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.extend(format!("{} 0 obj\n{object}\nendobj\n", at + 1).as_bytes());
    }
    let start = out.len();
    out.extend(format!("{table}trailer\n<</Size {}/Root 1 0 R/Info<</Title(Prueba \\(1\\))>>>>\nstartxref\n{start}\n%%EOF", objects.len() + 1).as_bytes());
    out
}

fn stream(dict: &str, data: &str) -> String {
    format!("<<{dict}/Length {}>>\nstream\n{data}\nendstream", data.len())
}

/// Pages with the width 100, 200… Page 1 links to the last one by name. Each
/// has a field of a form, and its resources come from the group of pages.
pub fn sample_pdf(pages: usize) -> Vec<u8> {
    let first = 10;
    let kids: String = (0..pages).map(|page| format!("{} 0 R ", first + page * 3)).collect();
    let fields: String = (0..pages).map(|page| format!("{} 0 R ", first + page * 3 + 2)).collect();
    let last = first + (pages - 1) * 3;
    let mut objects = vec![
        format!("<</Type/Catalog/Pages 2 0 R/Outlines 4 0 R/Names<</Dests 6 0 R>>/AcroForm<</Fields[{fields}]/DA(/F 0 Tf)/DR<</Font<</F 3 0 R>>>>>>>>"),
        format!("<</Type/Pages/Count {pages}/Kids[{kids}]/Resources<</Font<</F 3 0 R>>>>/MediaBox[0 0 100 50]>>"),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        "<</First 5 0 R/Last 7 0 R/Count 2>>".into(),
        format!("<</Title(Inicio)/Parent 4 0 R/Next 7 0 R/Dest[{first} 0 R/Fit]>>"),
        format!("<</Names[(fin)<</D[{last} 0 R/XYZ 0 0 0]>>]>>"),
        "<</Title(Final)/Parent 4 0 R/Prev 5 0 R/A<</S/GoTo/D(fin)>>>>".into(),
        "<</Type/Annot/Subtype/Link/Rect[0 0 10 10]/A<</S/GoTo/D(fin)>>>>".into(),
        "null".into(),
    ];
    for page in 0..pages {
        let note = if page == 0 { "8 0 R " } else { "" };
        let id = first + page * 3;
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {} 50]/Contents {} 0 R/Annots[{note}{} 0 R]>>", (page + 1) * 100, id + 1, id + 2));
        objects.push(stream("", &format!("BT /F 12 Tf 10 10 Td (Pagina numero {}) Tj ET {}", page + 1, "% relleno\n".repeat(40))));
        objects.push(format!("<</Type/Annot/Subtype/Widget/FT/Tx/T(campo{page})/V(valor {page})/Rect[20 20 60 30]/P {id} 0 R>>"));
    }
    build(&objects)
}

fn run_with(scratch: &Scratch, task: Task, inputs: &[&str]) -> std::result::Result<Made, String> {
    let inputs: Vec<Input> = inputs.iter().map(|name| Input::from_path(&scratch.0.join(name))).collect();
    let out = scratch.0.join("out");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir(&out).unwrap();
    match perform(Any::Pdf(task), &inputs, &out).remove(0)? {
        Found::Made(made) => Ok(made),
        other => panic!("{other:?}"),
    }
}

fn result(scratch: &Scratch, name: &str) -> Pdf {
    open(&Input::from_path(&scratch.0.join("out").join(name))).unwrap()
}

/// Widths of the pages, in hundreds, which tell where each one comes from.
fn widths(pdf: &Pdf) -> Vec<u32> {
    pdf.pages().iter().map(|page| (page.media_box().width() / 100.0) as u32).collect()
}

fn catalog(pdf: &Pdf) -> Dict<'_> {
    pdf.xref().get(pdf.xref().root_id()).unwrap()
}

fn titles(pdf: &Pdf) -> Vec<String> {
    fn walk(dict: &Dict, out: &mut Vec<String>) {
        let mut next = dict.get::<Dict>("First");
        while let Some(item) = next {
            out.push(decode(item.get::<hayro_syntax::object::String>("Title").unwrap().as_bytes()));
            walk(&item, out);
            next = item.get("Next");
        }
    }
    let mut out = Vec::new();
    walk(&catalog(pdf).get::<Dict>("Outlines").unwrap_or_else(Dict::empty), &mut out);
    out
}

fn fields(pdf: &Pdf) -> Vec<String> {
    let form = catalog(pdf).get::<Dict>("AcroForm").unwrap_or_else(Dict::empty);
    form.get::<Array>("Fields").iter().flat_map(|fields| fields.iter::<Dict>().map(|field| decode(field.get::<hayro_syntax::object::String>("T").unwrap().as_bytes())).collect::<Vec<_>>()).collect()
}

fn text_of(pdf: &Pdf, page: usize) -> String {
    String::from_utf8_lossy(pdf.pages()[page].page_stream().unwrap()).into_owned()
}

#[test]
fn tells_what_a_document_is() {
    let scratch = Scratch::new();
    let path = scratch.file("a.pdf", sample_pdf(3));
    let Ok(Found::Pdf(info)) = &perform(Any::Pdf(Task::Inspect), &[Input::from_path(&path)], &scratch.0)[0] else { panic!() };
    assert_eq!(info, &Info { pages: 3, size: (100.0, 50.0), title: Some("Prueba (1)".into()), is_signed: false });
}

#[test]
fn extracts_only_what_the_pages_use() {
    let scratch = Scratch::new();
    scratch.file("a.pdf", sample_pdf(5));
    let made = run_with(&scratch, Task::Extract(vec![4, 0]), &["a.pdf"]).unwrap();
    assert_eq!((made.name.as_str(), made.count), ("a (páginas 5, 1).pdf", 1));
    let pdf = result(&scratch, &made.name);
    assert_eq!(widths(&pdf), [5, 1]);
    assert!(text_of(&pdf, 0).contains("numero 5") && text_of(&pdf, 1).contains("numero 1"));
    assert_eq!((titles(&pdf), fields(&pdf)), (vec!["Inicio".to_owned(), "Final".into()], vec!["campo0".to_owned(), "campo4".into()]));
    assert!(pdf.pages()[1].raw().get::<Dict>("Resources").unwrap().get::<Dict>("Font").is_some());
    // The link by name goes to the page, wherever it is now.
    let link = pdf.pages()[1].raw().get::<Array>("Annots").unwrap().iter::<Dict>().next().unwrap();
    let place = link.get::<Dict>("A").unwrap().get::<Array>("D").unwrap();
    assert_eq!(place.iter::<Dict>().next().unwrap().obj_id(), pdf.pages()[0].raw().obj_id());
    // No trace of the others.
    let objects: Vec<String> = pdf.objects().into_iter().filter_map(|object| if let Object::Stream(stream) = object { Some(String::from_utf8_lossy(&stream.decoded().unwrap()).into_owned()) } else { None }).collect();
    assert!(!objects.iter().any(|text| text.contains("numero 2") || text.contains("valor 2")), "{objects:?}");
}

#[test]
fn bookmarks_and_links_to_missing_pages_go() {
    let scratch = Scratch::new();
    scratch.file("a.pdf", sample_pdf(4));
    let made = run_with(&scratch, Task::Delete(vec![3]), &["a.pdf"]).unwrap();
    let pdf = result(&scratch, &made.name);
    assert_eq!((widths(&pdf), titles(&pdf), fields(&pdf).len()), (vec![1, 2, 3], vec!["Inicio".to_owned()], 3));
    assert!(run_with(&scratch, Task::Delete(vec![0, 1, 2, 3]), &["a.pdf"]).unwrap_err().contains("todas las páginas"));
    assert!(run_with(&scratch, Task::Extract(vec![4]), &["a.pdf"]).is_err());
}

#[test]
fn rotates_over_the_known_rotation() {
    let scratch = Scratch::new();
    scratch.file("a.pdf", sample_pdf(2));
    run_with(&scratch, Task::Rotate { pages: vec![1], degrees: 90 }, &["a.pdf"]).unwrap();
    std::fs::rename(scratch.0.join("out/a (girado).pdf"), scratch.0.join("b.pdf")).unwrap();
    run_with(&scratch, Task::Rotate { pages: vec![0, 1], degrees: 270 }, &["b.pdf"]).unwrap();
    let pdf = result(&scratch, "b (girado).pdf");
    let turns: Vec<Option<i32>> = pdf.pages().iter().map(|page| page.raw().get("Rotate")).collect();
    assert_eq!(turns, [Some(270), None]);
    // The whole document is there.
    assert_eq!((titles(&pdf).len(), fields(&pdf).len()), (2, 2));
    assert!(catalog(&pdf).contains_key("Names"));
    assert_eq!(pdf.metadata().title.as_deref(), Some(&b"Prueba (1)"[..]));
}

#[test]
fn splits_in_one_file_for_each_group() {
    let scratch = Scratch::new();
    scratch.file("a.pdf", sample_pdf(11));
    let groups: Vec<Vec<usize>> = (0..11).map(|page| vec![page]).collect();
    let made = run_with(&scratch, Task::Split(groups), &["a.pdf"]).unwrap();
    assert_eq!((made.count, made.name.as_str()), (11, "a - 01 (página 1).pdf"));
    assert_eq!(list(&scratch.0.join("out")).len(), 11);
    assert_eq!(widths(&result(&scratch, "a - 11 (página 11).pdf")), [11]);
}

#[test]
fn merges_in_order_with_a_bookmark_for_each_file() {
    let scratch = Scratch::new();
    scratch.file("uno.pdf", sample_pdf(2));
    scratch.file("dos ñ.pdf", sample_pdf(3));
    let made = run_with(&scratch, Task::Merge { name: "unidos.pdf".into(), bookmarks: true }, &["dos ñ.pdf", "uno.pdf"]).unwrap();
    let pdf = result(&scratch, &made.name);
    assert_eq!(widths(&pdf), [1, 2, 3, 1, 2]);
    assert_eq!(titles(&pdf), ["dos ñ", "Inicio", "Final", "uno", "Inicio", "Final"]);
    // Fields with the same name would show the same value.
    assert_eq!(fields(&pdf), ["campo0", "campo1", "campo2", "campo0_2", "campo1_2"]);
    let made = run_with(&scratch, Task::Merge { name: "u.pdf".into(), bookmarks: false }, &["uno.pdf", "uno.pdf"]).unwrap();
    assert_eq!(titles(&result(&scratch, &made.name)), ["Inicio", "Final", "Inicio", "Final"]);
    assert!(run_with(&scratch, Task::Merge { name: "u.pdf".into(), bookmarks: false }, &["uno.pdf"]).is_err());
}

#[test]
fn explains_files_that_it_cannot_open() {
    let scratch = Scratch::new();
    scratch.file("bien.pdf", sample_pdf(1));
    scratch.file("texto.pdf", "hola");
    scratch.file("vacio.pdf", "");
    scratch.file("roto.pdf", "%PDF-1.4\nbasura");
    // Encrypted with 40 bits and a password: only the values that are read first.
    let mut locked = String::from_utf8(sample_pdf(1)).unwrap();
    let zeros = "00".repeat(32);
    locked = locked.replace("/Info<<", &format!("/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<{zeros}>/U<{zeros}>>>/Info<<"));
    scratch.file("clave.pdf", locked);
    for (name, message) in [("texto.pdf", "no es un PDF"), ("vacio.pdf", "vacío"), ("roto.pdf", "dañado"), ("clave.pdf", "contraseña"), ("falta.pdf", "No existe")] {
        let error = run_with(&scratch, Task::Merge { name: "u.pdf".into(), bookmarks: false }, &["bien.pdf", name]).unwrap_err();
        assert!(error.contains(message) && error.contains(name), "{error}");
        assert!(list(&scratch.0.join("out")).is_empty(), "nothing is left behind");
    }
}

/// Made with `mutool clean -E`, with a password only for its owner: they open without it.
#[test]
fn shows_the_ones_that_only_limit_the_copies() {
    let scratch = Scratch::new();
    let shown = |name: &str| perform(Any::Pdf(Task::Show { page: 0, width: 40 }), &[Input::from_path(&scratch.0.join(name))], &scratch.0).remove(0);
    for (name, data) in [("aes.pdf", &include_bytes!("../../../data/test/limited-aes-256.pdf")[..]), ("rc4.pdf", include_bytes!("../../../data/test/limited-rc4-128.pdf"))] {
        scratch.file(name, data);
        let Ok(Found::Page(page)) = shown(name) else { panic!("{name}") };
        let image = super::super::picture::pixels::read(&page.png, super::super::picture::Kind::Png).unwrap();
        assert_eq!((page.pages, image.width, image.height, image.channels), (1, 40, 20, 3));
        assert_eq!(image.data[..3], [255, 0, 0], "{name}: its content was read");
        assert!(run_with(&scratch, Task::Extract(vec![0]), &[name]).unwrap_err().contains("contraseña"));
    }
    let zeros = "00".repeat(32);
    let locked = String::from_utf8(sample_pdf(1)).unwrap().replace("/Info<<", &format!("/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<{zeros}>/U<{zeros}>>>/Info<<"));
    scratch.file("clave.pdf", locked);
    assert!(shown("clave.pdf").unwrap_err().contains("contraseña"));
}

/// The image of a page reaches the window as text.
#[test]
fn a_page_survives_the_trip() {
    let page = Found::Page(Shown { pages: 3, png: vec![0, 255, 7].into() });
    let text = serde_json::to_string(&page).unwrap();
    assert!(text.contains("\"AP8H\""), "{text}");
    assert_eq!(serde_json::from_str::<Found>(&text).unwrap(), page);
}

#[test]
fn finds_any_protection() {
    for (data, is_encrypted) in [("trailer<</Encrypt 5 0 R>>", true), ("/Encrypt<</V 4>>", true), ("/EncryptMetadata false", false), ("(/Encrypt)", false), ("/", false)] {
        assert_eq!(super::is_encrypted(data.as_bytes()), is_encrypted, "{data}");
    }
}

/// Broken files give an error or a result, in a reasonable time. A panic of a
/// library would only end the worker, but there should be none in these.
#[test]
fn survives_broken_documents() {
    let scratch = Scratch::new();
    let good = sample_pdf(3);
    let mut noise = 7_u32;
    let mut next = |limit: usize| {
        noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (noise >> 8) as usize % limit
    };
    for round in 0..300 {
        let mut bytes = good.clone();
        if round % 3 == 0 {
            bytes.truncate(next(good.len()));
        }
        for _ in 0..next(20) {
            let at = next(bytes.len().max(1));
            if let Some(byte) = bytes.get_mut(at) {
                *byte = b"0123456789 <>[]()/R\n"[next(20)];
            }
        }
        scratch.file("a.pdf", &bytes);
        for task in [Task::Rotate { pages: vec![0], degrees: 90 }, Task::Extract(vec![0]), Task::Render(RenderOptions { pages: vec![0], density: 30, format: ImageFormat::Png }), Task::Compress(compress::Level::Strong)] {
            let _ = run_with(&scratch, task, &["a.pdf"]);
        }
    }
}

#[test]
fn endless_trees_end() {
    let scratch = Scratch::new();
    // Bookmarks, names and form fields that contain themselves.
    let pdf = build(&[
        "<</Type/Catalog/Pages 2 0 R/Outlines 4 0 R/Names<</Dests 6 0 R>>/AcroForm<</Fields[7 0 R]>>>>".into(),
        "<</Type/Pages/Count 2/Kids[3 0 R 3 0 R]/Parent 2 0 R>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Annots 8 0 R>>".into(),
        "<</First 5 0 R/Last 5 0 R>>".into(),
        "<</Title(a)/First 5 0 R/Next 5 0 R/Dest[3 0 R]>>".into(),
        "<</Kids[6 0 R]/Names[(a) 6 0 R]>>".into(),
        "<</T(a)/Kids[7 0 R]/Parent 7 0 R>>".into(),
        "[8 0 R 7 0 R]".into(),
    ]);
    scratch.file("a.pdf", pdf);
    for task in [Task::Rotate { pages: vec![0], degrees: 90 }, Task::Extract(vec![0])] {
        let _ = run_with(&scratch, task, &["a.pdf"]);
    }
}

#[test]
fn makes_a_document_from_images() {
    let scratch = Scratch::new();
    scratch.file("foto.jpg", camera_jpeg(6));
    scratch.file("dibujo.png", camera_png());
    scratch.file("gris.webp", sample(30, 60, false).to_webp(80, false).unwrap());
    let options = from_images::Options { name: "fotos.pdf".into(), paper: from_images::Paper::A4, orientation: from_images::Orientation::Auto, margin: 10 };
    let made = run_with(&scratch, Task::FromImages(options.clone()), &["foto.jpg", "dibujo.png", "gris.webp"]).unwrap();
    let pdf = result(&scratch, &made.name);
    assert_eq!(pdf.pages().len(), 3);
    // Turned by the camera, so its page is upright.
    assert_eq!(pdf.pages()[0].render_dimensions().0.round(), 595.0);
    let picture = |page: usize| pdf.pages()[page].raw().get::<Dict>("Resources").unwrap().get::<Dict>("XObject").unwrap().get::<Stream>("I").unwrap();
    // The same photo, byte by byte, but without where it was taken.
    let stored = picture(0).raw_data().into_owned();
    assert_eq!(stored, crate::files::picture::container::bare_jpeg(&camera_jpeg(6)).unwrap());
    assert!(picture(0).dict().get::<Array>("ColorSpace").is_some(), "it keeps the colour profile");
    assert!(picture(1).dict().contains_key("SMask"));
    let expected = crate::files::picture::pixels::read(&camera_png(), crate::files::picture::Kind::Png).unwrap();
    let colours: Vec<u8> = expected.data.as_chunks::<4>().0.iter().flat_map(|pixel| pixel[..3].to_vec()).collect();
    assert_eq!(picture(1).decoded().unwrap(), colours);

    let sizes = |options| {
        let made = run_with(&scratch, Task::FromImages(options), &["gris.webp"]).unwrap();
        let (width, height) = result(&scratch, &made.name).pages()[0].render_dimensions();
        (width.round(), height.round())
    };
    assert_eq!(sizes(from_images::Options { orientation: from_images::Orientation::Landscape, ..options.clone() }), (842.0, 595.0));
    assert_eq!(sizes(from_images::Options { paper: from_images::Paper::Letter, ..options.clone() }), (612.0, 792.0));
    assert_eq!(sizes(from_images::Options { paper: from_images::Paper::Image, margin: 0, ..options.clone() }), (421.0, 842.0));
    scratch.file("mala.png", "hola");
    assert!(run_with(&scratch, Task::FromImages(options), &["foto.jpg", "mala.png"]).unwrap_err().contains("«mala.png»"));
}

/// Every way to hold a camera gives the page that the image viewer shows.
#[test]
fn turned_photos_are_seen_upright() {
    let scratch = Scratch::new();
    let options = from_images::Options { name: "f.pdf".into(), paper: from_images::Paper::Image, orientation: from_images::Orientation::Auto, margin: 0 };
    for turn in 1..=8 {
        let photo = camera_jpeg(turn);
        scratch.file("foto.jpg", &photo);
        run_with(&scratch, Task::FromImages(options.clone()), &["foto.jpg"]).unwrap();
        std::fs::rename(scratch.0.join("out/f.pdf"), scratch.0.join("f.pdf")).unwrap();
        let made = run_with(&scratch, Task::Render(RenderOptions { pages: vec![0], density: 36, format: ImageFormat::Png }), &["f.pdf"]).unwrap();
        let drawn = crate::files::picture::pixels::read(&std::fs::read(scratch.0.join("out").join(made.name)).unwrap(), crate::files::picture::Kind::Png).unwrap();
        let expected = crate::files::picture::pixels::read(&photo, crate::files::picture::Kind::Jpeg).unwrap().resized(drawn.width, drawn.height).unwrap();
        let channels = usize::from(drawn.channels);
        let difference: u64 = drawn.data.chunks_exact(channels).zip(expected.data.as_chunks::<3>().0.iter()).flat_map(|(a, b)| [(a[0], b[0]), (a[1], b[1]), (a[2], b[2])]).map(|(a, b)| u64::from(a.abs_diff(b))).sum();
        assert!(difference / (expected.data.len() as u64) < 8, "{turn}: {}", difference / expected.data.len() as u64);
    }
}

#[test]
fn draws_pages() {
    let scratch = Scratch::new();
    scratch.file("a.pdf", sample_pdf(12));
    let made = run_with(&scratch, Task::Render(RenderOptions { pages: vec![0, 11], density: 144, format: ImageFormat::Jpeg }), &["a.pdf"]).unwrap();
    assert_eq!((made.count, made.name.as_str()), (2, "a - página 01.jpg"));
    let image = crate::files::picture::pixels::read(&std::fs::read(scratch.0.join("out/a - página 12.jpg")).unwrap(), crate::files::picture::Kind::Jpeg).unwrap();
    assert_eq!((image.width, image.height), (2400, 100));
    assert!(image.data.iter().any(|&value| value < 60), "the text is there");
    // A page of kilometres does not take all the memory.
    scratch.file("b.pdf", build(&["<</Type/Catalog/Pages 2 0 R>>".into(), "<</Type/Pages/Count 1/Kids[3 0 R]>>".into(), "<</Type/Page/Parent 2 0 R/MediaBox[0 0 2000000 10]>>".into()]));
    let made = run_with(&scratch, Task::Render(RenderOptions { pages: vec![0], density: 300, format: ImageFormat::Png }), &["b.pdf"]).unwrap();
    assert!(made.notes[0].contains("menos resolución"));
}

#[test]
fn compresses_photos_and_streams_but_not_drawings() {
    let scratch = Scratch::new();
    let photo = sample(900, 700, false);
    scratch.file("foto.jpg", photo.to_jpeg(97).unwrap());
    let options = from_images::Options { name: "f.pdf".into(), paper: from_images::Paper::A4, orientation: from_images::Orientation::Auto, margin: 0 };
    run_with(&scratch, Task::FromImages(options), &["foto.jpg"]).unwrap();
    std::fs::rename(scratch.0.join("out/f.pdf"), scratch.0.join("f.pdf")).unwrap();
    let made = run_with(&scratch, Task::Compress(compress::Level::Strong), &["f.pdf"]).unwrap();
    assert!(made.after * 3 < made.before && made.notes.is_empty(), "{made:?}");
    assert_eq!(made.name, "f (comprimido).pdf");
    let pdf = result(&scratch, &made.name);
    let picture = pdf.pages()[0].raw().get::<Dict>("Resources").unwrap().get::<Dict>("XObject").unwrap().get::<Stream>("I").unwrap();
    assert_eq!(crate::files::picture::pixels::read_unturned(&picture.raw_data()).unwrap().width, 900);
    // Only text: it gets packed, and doing it again is of no use.
    scratch.file("t.pdf", sample_pdf(9));
    let made = run_with(&scratch, Task::Compress(compress::Level::Light), &["t.pdf"]).unwrap();
    assert!(made.after * 2 < made.before && made.notes[0].contains("Sin cambios en las imágenes"), "{made:?}");
    let pdf = result(&scratch, &made.name);
    assert_eq!((pdf.pages().len(), fields(&pdf).len(), titles(&pdf).len()), (9, 9, 2));
    assert!(text_of(&pdf, 8).contains("numero 9"));
    std::fs::rename(scratch.0.join("out").join(made.name), scratch.0.join("t2.pdf")).unwrap();
    assert!(run_with(&scratch, Task::Compress(compress::Level::Light), &["t2.pdf"]).unwrap_err().contains("bien comprimido"));
    assert!(list(&scratch.0.join("out")).is_empty());
}
