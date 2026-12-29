//! What the listener needs: its program and its models. They are downloaded when the user asks for them.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use aws_lc_rs::digest::{Context, SHA256};

use crate::component;
use crate::error::{Error, Result};
use crate::files::disk;
use crate::net::{Stop, http};

/// A file of the web that always is the same.
#[derive(Debug, Clone, Copy)]
pub struct Part {
    /// Where it goes, inside of the folder of the listener.
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// Everything, so that the tests can have their own.
#[derive(Debug, Clone, Copy)]
pub struct Parts {
    pub engine: Part,
    /// Bytes of the program that `engine` has inside.
    pub installed: u64,
    /// For a graphics card and for the processor.
    pub speech: [Part; 2],
    pub voice: Part,
    pub translator: &'static [Part],
}

pub const VERSION: &str = "0.1.0";
const PROGRAM: &str = if cfg!(windows) { "tools-listener.exe" } else { "tools-listener" };

#[cfg(not(windows))]
const ENGINE: (Part, u64) = (
    Part {
        file: "tools-listener-0.1.0.tar.gz",
        url: "https://github.com/confiape/tools/releases/download/listener-v0.1.0/tools-listener-0.1.0-x86_64-linux.tar.gz",
        size: 9_852_611,
        sha256: "47151e66bc299623180fc5d0aac4aa4ba29555f901e1c095a74b7e873003f87c",
    },
    32_085_192,
);
#[cfg(windows)]
const ENGINE: (Part, u64) = (
    Part {
        file: "tools-listener-0.1.0.tar.gz",
        url: "https://github.com/confiape/tools/releases/download/listener-v0.1.0/tools-listener-0.1.0-x86_64-windows.tar.gz",
        size: 17_910_793,
        sha256: "3d01c84c33a1722808237c6249923e1c601ddf076676fa12668d5d978af34f11",
    },
    59_681_792,
);

/// Each file is of one revision that cannot change.
pub const PARTS: Parts = Parts {
    engine: ENGINE.0,
    installed: ENGINE.1,
    speech: [
        Part {
            file: "ggml-large-v3-turbo-q5_0.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
            size: 574_041_195,
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        },
        Part {
            file: "ggml-small.en-q5_1.bin",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.en-q5_1.bin",
            size: 190_098_681,
            sha256: "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
        },
    ],
    voice: Part {
        file: "ggml-silero-v6.2.0.bin",
        url: "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
        size: 885_098,
        sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
    },
    translator: &[
        Part {
            file: "opus-en-es/model.bin",
            url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/model.bin",
            size: 242_678_621,
            sha256: "bd11ca371fb16da7e9a79602d472c16e339af94d8f71a9927a118a781726a11e",
        },
        Part {
            file: "opus-en-es/config.json",
            url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/config.json",
            size: 266,
            sha256: "6bbca4937a83db5052caba2af3fe3ffbed7304c9e23c6b2bbf2dc360e937930f",
        },
        Part {
            file: "opus-en-es/shared_vocabulary.json",
            url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/shared_vocabulary.json",
            size: 1_058_959,
            sha256: "c7a6f1e3f43c2bff87035785f00792c3daeb079272263e4f5715b720c3269065",
        },
        Part {
            file: "opus-en-es/source.spm",
            url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/source.spm",
            size: 804_235,
            sha256: "b1763341d3a71262ed5aacc3f8287d3c3c2f2ae82295e11d03aea80879c98009",
        },
        Part {
            file: "opus-en-es/target.spm",
            url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/target.spm",
            size: 824_118,
            sha256: "c70086dcac73d9c759cca0b5f195a073033906dcd29433d6c5fe74e66b2cc8da",
        },
    ],
};

/// In the folder for temporary files, because all of it can be downloaded again.
#[derive(Debug, Clone)]
pub struct Place(PathBuf);

/// Asked at once. A connection that hangs only loses one.
const PIECE: u64 = 16 * 1024 * 1024;
/// Tries in a row in which nothing comes.
const TRIES: u32 = if cfg!(test) { 2 } else { 6 };

impl Place {
    pub fn new(cache: &Path) -> Self {
        Self(cache.join("listener"))
    }

    pub fn path(&self, part: &Part) -> PathBuf {
        self.0.join(part.file)
    }

    pub fn translator(&self) -> PathBuf {
        self.0.join("opus-en-es")
    }

    /// The program, if it is there and whole.
    pub fn program(&self, parts: &Parts) -> Option<PathBuf> {
        let path = self.0.join("engine").join(VERSION).join(PROGRAM);
        has(&path, parts.installed).then_some(path)
    }

    /// The models that are not here yet.
    pub fn missing(&self, parts: &Parts, with_card: bool) -> Vec<Part> {
        let speech = parts.speech[usize::from(!with_card)];
        [speech, parts.voice].iter().chain(parts.translator).filter(|part| !has(&self.path(part), part.size)).copied().collect()
    }

    /// Bytes that it takes in the disk.
    pub fn used(&self) -> u64 {
        fn sum(folder: &Path) -> u64 {
            let entries = fs::read_dir(folder).into_iter().flatten().flatten();
            entries.map(|entry| if entry.path().is_dir() { sum(&entry.path()) } else { entry.metadata().map_or(0, |info| info.len()) }).sum()
        }
        sum(&self.0)
    }

    pub fn remove(&self) -> Result<()> {
        match fs::remove_dir_all(&self.0) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::new(format!("No se pudo eliminar: {}", disk::explain(&error)))),
            _ => Ok(()),
        }
    }

    /// Downloads the program, and leaves it ready.
    pub fn install(&self, parts: &Parts, stop: &Stop, progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
        if let Some(program) = self.program(parts) {
            return Ok(program);
        }
        self.download(&[parts.engine], stop, progress)?;
        let package = self.path(&parts.engine);
        let engine = self.0.join("engine");
        let new = engine.join(format!("{VERSION}.part"));
        let made = (|| {
            let bytes = fs::read(&package)?;
            // Any other version goes away.
            match fs::remove_dir_all(&engine) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                _ => fs::create_dir_all(&new)?,
            }
            let mut file = File::create_new(new.join(PROGRAM))?;
            component::extract(&bytes, PROGRAM, &mut file)?;
            file.sync_all()?;
            #[cfg(unix)]
            file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            drop(file);
            fs::rename(&new, engine.join(VERSION))
        })();
        let _ = fs::remove_file(&package);
        made.map_err(|error| Error::new(format!("No se pudo instalar: {}", disk::explain(&error))))?;
        self.program(parts).ok_or_else(|| Error::new("No se pudo instalar: el programa no es el que se esperaba"))
    }

    /// Downloads what is given. What came before a cut or a cancel stays, and the next time it goes on from there.
    /// `progress` gets the bytes that are here and all of them.
    pub fn download(&self, parts: &[Part], stop: &Stop, progress: &dyn Fn(u64, u64)) -> Result<()> {
        let total: u64 = parts.iter().map(|part| part.size).sum();
        let here: u64 = parts.iter().map(|part| fs::metadata(self.half(part)).map_or(0, |info| info.len().min(part.size))).sum();
        let failed = |error: std::io::Error| Error::new(format!("No se pudo guardar: {}", disk::explain(&error)));
        fs::create_dir_all(&self.0).map_err(failed)?;
        // With room for the program out of its package, and for the rest of the system.
        if disk::free_space(&self.0).is_some_and(|free| free < total - here + 200_000_000) {
            return Err(Error::new("No queda espacio en el disco"));
        }
        let mut before = 0;
        for part in parts {
            self.fetch(part, stop, &|done| progress(before + done, total))?;
            before += part.size;
        }
        Ok(())
    }

    fn half(&self, part: &Part) -> PathBuf {
        self.0.join(format!("{}.part", part.file))
    }

    fn fetch(&self, part: &Part, stop: &Stop, progress: &dyn Fn(u64)) -> Result<()> {
        let half = self.half(part);
        let failed = |error: std::io::Error| Error::new(format!("No se pudo guardar: {}", disk::explain(&error)));
        fs::create_dir_all(half.parent().expect("it has a folder")).map_err(failed)?;
        let mut file = OpenOptions::new().create(true).append(true).open(&half).map_err(failed)?;
        let mut tries = 0;
        loop {
            let have = file.metadata().map_err(failed)?.len();
            progress(have.min(part.size));
            if have >= part.size {
                break;
            }
            if stop.is_set() {
                return Err(Error::new("Cancelado"));
            }
            let error = match http::fetch(part.url, have, (have + PIECE).min(part.size), &mut file, stop, &|done| progress(have + done)) {
                Ok(None) => {
                    tries = 0;
                    continue;
                }
                // It will say the same again.
                Ok(Some(status @ (401..=404 | 410 | 416))) => return Err(Error::new(format!("El servidor respondió {status}. Puede que ese archivo ya no esté."))),
                Ok(Some(status)) => Error::new(format!("El servidor respondió {status}. Prueba más tarde.")),
                Err(error) => error,
            };
            let moved = file.metadata().map_err(failed)?.len() > have;
            tries = if moved { 0 } else { tries + 1 };
            if tries >= TRIES || !stop.sleep(Duration::from_secs(1 << tries.min(4))) {
                return Err(if stop.is_set() { Error::new("Cancelado") } else { error });
            }
        }
        drop(file);
        if sum(&half, stop).map_err(failed)? != part.sha256 {
            if stop.is_set() {
                return Err(Error::new("Cancelado"));
            }
            fs::remove_file(&half).map_err(failed)?;
            return Err(Error::new("Lo descargado no es lo que se esperaba, así que no se usó. Vuelve a intentarlo."));
        }
        fs::rename(&half, self.path(part)).map_err(failed)
    }
}

fn has(path: &Path, size: u64) -> bool {
    fs::metadata(path).is_ok_and(|info| info.is_file() && info.len() == size)
}

/// The SHA-256 of a file, or "" when it is stopped.
fn sum(path: &Path, stop: &Stop) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut context = Context::new(&SHA256);
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if stop.is_set() {
            return Ok(String::new());
        }
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => context.update(&buffer[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(context.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
pub mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::files::disk::tests::{Scratch, list};
    use crate::net::http::tests::serve;

    fn hash(bytes: &[u8]) -> &'static str {
        String::leak(aws_lc_rs::digest::digest(&SHA256, bytes).as_ref().iter().map(|byte| format!("{byte:02x}")).collect())
    }

    /// Serves files by pieces. Each answer sends at most `cut` bytes, and then the connection ends. Gives the pieces that were asked for.
    pub fn server(files: Vec<Vec<u8>>, cut: usize) -> (&'static str, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let base = serve(move |request, stream| {
            use std::io::Write;
            let at: usize = request[5..6].parse().unwrap();
            let range = request.lines().find_map(|line| line.to_lowercase().strip_prefix("range: bytes=").map(str::to_owned)).unwrap();
            let (from, to) = range.split_once('-').unwrap();
            let piece = &files[at][from.parse().unwrap()..=to.parse().unwrap()];
            log.lock().unwrap().push(format!("{at}:{range}"));
            let _ = write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\r\n", piece.len()).and_then(|()| stream.write_all(&piece[..piece.len().min(cut)]));
        });
        (String::leak(base), asked)
    }

    pub fn part(base: &str, at: usize, file: &'static str, content: &[u8]) -> Part {
        Part { file, url: String::leak(format!("{base}/{at}")), size: content.len() as u64, sha256: hash(content) }
    }

    /// Everything from a server of this computer, with a script as the program.
    pub fn parts(script: &str) -> &'static Parts {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_size(script.len() as u64);
        tar.append_data(&mut header, format!("carpeta/{PROGRAM}"), script.as_bytes()).unwrap();
        let engine = tar.into_inner().unwrap().finish().unwrap();
        let models = [b"grande".to_vec(), b"chico".to_vec(), b"voz".to_vec(), b"traductor".to_vec()];
        let (base, _) = server([vec![engine.clone()], models.to_vec()].concat(), usize::MAX);
        let model = |at: usize, file| part(base, at + 1, file, &models[at]);
        Box::leak(Box::new(Parts {
            engine: part(base, 0, "engine.tar.gz", &engine),
            installed: script.len() as u64,
            speech: [model(0, "large.bin"), model(1, "small.bin")],
            voice: model(2, "voice.bin"),
            translator: Vec::leak(vec![model(3, "opus-en-es/model.bin")]),
        }))
    }

    #[test]
    fn goes_on_where_it_was() {
        let scratch = Scratch::new();
        let place = Place::new(&scratch.0);
        let content: Vec<u8> = (0..1000u32).map(|at| at as u8).collect();
        let (base, asked) = server(vec![content.clone()], 400);
        let part = part(base, 0, "a/model.bin", &content);
        fs::create_dir_all(scratch.0.join("listener/a")).unwrap();
        fs::write(scratch.0.join("listener/a/model.bin.part"), &content[..100]).unwrap();
        let seen = Mutex::new(Vec::new());
        place.download(&[part], &Stop::default(), &|done, total| seen.lock().unwrap().push((done, total))).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["0:100-999", "0:500-999", "0:900-999"]);
        assert_eq!(fs::read(place.path(&part)).unwrap(), content);
        assert!(!scratch.0.join("listener/a/model.bin.part").exists());
        let seen = seen.into_inner().unwrap();
        assert!(seen.is_sorted() && seen[0] == (100, 1000) && seen.last() == Some(&(1000, 1000)), "{seen:?}");
    }

    #[test]
    fn uses_only_what_it_expects() {
        let scratch = Scratch::new();
        let place = Place::new(&scratch.0);
        let (base, _) = server(vec![b"contenido".to_vec()], usize::MAX);
        let good = part(base, 0, "model.bin", b"contenido");
        let fail = |part: Part, stop: &Stop| place.download(&[part], stop, &|_, _| {}).unwrap_err().message;
        assert!(fail(Part { sha256: "00", ..good }, &Stop::default()).contains("no es lo que se esperaba"));
        assert_eq!(list(&scratch.0), ["listener/"]);
        assert!(fail(Part { size: u64::MAX / 2, ..good }, &Stop::default()).contains("espacio"));
        let missing = serve(|_, stream| std::io::Write::write_all(stream, b"HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n").unwrap());
        assert!(fail(Part { url: String::leak(missing), ..good }, &Stop::default()).contains("404"));
        let down = serve(|_, _| {});
        fail(Part { url: String::leak(down), ..good }, &Stop::default());
        // What came stays after a cancel.
        fs::write(scratch.0.join("listener/model.bin.part"), "con").unwrap();
        let stop = Stop::default();
        stop.set();
        assert_eq!(fail(good, &stop), "Cancelado");
        assert_eq!(fs::read(scratch.0.join("listener/model.bin.part")).unwrap(), b"con");
        assert!(!place.path(&good).exists());
    }

    #[test]
    fn installs_each_thing_once() {
        let scratch = Scratch::new();
        let place = Place::new(&scratch.0);
        let parts = parts("programa");
        assert!(place.program(parts).is_none() && place.used() == 0);
        fs::create_dir_all(scratch.0.join("listener/engine/0.0.1")).unwrap();
        let program = place.install(parts, &Stop::default(), &|_, _| {}).unwrap();
        assert_eq!(fs::read(&program).unwrap(), b"programa");
        assert_eq!(place.install(&Parts { engine: Part { url: "http://127.0.0.1:1", ..parts.engine }, ..*parts }, &Stop::default(), &|_, _| {}).unwrap(), program);
        assert_eq!(list(&scratch.0.join("listener/engine")), [format!("{VERSION}/"), format!("{VERSION}/{PROGRAM}")]);
        let names = |with_card| place.missing(parts, with_card).iter().map(|part| part.file).collect::<Vec<_>>();
        assert_eq!(names(true), ["large.bin", "voice.bin", "opus-en-es/model.bin"]);
        assert_eq!(names(false), ["small.bin", "voice.bin", "opus-en-es/model.bin"]);
        place.download(&place.missing(parts, false), &Stop::default(), &|_, _| {}).unwrap();
        assert_eq!((names(false).len(), names(true)), (0, vec!["large.bin"]));
        assert_eq!(place.used(), 8 + 5 + 3 + 9);
        place.remove().unwrap();
        place.remove().unwrap();
        assert!(list(&scratch.0).is_empty());
    }

    #[test]
    fn every_part_is_pinned() {
        for part in [PARTS.engine, PARTS.voice].iter().chain(&PARTS.speech).chain(PARTS.translator) {
            assert!(part.sha256.len() == 64 && part.url.starts_with("https://") && part.size > 0, "{}", part.file);
        }
        assert!(PARTS.engine.url.contains(&format!("listener-v{VERSION}/")));
    }
}
