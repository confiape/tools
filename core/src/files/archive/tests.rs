use std::io::Write;

use super::super::disk::tests::{Scratch, list};
use super::super::{Input, Task as Any, perform};
use super::*;
use crate::files::Made;

fn extract(scratch: &Scratch, archive: &std::path::Path, only: Option<&[&str]>) -> std::result::Result<(Made, Vec<String>), String> {
    let out = scratch.0.join("out");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir(&out).unwrap();
    let only = only.map(|paths| paths.iter().map(|&path| path.to_owned()).collect());
    let Found::Made(made) = perform(Any::Archive(Task::Extract(only)), &[Input::from_path(archive)], &out).remove(0)? else { panic!() };
    Ok((made, list(&out)))
}

fn listing(archive: &std::path::Path) -> std::result::Result<Listing, String> {
    match perform(Any::Archive(Task::List), &[Input::from_path(archive)], std::path::Path::new("")).remove(0)? {
        Found::Archive(listing) => Ok(listing),
        other => panic!("{other:?}"),
    }
}

fn create(scratch: &Scratch, format: Format, inputs: &[Input]) -> std::result::Result<std::path::PathBuf, String> {
    let name = format!("a.{}", format.extension());
    let _ = std::fs::remove_file(scratch.0.join(&name));
    let folder = scratch.0.join("made");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).unwrap();
    let Found::Made(made) = perform(Any::Archive(Task::Create { format, name }), inputs, &folder).remove(0)? else { panic!() };
    Ok(folder.join(made.name))
}

#[test]
fn round_trip_in_every_format() {
    let scratch = Scratch::new();
    let folder = scratch.0.join("carpeta ñ");
    std::fs::create_dir_all(folder.join("vacía")).unwrap();
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("sub/b.txt"), "hola ".repeat(5000)).unwrap();
    std::fs::write(folder.join("vacio.txt"), "").unwrap();
    std::fs::write(folder.join(format!("{}.txt", "largo".repeat(25))), "x").unwrap();
    let file = scratch.file("suelto.jpg", [7; 3000]);
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
    std::fs::File::options().append(true).open(&file).unwrap().set_modified(old).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::os::unix::fs::symlink("/etc/passwd", folder.join("enlace")).unwrap();
        std::os::unix::fs::symlink(&folder, folder.join("circulo")).unwrap();
        std::fs::set_permissions(folder.join("sub/b.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let inputs = [Input::from_path(&folder), Input::from_path(&file), Input::from_path(&file)];
    for format in [Format::Zip, Format::TarGz, Format::SevenZ] {
        let archive = create(&scratch, format, &inputs).unwrap();
        let found = listing(&archive).unwrap();
        assert!(found.entries.iter().all(|entry| entry.problem.is_none()), "{found:?}");
        assert_eq!(found.entries.iter().filter(|entry| !entry.is_folder).count(), 5, "{format:?}");
        assert_eq!(found.entries.iter().find(|entry| entry.path.ends_with("b.txt")).unwrap().size, 25_000);
        let (made, files) = extract(&scratch, &archive, None).unwrap();
        assert_eq!((made.count, made.after), (5, 25_000 + 1 + 6000), "{format:?}");
        assert_eq!(files.len(), 8, "{format:?} {files:?}");
        assert!(files.contains(&"suelto (1).jpg".to_owned()) && files.contains(&"carpeta ñ/vacía/".to_owned()));
        let out = scratch.0.join("out");
        assert_eq!(std::fs::read(out.join("carpeta ñ/sub/b.txt")).unwrap(), std::fs::read(folder.join("sub/b.txt")).unwrap());
        assert_eq!(out.join("suelto.jpg").metadata().unwrap().modified().unwrap(), old, "{format:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(out.join("carpeta ñ/sub/b.txt").metadata().unwrap().permissions().mode() & 0o100, 0o100, "{format:?}");
        }
        let (_, files) = extract(&scratch, &archive, Some(&["carpeta ñ/sub/b.txt"])).unwrap();
        assert_eq!(files, ["carpeta ñ/", "carpeta ñ/sub/", "carpeta ñ/sub/b.txt"]);
    }
}

fn header(path: &str, kind: tar::EntryType, size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    // Written by hand: the library refuses the paths that this needs.
    header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(0o4777);
    header.set_mtime(0);
    header
}

/// A tar with everything that an attacker could try, around two good files.
fn hostile_tar() -> Vec<u8> {
    use tar::EntryType::*;
    let mut archive = tar::Builder::new(Vec::new());
    let mut add = |path: &str, kind, link: &str, content: &[u8]| {
        let mut header = header(path, kind, content.len() as u64);
        if !link.is_empty() {
            header.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        }
        header.set_cksum();
        archive.append(&header, content).unwrap();
    };
    add("bueno.txt", Regular, "", b"uno");
    add("../fuera.txt", Regular, "", b"mal");
    add("a/../../fuera.txt", Regular, "", b"mal");
    add("/tmp/tools-slint-absoluto.txt", Regular, "", b"mal");
    add("C:\\fuera.txt", Regular, "", b"mal");
    add("salida", Symlink, "..", b"");
    add("salida/fuera.txt", Regular, "", b"dentro");
    add("duro", Link, "/etc/passwd", b"");
    add("tubo", Fifo, "", b"");
    add("disco", Block, "", b"");
    add("bueno.txt", Regular, "", b"dos");
    add("bueno.txt/x", Regular, "", b"tres");
    archive.into_inner().unwrap()
}

#[test]
fn nothing_leaves_the_folder() {
    let scratch = Scratch::new();
    let archive = scratch.file("malo.tar", hostile_tar());
    let found = listing(&archive).unwrap();
    assert_eq!((found.format.as_str(), found.entries.iter().filter(|entry| entry.problem.is_some()).count()), ("TAR", 8));
    let (made, files) = extract(&scratch, &archive, None).unwrap();
    assert_eq!(files, ["bueno (1).txt", "bueno.txt", "salida/", "salida/fuera.txt"]);
    assert_eq!(made.notes[0], "No se extrajeron 9 elementos");
    assert!(made.notes.iter().any(|note| note.contains("../fuera.txt: su ruta sale de la carpeta")), "{:?}", made.notes);
    assert!(scratch.0.join("out/salida").symlink_metadata().unwrap().is_dir());
    assert_eq!(list(&scratch.0).len(), 6);
    assert!(!std::path::Path::new("/tmp/tools-slint-absoluto.txt").exists());

    // The same attack in ZIP.
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for path in ["../fuera.txt", "/etc/fuera.txt", "..\\fuera.txt", "bien/ok.txt"] {
        archive.start_file(path, options).unwrap();
        archive.write_all(b"x").unwrap();
    }
    archive.add_symlink("enlace", "/etc/passwd", options).unwrap();
    let archive = scratch.file("malo.zip", archive.finish().unwrap().into_inner());
    let (made, files) = extract(&scratch, &archive, None).unwrap();
    assert_eq!((files, made.count), (vec!["bien/".to_owned(), "bien/ok.txt".into()], 1));
    assert!(made.notes[0].contains('4'), "{:?}", made.notes);
    assert!(extract(&scratch, &archive, Some(&["enlace"])).unwrap_err().contains("es un enlace"));
}

#[test]
fn stops_at_decompression_bombs() {
    struct Zeros(u64);
    impl std::io::Read for Zeros {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let count = buffer.len().min(self.0 as usize);
            buffer[..count].fill(0);
            self.0 -= count as u64;
            Ok(count)
        }
    }
    let scratch = Scratch::new();
    let size = 5 << 28;
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    archive.start_file("ceros", zip::write::SimpleFileOptions::default().large_file(true)).unwrap();
    std::io::copy(&mut Zeros(size), &mut archive).unwrap();
    let archive = scratch.file("bomba.zip", archive.finish().unwrap().into_inner());
    assert_eq!(listing(&archive).unwrap().entries[0].size, size);
    // Written to the disk of the tests, which can be in memory: it stops at 1 GB.
    let error = extract(&scratch, &archive, None).unwrap_err();
    assert!(error.contains("cientos de veces"), "{error}");
}

#[test]
fn explains_broken_and_unknown_files() {
    let scratch = Scratch::new();
    let file = scratch.file("b.txt", "contenido ".repeat(3000));
    for format in [Format::Zip, Format::TarGz, Format::SevenZ] {
        let archive = create(&scratch, format, &[Input::from_path(&file)]).unwrap();
        let bytes = std::fs::read(archive).unwrap();
        for length in (0..bytes.len()).step_by(11) {
            let cut = scratch.file("cortado", &bytes[..length]);
            assert!(extract(&scratch, &cut, None).is_err(), "{format:?} {length}");
            let _ = listing(&cut);
        }
        // Damaged content is noticed, not extracted as good.
        for at in (bytes.len() / 3..bytes.len() * 2 / 3).step_by(5) {
            let mut wrong = bytes.clone();
            wrong[at] ^= 0xff;
            let result = extract(&scratch, &scratch.file("cambiado", &wrong), None);
            // Some bytes, as the ones of a date, do not change the content.
            let is_same = || std::fs::read(scratch.0.join("out/b.txt")).is_ok_and(|content| content == std::fs::read(&file).unwrap());
            assert!(result.is_err() || is_same(), "{format:?} {at} {result:?}");
        }
    }
    for (content, message) in [(&b"Rar!\x1a\x07\x01\0"[..], "RAR"), (b"BZh91AY", "dañado"), (b"\x28\xb5\x2f\xfd", "ZST"), (b"hola", "formato conocido"), (b"PK\x03\x04", "dañado"), (b"7z\xbc\xaf\x27\x1c", "dañado")] {
        let error = listing(&scratch.file("x", content)).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn reads_bz2() {
    let scratch = Scratch::new();
    let mut tar = tar::Builder::new(bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast()));
    let mut header = tar::Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o644);
    tar.append_data(&mut header, "carpeta/a.txt", &b"hola"[..]).unwrap();
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let archive = scratch.file("a.tar.bz2", &bytes);
    assert_eq!(listing(&archive).unwrap().format, "TAR.BZ2");
    assert_eq!(extract(&scratch, &archive, None).unwrap().1, ["carpeta/", "carpeta/a.txt"]);
    for length in 0..bytes.len() {
        assert!(extract(&scratch, &scratch.file("cortado", &bytes[..length]), None).is_err(), "{length}");
    }
}

#[test]
fn a_gz_has_a_single_file() {
    let scratch = Scratch::new();
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(b"hola").unwrap();
    let archive = scratch.file("notas.txt.gz", packed.finish().unwrap());
    assert_eq!(listing(&archive).unwrap().entries[0].path, "notas.txt");
    let (_, files) = extract(&scratch, &archive, None).unwrap();
    assert_eq!(files, ["notas.txt"]);
}
