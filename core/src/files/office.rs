//! Word and Excel to PDF, with a program of others that the user downloads when it is needed.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};

use super::disk::{self, WorkFolder};
use super::{Input, Job, Made, NativePath, names};
use crate::error::{Error, Result};
use crate::net::{Stop, http};

/// A published file with the program inside.
pub struct Package {
    pub url: &'static str,
    pub sha256: &'static str,
    /// Bytes of the download, and of the program in the disk.
    pub size: u64,
    pub installed: u64,
}

pub const NAME: &str = "office2pdf";
pub const VERSION: &str = "0.12.1";
/// Page of who makes it.
pub const SITE: &str = "github.com/developer0hye/office2pdf";

/// The one of this system, if there is one. To change the version, change everything here:
/// GitHub shows the SHA-256 of each file of a release.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const PACKAGE: Option<&Package> = Some(&Package {
    // The other one of Linux needs a newer system.
    url: "https://github.com/developer0hye/office2pdf/releases/download/v0.12.1/office2pdf-v0.12.1-x86_64-unknown-linux-musl.tar.gz",
    sha256: "70a8869e840ff7bf75af03f8ce663a1eeae14588e5e82eae78f3ad9633cf8d8f",
    size: 33_706_883,
    installed: 87_545_032,
});
#[cfg(all(windows, target_arch = "x86_64"))]
pub const PACKAGE: Option<&Package> = Some(&Package {
    url: "https://github.com/developer0hye/office2pdf/releases/download/v0.12.1/office2pdf-v0.12.1-x86_64-pc-windows-msvc.zip",
    sha256: "244651536d53b14778ff6886517413456faafd658faead9cc968f43fc6cb08b1",
    size: 30_148_139,
    installed: 72_211_968,
});
#[cfg(not(all(any(target_os = "linux", windows), target_arch = "x86_64")))]
pub const PACKAGE: Option<&Package> = None;

const PROGRAM: &str = if cfg!(windows) { "office2pdf.exe" } else { "office2pdf" };
/// Enough for a very slow connection. The user sees how it goes and can cancel.
const DOWNLOAD_TIME: Duration = Duration::from_secs(2 * 60 * 60);
/// For one document. None takes near as much.
const TIME: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 5 * 60 });
/// How long to wait for a program that was just written and that the system still sees as open.
const BUSY_TIME: Duration = Duration::from_secs(2);
/// Notes about one document.
const MAX_NOTES: usize = 8;

/// Where the program is, or will be, inside of the folder for temporary files: it can be downloaded again.
pub fn program(cache: &Path) -> PathBuf {
    cache.join("office").join(VERSION).join(PROGRAM)
}

/// The program, if it is there and whole.
pub fn installed(cache: &Path, package: &Package) -> Option<PathBuf> {
    let path = program(cache);
    std::fs::metadata(&path).is_ok_and(|info| info.is_file() && info.len() == package.installed).then_some(path)
}

/// Deletes it, with any other version.
pub fn uninstall(cache: &Path) -> Result<()> {
    match std::fs::remove_dir_all(cache.join("office")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Error::new(format!("No se pudo eliminar: {}", disk::explain(&error)))),
        _ => Ok(()),
    }
}

/// Downloads the program and leaves it ready. Nothing stays if it fails or it is stopped.
pub fn install(cache: &Path, package: &Package, stop: &Stop, progress: &dyn Fn(u64)) -> Result<()> {
    let failed = |error: std::io::Error| Error::new(format!("No se pudo instalar: {}", disk::explain(&error)));
    std::fs::create_dir_all(cache).map_err(failed)?;
    if disk::free_space(cache).is_some_and(|free| free < package.installed + package.size) {
        return Err(Error::new("No queda espacio en el disco"));
    }
    let request = http::Request { follow: true, timeout: DOWNLOAD_TIME, ..http::Request::get(package.url) };
    let response = http::send(&request, package.size as usize + 1, stop, &|bytes| progress(bytes as u64))?;
    if stop.is_set() {
        return Err(Error::new("Cancelado"));
    }
    if response.status != 200 {
        return Err(Error::new(format!("El servidor respondió {}. Prueba más tarde.", response.status)));
    }
    let body = response.body;
    let sum: String = digest(&SHA256, &body).as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
    if sum != package.sha256 {
        let reason = if (body.len() as u64) < package.size { "La descarga se cortó. Vuelve a intentarlo." } else { "Lo descargado no es lo que se esperaba, así que no se instaló." };
        return Err(Error::new(reason));
    }
    let folder = WorkFolder::new(cache).map_err(failed)?;
    let path = folder.path().join(PROGRAM);
    let mut file = std::fs::File::create_new(&path).map_err(failed)?;
    extract(&body, &mut file).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(failed)?;
    drop(file);
    uninstall(cache)?;
    let place = program(cache);
    std::fs::create_dir_all(place.parent().expect("it has a folder")).map_err(failed)?;
    std::fs::rename(&path, place).map_err(failed)
}

/// Takes the program out of a ZIP or of a .tar.gz.
fn extract(package: &[u8], to: &mut std::fs::File) -> std::io::Result<()> {
    if package.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(Cursor::new(package))?;
        for at in 0..zip.len() {
            let mut entry = zip.by_index(at)?;
            if entry.name()?.rsplit(['/', '\\']).next() == Some(PROGRAM) {
                return std::io::copy(&mut entry, to).map(drop);
            }
        }
    } else {
        for entry in tar::Archive::new(flate2::read::GzDecoder::new(package)).entries()? {
            let mut entry = entry?;
            if entry.header().entry_type().is_file() && entry.path()?.file_name().is_some_and(|name| name == PROGRAM) {
                return std::io::copy(&mut entry, to).map(drop);
            }
        }
    }
    Err(std::io::ErrorKind::NotFound.into())
}

/// Makes a PDF of each file with the program that is in this path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub program: NativePath,
}

pub fn run(task: &Task, input: &Input, job: &Job) -> Result<Made> {
    let named = |text: &str| Error::new(format!("«{}» {text}", input.name));
    let mut start = [0; 8];
    let count = input.open()?.read(&mut start).map_err(|_| named("no se puede leer"))?;
    if start == super::OLD_OFFICE {
        return Err(named("tiene contraseña o es de un formato antiguo. Ábrelo con Office o LibreOffice y guárdalo como .docx o .xlsx sin contraseña."));
    }
    if !start[..count].starts_with(b"PK") || !matches!(names::extension(&input.name).as_str(), "docx" | "xlsx") {
        return Err(named("no es un .docx ni un .xlsx"));
    }
    let source = input.path().ok_or_else(|| named("no se puede abrir de esta forma"))?;
    let before = input.open()?.metadata().map_or(0, |info| info.len());
    let (file, path) = job.create(&format!("{}.pdf", names::stem(&input.name)))?;
    drop(file);
    let words = convert(&task.program.get(), &source, &path, job).map_err(|error| match error {
        Failure::Stopped(error) => error,
        Failure::Start(error) => Error::new(format!("No se pudo iniciar {NAME}: {}. Elimínalo y vuelve a descargarlo.", disk::explain(&error))),
        Failure::Slow => named("tarda demasiado en convertirse"),
        Failure::Words(words) => {
            // The program tells more in English.
            let _ = writeln!(std::io::stderr(), "{NAME}: {}", words.trim());
            if words.contains("memory allocation") || words.contains("out of memory") {
                named("necesita demasiada memoria: es demasiado grande o está dañado")
            } else {
                named("no se pudo convertir: está dañado o tiene un contenido que no se admite")
            }
        }
    })?;
    let mut head = [0; 5];
    let is_pdf = std::fs::File::open(&path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && &head == b"%PDF-";
    if !is_pdf {
        return Err(named("no se pudo convertir"));
    }
    let after = std::fs::metadata(&path).map_or(0, |info| info.len());
    Ok(Made { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), count: 1, before, after, notes: notes(&words) })
}

enum Failure {
    Start(std::io::Error),
    Stopped(Error),
    Slow,
    /// It ended badly, and this is what it said.
    Words(String),
}

/// Waits for the program, and gives its messages. It never lives more than this process.
fn convert(program: &Path, from: &Path, to: &Path, job: &Job) -> std::result::Result<String, Failure> {
    let mut command = Command::new(program);
    // Its default is an Excel in Korean, with other fonts.
    command.arg(from).arg("-o").arg(to).args(["--xlsx-ui-script", "latin", "--jobs", "1"]);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: it is a system call that does not touch the memory. On Windows, the job of this process does it.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    let start = Instant::now();
    let mut child = loop {
        match command.spawn() {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy && start.elapsed() < BUSY_TIME => std::thread::sleep(Duration::from_millis(20)),
            result => break result.map_err(Failure::Start)?,
        }
    };
    let mut errors = child.stderr.take().expect("piped");
    // Read apart so that they never block it.
    let words = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut errors).take(64 * 1024).read_to_end(&mut text);
        let _ = std::io::copy(&mut errors, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    let start = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) => {}
            Err(error) => break Err(Failure::Start(error)),
        }
        // It also tells the window that this goes on.
        if let Err(error) = job.progress(0, 0, "Convirtiendo") {
            break Err(Failure::Stopped(error));
        }
        if start.elapsed() > TIME {
            break Err(Failure::Slow);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if ended.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let words = words.join().unwrap_or_default();
    if ended? { Ok(words) } else { Err(Failure::Words(words)) }
}

/// Its warnings, for the user.
fn notes(words: &str) -> Vec<String> {
    let (mut fonts, mut others) = (Vec::new(), Vec::new());
    for line in words.lines().filter_map(|line| line.strip_prefix("Warning: ")) {
        // They start with the format, as in "[DOCX] ".
        let line = line.split_once("] ").map_or(line, |(_, rest)| rest);
        let note = if let Some((from, to)) = line.strip_prefix("fallback: ").and_then(|rest| rest.rsplit_once(" rendered as ")) {
            if to != "data table" {
                fonts.push(format!("{from} por {to}"));
                continue;
            }
            let title = from.split_once('(').and_then(|(_, title)| title.strip_suffix(')')).unwrap_or_default();
            if title.is_empty() { "Un gráfico puede verse distinto".into() } else { format!("El gráfico «{title}» puede verse distinto") }
        } else if let Some(element) = line.strip_prefix("unsupported element: ") {
            format!("No se incluyó: {element}")
        } else if let Some(element) = line.strip_prefix("partial rendering of ") {
            format!("Se incluyó solo en parte: {element}")
        } else if let Some(reason) = line.strip_prefix("skipped: ") {
            format!("Se saltó una parte: {reason}")
        } else {
            line.to_owned()
        };
        if !others.contains(&note) {
            others.push(note);
        }
    }
    let extra = others.len().saturating_sub(MAX_NOTES);
    others.truncate(MAX_NOTES);
    if extra > 0 {
        others.push(format!("Y {extra} avisos más"));
    }
    if !fonts.is_empty() {
        others.insert(0, format!("Fuentes que este equipo no tiene y se cambiaron: {}", fonts.join(", ")));
    }
    others
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::files::{Found, Task as Any, perform};
    use crate::net::http::tests::serve;

    fn tar_gz(name: &str, content: &[u8]) -> Vec<u8> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, name, content).unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }

    /// The package of a server of this computer with this content.
    pub fn package(body: Vec<u8>, installed: u64) -> &'static Package {
        let sum: String = digest(&SHA256, &body).as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
        let size = body.len() as u64;
        let url = serve(move |_, stream| {
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).and_then(|()| stream.write_all(&body));
        });
        Box::leak(Box::new(Package { url: String::leak(url), sha256: String::leak(sum), size, installed }))
    }

    /// Package with a script instead of the program.
    pub fn fake(script: &str) -> &'static Package {
        package(tar_gz(&format!("carpeta/{PROGRAM}"), script.as_bytes()), script.len() as u64)
    }

    #[test]
    fn installs_and_deletes_the_program() {
        let scratch = Scratch::new();
        let package = fake("contenido");
        assert!(installed(&scratch.0, package).is_none());
        scratch.file("ajeno", "");
        std::fs::create_dir_all(scratch.0.join("office/0.1")).unwrap();
        let seen = std::cell::Cell::new(0);
        install(&scratch.0, package, &Stop::default(), &|bytes| seen.set(bytes)).unwrap();
        assert_eq!(seen.get(), package.size);
        let path = installed(&scratch.0, package).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "contenido");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&path.metadata().unwrap().permissions()) & 0o777, 0o755);
        // The version before is gone, and nothing else.
        assert!(!scratch.0.join("office/0.1").exists() && scratch.0.join("ajeno").exists());
        std::fs::write(&path, "a medias").unwrap();
        assert!(installed(&scratch.0, package).is_none());
        uninstall(&scratch.0).unwrap();
        uninstall(&scratch.0).unwrap();
        assert_eq!(list(&scratch.0), ["ajeno"]);
    }

    #[test]
    fn installs_only_what_it_expects() {
        let fail = |package: &Package, stop: &Stop| {
            let scratch = Scratch::new();
            let error = install(&scratch.0, package, stop, &|_| {}).unwrap_err().message;
            assert!(list(&scratch.0).is_empty(), "{error}");
            error
        };
        let good = fake("contenido");
        let go = Stop::default();
        assert!(fail(&Package { sha256: "00", ..*good }, &go).contains("no es lo que se esperaba"));
        assert!(fail(&Package { size: good.size + 9, sha256: "00", ..*good }, &go).contains("se cortó"));
        assert!(fail(&Package { size: good.size - 9, ..*good }, &go).contains("no es lo que se esperaba"));
        assert!(fail(package(tar_gz("otro", b"x"), 1), &go).contains("No se pudo instalar"));
        assert!(fail(package(b"nada".to_vec(), 1), &go).contains("No se pudo instalar"));
        let missing = serve(|_, stream| write!(stream, "HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n").unwrap());
        assert!(fail(&Package { url: String::leak(missing), ..*good }, &go).contains("404"));
        let stopped = Stop::default();
        stopped.set();
        fail(good, &stopped);
        assert!(fail(&Package { installed: u64::MAX / 2, ..*good }, &go).contains("espacio"));
    }

    #[test]
    fn explains_the_warnings() {
        let words = "Warning: [DOCX] fallback: chart (Ventas (2)) rendered as data table\nWarning: [DOCX] fallback: Calibri rendered as Carlito\n\
                     Warning: [XLSX] unsupported element: header &F\nWarning: [XLSX] unsupported element: header &F\nConverted: x\nWarning: [DOCX] fallback: Arial rendered as Liberation Sans";
        assert_eq!(
            notes(words),
            ["Fuentes que este equipo no tiene y se cambiaron: Calibri por Carlito, Arial por Liberation Sans", "El gráfico «Ventas (2)» puede verse distinto", "No se incluyó: header &F"]
        );
        let many: String = (0..20).map(|at| format!("Warning: [DOCX] skipped: {at}\n")).collect();
        assert_eq!((notes(&many).len(), notes(&many).last().unwrap().as_str(), notes("").len()), (MAX_NOTES + 1, "Y 12 avisos más", 0));
    }

    #[cfg(unix)]
    fn converted(script: &str, name: &str, content: &str) -> (Scratch, std::result::Result<Found, String>) {
        let scratch = Scratch::new();
        let program = scratch.file("programa", format!("#!/bin/sh\n{script}\n"));
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let input = Input::from_path(&scratch.file(name, content));
        let out = scratch.0.join("out");
        std::fs::create_dir(&out).unwrap();
        let found = perform(Any::Office(Task { program: (&*program).into() }), &[input], &out).remove(0);
        (scratch, found)
    }

    #[cfg(unix)]
    #[test]
    fn makes_a_pdf_with_the_program() {
        let (scratch, found) = converted("echo 'Warning: [DOCX] fallback: A rendered as B' >&2\necho \"%PDF-1.7 $4 $5\" > \"$3\"", "año 1.docx", "PK");
        let Ok(Found::Made(made)) = found else { panic!("{found:?}") };
        assert_eq!((made.name.as_str(), made.before, made.notes.len()), ("año 1.pdf", 2, 1));
        assert_eq!(std::fs::read_to_string(scratch.0.join("out/año 1.pdf")).unwrap(), "%PDF-1.7 --xlsx-ui-script latin\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn waits_for_a_program_that_is_still_open() {
        let scratch = Scratch::new();
        let program = scratch.file("programa", "#!/bin/sh\necho '%PDF-1.7' > \"$3\"\n");
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let input = Input::from_path(&scratch.file("a.docx", "PK"));
        let open = std::fs::OpenOptions::new().append(true).open(&program).unwrap();
        let busy = Command::new(&program).spawn().unwrap_err();
        assert_eq!(busy.kind(), std::io::ErrorKind::ExecutableFileBusy);
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(open);
        });
        let found = perform(Any::Office(Task { program: (&*program).into() }), &[input], &scratch.0).remove(0);
        assert!(matches!(found, Ok(Found::Made(_))), "{found:?}");
        closing.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn leaves_nothing_when_it_fails() {
        for (script, name, content, reason) in [
            ("echo no > \"$3\"; exit 1", "a.docx", "PK", "«a.docx» no se pudo convertir: está dañado"),
            ("echo no > \"$3\"", "a.docx", "PK", "«a.docx» no se pudo convertir"),
            ("echo 'memory allocation of 9 bytes failed' >&2; exit 1", "a.xlsx", "PK", "demasiada memoria"),
            ("exec sleep 60", "a.xlsx", "PK", "tarda demasiado"),
            ("exit 0", "a.doc", "PK", "no es un .docx ni un .xlsx"),
            ("exit 0", "a.docx", "hola", "no es un .docx ni un .xlsx"),
        ] {
            let (scratch, found) = converted(script, name, content);
            let error = found.unwrap_err();
            assert!(error.contains(reason), "{error}");
            assert!(list(&scratch.0.join("out")).is_empty(), "{reason}");
        }
    }
}
