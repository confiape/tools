//! The process that works with files, as the application starts it. A bad file
//! can take that process down, but never the one of the window.
#![cfg(debug_assertions)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tools_core::env::Env;
use tools_core::files::work::{Origin, Outcome, Source, Target, Work};
use tools_core::files::worker::Fail;
use tools_core::files::{Found, Task, archive, pdf, picture};

struct Program;

impl Env for Program {
    fn setting(&self, _key: &str) -> Option<String> {
        None
    }

    fn set_setting(&self, _key: &str, _value: &str) {}

    fn worker(&self) -> Option<Command> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tools-slint"));
        command.arg("--worker");
        Some(command)
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("worker-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str, content: &[u8]) -> Source {
        let path = self.0.join(name);
        std::fs::write(&path, content).unwrap();
        Source { name: name.into(), size: None, place: Origin::Path(path) }
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(task: Task, sources: Vec<Source>, folder: Option<&Path>) -> Work {
    let env: Arc<dyn Env> = Arc::new(Program);
    Work::start(&env, task, sources, folder.map(|folder| Target { folder: Some(folder.into()), name: "resultados".into(), always_folder: false }))
}

fn wait(work: Work) -> Result<Outcome, String> {
    let mut work = Some(work);
    loop {
        if let Some(result) = Work::take_result(&mut work) {
            return result;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn survives_every_way_to_fail() {
    let scratch = Scratch::new("fail");
    let files = ["one", "bad", "two"].map(|name| scratch.file(name, b"x")).to_vec();
    for (fail, reason) in [(Fail::Panic, "dañado"), (Fail::Memory, "demasiada memoria"), (Fail::Stack, "dañado")] {
        let items = wait(start(Task::Fail(fail), files.clone(), None)).unwrap().items;
        assert!(items[0].is_ok() && items[2].is_ok(), "{fail:?}: the others go on: {items:?}");
        assert!(items[1].as_ref().unwrap_err().contains(reason), "{fail:?}: {items:?}");
    }
    // One that never ends stops at once when it is cancelled.
    let work = start(Task::Fail(Fail::Hang), files, None);
    std::thread::sleep(Duration::from_millis(300));
    let before = Instant::now();
    drop(work);
    tools_core::files::work::shut_down(Duration::from_secs(5));
    assert!(before.elapsed() < Duration::from_secs(2));
}

#[test]
fn works_with_real_files_and_leaves_nothing_else() {
    let scratch = Scratch::new("real");
    let svg = scratch.file("dibujo ñ.svg", br##"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="20"><circle r="9" cx="15" cy="10" fill="#0a0"/></svg>"##);
    let options = picture::Options { format: picture::Format::Png, quality: 80, lossless: false, resize: picture::Resize::Width(300) };
    let outcome = wait(start(Task::Picture(picture::Task::Convert(options)), vec![svg], Some(&scratch.0))).unwrap();
    assert_eq!(outcome.saved.unwrap().name, "dibujo ñ.png");
    let png = Source { name: "dibujo ñ.png".into(), size: None, place: Origin::Path(scratch.0.join("dibujo ñ.png")) };
    let options = pdf::from_images::Options { name: "d.pdf".into(), paper: pdf::from_images::Paper::A4, orientation: pdf::from_images::Orientation::Auto, margin: 0 };
    let outcome = wait(start(Task::Pdf(pdf::Task::FromImages(options)), vec![png], Some(&scratch.0))).unwrap();
    assert!(matches!(&outcome.items[0], Ok(Found::Made(made)) if made.count == 1), "{outcome:?}");
    let folder = Source { name: "todo".into(), size: None, place: Origin::Path(scratch.0.clone()) };
    let outcome = wait(start(Task::Archive(archive::Task::Create { format: archive::Format::SevenZ, name: "todo.7z".into() }), vec![folder], Some(&scratch.0))).unwrap();
    assert!(matches!(&outcome.items[0], Ok(Found::Made(made)) if made.notes == ["3 archivos dentro"]), "{outcome:?}");
    assert_eq!(scratch.names(), ["d.pdf", "dibujo ñ.png", "dibujo ñ.svg", "todo.7z"]);
}

/// The window can end without a chance to clean up.
#[test]
fn the_worker_cleans_up_if_the_window_disappears() {
    use std::io::Write;
    let scratch = Scratch::new("orphan");
    let folder = scratch.0.join(".tools-slint-1-1");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("half"), "x").unwrap();
    scratch.file("bad", b"x");
    let request = format!(r#"{{"task":{{"Fail":"Hang"}},"inputs":[{{"name":"bad","place":{{"Path":{:?}}}}}],"skip":[],"folder":{folder:?}}}"#, scratch.0.join("bad"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_tools-slint")).arg("--worker").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{request}").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none(), "it is working");
    drop(input);
    assert_eq!(child.wait().unwrap().code(), Some(5));
    assert!(!folder.exists());
}
