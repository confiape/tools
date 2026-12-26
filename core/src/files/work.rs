//! Starts tasks in the worker, follows them, and gives their results a final name.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::disk::{self, WorkFolder};
use super::worker::{self, Request};
use super::{Found, Input, Job, Message, NativePath, Task, names, picture};
use crate::env::{Env, SavedFile};
use crate::ui::{Picked, PickedSource};

/// A worker that says nothing in all these waits is not going to end. They are
/// short because Android stops the application, clocks apart, in the background.
const WAIT: Duration = Duration::from_secs(5);
const MAX_WAITS: u32 = 36;

/// File that the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub size: Option<u64>,
    pub place: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Origin {
    Path(PathBuf),
    /// Address that only Android understands.
    Uri(String),
}

impl Source {
    pub fn new(picked: &Picked) -> Result<Self, String> {
        let (size, place) = match &picked.source {
            PickedSource::Path(path) => (std::fs::metadata(path).ok().filter(|info| info.is_file()).map(|info| info.len()), Origin::Path(path.clone())),
            PickedSource::Uri { uri, size } => (*size, Origin::Uri(uri.clone())),
            PickedSource::Bytes(_) => return Err("El archivo no se puede abrir de esta forma".into()),
            PickedSource::Failed(reason) => return Err(reason.clone()),
        };
        Ok(Self { name: picked.name.clone(), size, place })
    }

    pub fn path(&self) -> Option<&Path> {
        match &self.place {
            Origin::Path(path) => Some(path),
            Origin::Uri(_) => None,
        }
    }
}

/// Where the results go.
#[derive(Debug, Clone)]
pub struct Target {
    /// None where the system decides, as on Android.
    pub folder: Option<PathBuf>,
    /// Name of the new folder when there are several results.
    pub name: String,
    /// A folder even for a single result.
    pub always_folder: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    /// One for each file, or a single one when they go together.
    pub items: Vec<Result<Found, String>>,
    /// The new file, or the folder that has them.
    pub saved: Option<SavedFile>,
    /// Each new file, up to [`MAX_FILES`].
    pub files: Vec<SavedFile>,
}

impl Outcome {
    /// What the buttons work with: the only file or the new folder, or where a folder
    /// cannot be opened, all its files.
    pub fn reachable(&self) -> &[SavedFile] {
        match &self.saved {
            Some(saved) if saved.is_reachable() => std::slice::from_ref(saved),
            _ => &self.files,
        }
    }
}

/// Enough to choose from in a list.
pub const MAX_FILES: usize = 500;

#[derive(Debug, Clone)]
pub enum State {
    /// Part done, negative when unknown, and what it is doing.
    Running(f32, String),
    Finished(Result<Outcome, String>),
}

struct Shared {
    state: Mutex<State>,
    is_cancelled: AtomicBool,
    child: Mutex<Option<Child>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn cancel(&self) {
        self.is_cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = &mut *lock(&self.child) {
            let _ = child.kill();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.is_cancelled.load(Ordering::SeqCst)
    }
}

/// Works that have not ended, to stop them before the application closes.
static ACTIVE: Mutex<Vec<Arc<Shared>>> = Mutex::new(Vec::new());
static ENDED: Condvar = Condvar::new();

/// Cancels everything and waits for its clean-up, for when the application closes.
pub fn shut_down(timeout: Duration) {
    let active = lock(&ACTIVE);
    for work in &*active {
        work.cancel();
    }
    drop(ENDED.wait_timeout_while(active, timeout, |active| !active.is_empty()));
}

/// Something that runs apart from the screen. Dropping it cancels it, and
/// deletes what it had written.
pub struct Work(Arc<Shared>);

impl Drop for Work {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Work {
    /// Runs a task with these files. Only the tasks that write need a target.
    pub fn start(env: &Arc<dyn Env>, task: Task, sources: Vec<Source>, target: Option<Target>) -> Self {
        let env = env.clone();
        Self::spawn(move |shared| execute(&*env, shared, &task, &sources, target.as_ref()))
    }

    /// Runs code of this process that does not read files made by others. It
    /// ends even if the work is dropped.
    pub fn run(action: impl FnOnce(&dyn Fn(f32, &str)) -> Result<Outcome, String> + Send + 'static) -> Self {
        Self::spawn(move |shared| action(&|part, label| *lock(&shared.state) = State::Running(part, label.to_owned())))
    }

    /// As [`Work::run`], for what only reads and can stop when it is dropped.
    pub fn watch(action: impl FnOnce(&dyn Fn(f32, &str), &AtomicBool) + Send + 'static) -> Self {
        Self::spawn(move |shared| {
            action(&|part, label| *lock(&shared.state) = State::Running(part, label.to_owned()), &shared.is_cancelled);
            Ok(Outcome::default())
        })
    }

    fn spawn(action: impl FnOnce(&Shared) -> Result<Outcome, String> + Send + 'static) -> Self {
        let shared = Arc::new(Shared { state: Mutex::new(State::Running(-1.0, String::new())), is_cancelled: AtomicBool::new(false), child: Mutex::new(None) });
        lock(&ACTIVE).push(shared.clone());
        let own = shared.clone();
        let end = move |shared: &Arc<Shared>, result| {
            *lock(&shared.state) = State::Finished(result);
            lock(&ACTIVE).retain(|other| !Arc::ptr_eq(other, shared));
            ENDED.notify_all();
        };
        let task = move || {
            let result = action(&own);
            end(&own, result);
        };
        if let Err(error) = std::thread::Builder::new().name("files".into()).stack_size(worker::STACK).spawn(task) {
            end(&shared, Err(error.to_string()));
        }
        Self(shared)
    }

    pub fn state(&self) -> State {
        lock(&self.0.state).clone()
    }

    /// The end of the work, once.
    pub fn take_result(work: &mut Option<Self>) -> Option<Result<Outcome, String>> {
        match work.as_ref()?.state() {
            State::Running(..) => None,
            State::Finished(result) => {
                *work = None;
                Some(result)
            }
        }
    }
}

fn execute(env: &dyn Env, shared: &Shared, task: &Task, sources: &[Source], target: Option<&Target>) -> Result<Outcome, String> {
    let cache = || env.cache_folder().map(|folder| folder.join("files")).unwrap_or_else(std::env::temp_dir);
    let folder = match target {
        None => None,
        Some(target) => {
            let parent = target.folder.clone().unwrap_or_else(cache);
            if target.folder.is_none() {
                let _ = std::fs::create_dir_all(&parent);
            }
            let folder = WorkFolder::new(&parent).map_err(|error| format!("No se puede escribir en la carpeta «{}»: {}. Elige otra.", parent.display(), disk::explain(&error)))?;
            Some(folder)
        }
    };
    let (inputs, _open) = prepare(env, shared, task, sources, &cache())?;
    let mut items = run_task(env, shared, task, &inputs, folder.as_ref().map(WorkFolder::path))?;
    if task.is_for_each() {
        for (item, source) in items.iter_mut().zip(sources) {
            // The worker may have read a copy in another format.
            if let (Ok(Found::Made(made)), Some(size), Origin::Uri(_)) = (item, source.size, &source.place) {
                made.before = size;
            }
        }
    }
    if shared.is_cancelled() {
        return Err("Cancelado".into());
    }
    // Half of a result is worse than none.
    let is_complete = task.is_for_each() || items.iter().all(Result::is_ok);
    let (saved, files) = match (&folder, target) {
        (Some(folder), Some(target)) if is_complete => publish(env, shared, folder.path(), target)?.unzip(),
        _ => (None, None),
    };
    Ok(Outcome { items, saved, files: files.unwrap_or_default() })
}

/// Files that must stay open, and copies that must not be deleted, during the task.
type Kept = (Vec<File>, Option<WorkFolder>);

/// Makes the files reachable for the worker.
fn prepare(env: &dyn Env, shared: &Shared, task: &Task, sources: &[Source], cache: &Path) -> Result<(Vec<Input>, Kept), String> {
    let (mut open, mut copies) = (Vec::new(), None);
    let mut inputs = Vec::new();
    for source in sources {
        if shared.is_cancelled() {
            return Err("Cancelado".into());
        }
        let uri = match &source.place {
            Origin::Path(path) => {
                inputs.push(Input { name: source.name.clone(), ..Input::from_path(path) });
                continue;
            }
            Origin::Uri(uri) => uri,
        };
        *lock(&shared.state) = State::Running(-1.0, format!("Abriendo «{}»", source.name));
        match reach(env, uri, source, task.reads_pictures(), cache, &mut copies) {
            #[cfg(unix)]
            Ok(Reached::Open(file)) => {
                inputs.push(Input { name: source.name.clone(), place: super::Place::Descriptor(std::os::fd::AsRawFd::as_raw_fd(&file)) });
                open.push(file);
            }
            Ok(Reached::Copy(path)) => inputs.push(Input { name: source.name.clone(), ..Input::from_path(&path) }),
            // The worker tells the error of each file that it cannot open.
            Err(error) if task.is_for_each() => {
                eprintln!("tools-slint: {uri}: {error}");
                inputs.push(Input { name: source.name.clone(), ..Input::from_path(Path::new("/no-accesible")) });
            }
            Err(error) => return Err(format!("No se pudo leer «{}»: {error}", source.name)),
        }
    }
    let _ = &mut open;
    Ok((inputs, (open, copies)))
}

enum Reached {
    #[cfg(unix)]
    Open(File),
    Copy(PathBuf),
}

fn reach(env: &dyn Env, uri: &str, source: &Source, decodes: bool, cache: &Path, copies: &mut Option<WorkFolder>) -> Result<Reached, String> {
    use std::io::{Seek, SeekFrom};
    let explain = |error: std::io::Error| disk::explain(&error);
    let mut file = env.open_uri(uri).map_err(explain)?;
    let can_seek = file.metadata().is_ok_and(|info| info.is_file()) && file.seek(SeekFrom::Start(0)).is_ok();
    let mut place = || -> Result<PathBuf, String> {
        if copies.is_none() {
            let _ = std::fs::create_dir_all(cache);
            *copies = Some(WorkFolder::new(cache).map_err(explain)?);
        }
        let folder = copies.as_ref().expect("just created").path();
        Ok(folder.join(std::fs::read_dir(folder).map_err(explain)?.count().to_string()))
    };
    if !can_seek {
        // Some applications, such as the ones for cloud storage, send it bit by bit.
        let path = place()?;
        std::io::copy(&mut file, &mut File::create(&path).map_err(explain)?).map_err(explain)?;
        return Ok(Reached::Copy(path));
    }
    if decodes {
        let mut start = [0; 32];
        let count = file.read(&mut start).map_err(explain)?;
        file.seek(SeekFrom::Start(0)).map_err(explain)?;
        if picture::is_heif(&start[..count]) {
            let path = place()?;
            match env.decode_image(uri, &path) {
                Ok(()) => return Ok(Reached::Copy(path)),
                // The worker explains that it cannot read it.
                Err(error) => eprintln!("tools-slint: {}: {error}", source.name),
            }
        }
    }
    #[cfg(unix)]
    return Ok(Reached::Open(file));
    #[cfg(not(unix))]
    unreachable!("only Android has these files")
}

/// Results of the files so far.
type Items = Vec<Option<Result<Found, String>>>;

fn run_task(env: &dyn Env, shared: &Shared, task: &Task, inputs: &[Input], folder: Option<&Path>) -> Result<Vec<Result<Found, String>>, String> {
    let count = if task.is_for_each() { inputs.len() } else { 1 };
    let mut items: Items = vec![None; count];
    while items.iter().any(Option::is_none) {
        let Some(command) = env.worker().filter(|_| !task.runs_here()) else {
            run_here(shared, task, inputs, folder, &mut items);
            break;
        };
        let known: Vec<_> = folder.map(entries).unwrap_or_default();
        let ended = run_worker(command, shared, task, inputs, folder, &mut items);
        if shared.is_cancelled() {
            return Err("Cancelado".into());
        }
        if let Err((current, reason)) = ended {
            // What it was doing is lost. The next process goes on with the rest.
            let at = current.filter(|&at| items[at].is_none()).or_else(|| items.iter().position(Option::is_none)).unwrap_or(0);
            items[at] = Some(Err(reason));
            if let Some(folder) = folder {
                let finished: usize = items.iter().flatten().filter_map(|item| if let Ok(Found::Made(made)) = item { Some(made.count) } else { None }).sum();
                remove_unfinished(folder, &known, finished);
            }
        }
    }
    Ok(items.into_iter().flatten().collect())
}

/// Files of a folder, the oldest first: the names carry no order.
fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    entries.sort_by_key(|path| path.metadata().and_then(|info| info.modified()).ok());
    entries
}

/// Deletes what a process left half written: it makes one file at a time, so
/// it is the newest one when there are more than the finished ones.
fn remove_unfinished(folder: &Path, known: &[PathBuf], finished: usize) {
    let mut entries = entries(folder);
    while entries.len() > finished {
        let Some(last) = entries.pop().filter(|path| !known.contains(path)) else { return };
        let _ = std::fs::remove_file(last);
    }
}

/// Tells the progress of one file as part of all of them.
fn receive(shared: &Shared, inputs: &[Input], items: &mut Items, current: &mut Option<usize>, message: Message) {
    let part = |inside: f32| {
        let done = items.iter().filter(|item| item.is_some()).count() as f32;
        if items.len() == 1 { inside } else { (done + inside.max(0.0)) / items.len() as f32 }
    };
    match message {
        Message::Start(at) => {
            let label = if items.len() > 1 { format!("{} de {}: {}", at + 1, items.len(), inputs[at].name) } else { String::new() };
            *lock(&shared.state) = State::Running(part(-1.0), label);
            *current = Some(at);
        }
        Message::Progress(inside, label) => {
            let state = &mut *lock(&shared.state);
            let label = match state {
                State::Running(_, known) if items.len() > 1 => std::mem::take(known),
                _ => label,
            };
            *state = State::Running(part(inside), label);
        }
        Message::Done(at, result) => {
            if let Some(item) = items.get_mut(at) {
                *item = Some(result);
            }
            *current = None;
        }
        Message::End => {}
    }
}

/// For what the system only gives to this process, and for tests, which have no program to start.
fn run_here(shared: &Shared, task: &Task, inputs: &[Input], folder: Option<&Path>, items: &mut Items) {
    let state = std::cell::RefCell::new((items, None));
    let report = |message| {
        let (items, current) = &mut *state.borrow_mut();
        receive(shared, inputs, items, current, message);
    };
    worker::perform(task, &Job::new(inputs, folder.unwrap_or(Path::new("")), &report, &shared.is_cancelled), &[]);
}

/// Fails with the file it was on, and the reason for the user.
fn run_worker(mut command: Command, shared: &Shared, task: &Task, inputs: &[Input], folder: Option<&Path>, items: &mut Items) -> Result<(), (Option<usize>, String)> {
    let failed = |error: &dyn std::fmt::Display| (None, format!("No se pudo iniciar el proceso de trabajo: {error}"));
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    share_files(&mut command, inputs);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|error| failed(&error))?;
    let (mut input, output, mut errors) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    *lock(&shared.child) = Some(child);
    if shared.is_cancelled() {
        shared.cancel();
    }

    let done = items.iter().enumerate().filter(|(_, item)| item.is_some()).map(|(at, _)| at).collect();
    let request = Request { task: task.clone(), inputs: inputs.to_vec(), skip: done, folder: folder.map(NativePath::from) };
    let mut line = serde_json::to_vec(&request).map_err(|error| failed(&error))?;
    line.push(b'\n');
    let (sender, messages) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<Message>(&line) else { continue };
            if sender.send(message).is_err() {
                return;
            }
        }
    });
    // Its last words. Read apart so that they never block it.
    let words = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut errors).take(16 * 1024).read_to_end(&mut text);
        let _ = std::io::copy(&mut errors, &mut std::io::sink());
        String::from_utf8_lossy(&text).into_owned()
    });
    // It fails only if the process has ended, which shows below. The input stays open until then.
    let _ = input.write_all(&line).and_then(|()| input.flush());

    let (mut current, mut has_ended, mut is_stuck) = (None, false, false);
    let mut waits = 0;
    loop {
        let message = messages.recv_timeout(WAIT);
        waits = if message.is_err() { waits + 1 } else { 0 };
        match message {
            Ok(Message::End) => has_ended = true,
            Ok(message) => receive(shared, inputs, items, &mut current, message),
            Err(RecvTimeoutError::Timeout) if waits < MAX_WAITS => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                is_stuck = true;
                if let Some(child) = &mut *lock(&shared.child) {
                    let _ = child.kill();
                }
            }
        }
    }
    if let Some(mut child) = lock(&shared.child).take() {
        // It has closed its output, so it is ending. A cancelled one is already gone.
        let _ = child.wait();
    }
    drop(input);
    if has_ended {
        return Ok(());
    }
    let words = words.join().unwrap_or_default();
    if !words.is_empty() && !shared.is_cancelled() {
        eprintln!("tools-slint: worker: {}", words.trim());
    }
    let reason = if is_stuck {
        "Tardó demasiado sin avanzar. El archivo puede estar dañado."
    } else if words.contains("memory allocation") || words.contains("out of memory") {
        "Necesita demasiada memoria. El archivo es demasiado grande o está dañado."
    } else {
        "No se pudo procesar. El archivo está dañado o tiene un contenido que no se admite."
    };
    Err((current, reason.into()))
}

/// Keeps the open files of the request open in the new process.
#[cfg(unix)]
fn share_files(command: &mut Command, inputs: &[Input]) {
    use std::os::unix::process::CommandExt;
    let numbers: Vec<i32> = inputs.iter().filter_map(|input| if let super::Place::Descriptor(number) = input.place { Some(number) } else { None }).collect();
    if numbers.is_empty() {
        return;
    }
    let share = move || {
        for &number in &numbers {
            // SAFETY: only changes a flag of a file that is open.
            if unsafe { libc::fcntl(number, libc::F_SETFD, 0) } < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    };
    // SAFETY: between the fork and the start, it only calls fcntl and reads memory.
    unsafe { command.pre_exec(share) };
}

/// What was saved, and each of its files.
type Saved = (SavedFile, Vec<SavedFile>);

/// Gives the results their final name in one step, so they are complete or not there.
fn publish(env: &dyn Env, shared: &Shared, folder: &Path, target: &Target) -> Result<Option<Saved>, String> {
    let entries = entries(folder);
    let (from, name) = match entries.as_slice() {
        [] => return Ok(None),
        [only] if !target.always_folder => (only.clone(), only.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        _ => (folder.to_owned(), names::clean(&target.name)),
    };
    let Some(parent) = &target.folder else {
        return publish_in_downloads(env, shared, &from, &name).map(Some);
    };
    let path = disk::place(&from, parent, &name).map_err(|error| super::unwritable(&error).message)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let saved = SavedFile { name, path: Some(path.clone()), uri: None };
    if !path.is_dir() {
        return Ok(Some((saved.clone(), vec![saved])));
    }
    let mut files = Vec::new();
    // They are already saved, so not being able to list them is no failure.
    let _ = walk(&path, "", &mut files);
    files.sort_by(|a, b| names::natural_order(&a.0.to_string_lossy(), &b.0.to_string_lossy()));
    files.truncate(MAX_FILES);
    let file = |(path, _): (PathBuf, String)| SavedFile { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path: Some(path), uri: None };
    Ok(Some((saved, files.into_iter().map(file).collect())))
}

/// Files of a folder and of the ones inside, with their folder from the first one.
fn walk(folder: &Path, inside: &str, files: &mut Vec<(PathBuf, String)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            walk(&entry.path(), &format!("{inside}/{}", entry.file_name().to_string_lossy()), files)?;
        } else {
            files.push((entry.path(), inside.to_owned()));
        }
    }
    Ok(())
}

/// The system copies each file to its library. If one fails, the others go too.
fn publish_in_downloads(env: &dyn Env, shared: &Shared, from: &Path, name: &str) -> Result<Saved, String> {
    let mut files = Vec::new();
    let mut name = name.to_owned();
    if from.is_dir() {
        name = env.free_folder(&name);
        walk(from, &name, &mut files).map_err(|error| super::unwritable(&error).message)?;
        files.sort();
    } else {
        files.push((from.to_owned(), String::new()));
    }
    let mut published = Vec::new();
    for (at, (file, folder)) in files.iter().enumerate() {
        *lock(&shared.state) = State::Running(at as f32 / files.len() as f32, "Guardando en Descargas".into());
        let own = file.file_name().unwrap_or_default().to_string_lossy();
        let result = if shared.is_cancelled() { Err("Cancelado".into()) } else { env.publish(file, &own, folder) };
        match result {
            Ok(file) => published.push(file),
            Err(error) => {
                published.iter().for_each(|file| env.unpublish(file));
                return Err(error);
            }
        }
        // Frees the space of the copy as soon as possible.
        let _ = std::fs::remove_file(file);
    }
    let mut files: Vec<SavedFile> = published.into_iter().map(SavedFile::from).collect();
    files.truncate(MAX_FILES);
    let saved = if from.is_dir() { SavedFile { name, ..SavedFile::default() } } else { files[0].clone() };
    Ok((saved, files))
}

#[cfg(test)]
pub mod tests {
    use super::super::disk::tests::{Scratch, list};
    use super::*;
    use crate::env::NoEnv;
    #[cfg(unix)]
    use crate::env::Published;

    pub fn wait(work: Work) -> Result<Outcome, String> {
        let mut work = Some(work);
        loop {
            match Work::take_result(&mut work) {
                Some(result) => return result,
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    pub fn source(path: &Path) -> Source {
        Source::new(&Picked { name: path.file_name().unwrap().to_string_lossy().into(), mime: String::new(), source: PickedSource::Path(path.into()) }).unwrap()
    }

    fn create(env: Arc<dyn Env>, scratch: &Scratch, sources: Vec<Source>) -> Work {
        let task = Task::Archive(super::super::archive::Task::Create { format: super::super::archive::Format::Zip, name: "paquete.zip".into() });
        Work::start(&env, task, sources, Some(Target { folder: Some(scratch.0.clone()), name: "x".into(), always_folder: false }))
    }

    #[test]
    fn leaves_only_finished_results_and_never_replaces() {
        let scratch = Scratch::new();
        let file = scratch.file("a.txt", "hola");
        scratch.file("paquete.zip", "del usuario");
        let outcome = wait(create(Arc::new(NoEnv), &scratch, vec![source(&file)])).unwrap();
        assert_eq!(outcome.saved.unwrap().name, "paquete (1).zip");
        assert_eq!(std::fs::read(scratch.0.join("paquete.zip")).unwrap(), b"del usuario");
        // A missing file is an error, and nothing remains.
        let gone = scratch.0.join("no.txt");
        let outcome = wait(create(Arc::new(NoEnv), &scratch, vec![Source { name: "no.txt".into(), size: None, place: Origin::Path(gone) }])).unwrap();
        assert!(outcome.items[0].is_err() && outcome.saved.is_none());
        assert_eq!(list(&scratch.0), ["a.txt", "paquete (1).zip", "paquete.zip"]);
    }

    #[test]
    fn cancelling_deletes_what_was_written() {
        let scratch = Scratch::new();
        let big = scratch.file("a.bin", vec![7; 80_000_000]);
        let work = create(Arc::new(NoEnv), &scratch, vec![source(&big); 1]);
        while !list(&scratch.0).iter().any(|name| name.ends_with("paquete.zip")) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let shared = work.0.clone();
        drop(work);
        while !matches!(*lock(&shared.state), State::Finished(_)) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(list(&scratch.0), ["a.bin"]);
    }

    #[test]
    fn tells_a_folder_that_cannot_be_written() {
        let env: Arc<dyn Env> = Arc::new(NoEnv);
        let task = Task::Archive(super::super::archive::Task::List);
        let target = Target { folder: Some("/no/existe".into()), name: "x".into(), always_folder: false };
        let error = wait(Work::start(&env, task, Vec::new(), Some(target))).unwrap_err();
        assert!(error.starts_with("No se puede escribir en la carpeta «/no/existe»"), "{error}");
    }

    /// Reads through an open file, as on Android, whose worker cannot open its path.
    #[cfg(unix)]
    #[test]
    fn reads_the_files_of_other_applications() {
        struct Phone(PathBuf);
        impl Env for Phone {
            fn setting(&self, _: &str) -> Option<String> {
                None
            }
            fn set_setting(&self, _: &str, _: &str) {}
            fn cache_folder(&self) -> Option<PathBuf> {
                Some(self.0.join("cache"))
            }
            fn open_uri(&self, uri: &str) -> std::io::Result<File> {
                File::open(self.0.join(uri))
            }
            fn publish(&self, from: &Path, name: &str, folder: &str) -> Result<Published, String> {
                if name == "falla.txt" {
                    return Err("lleno".into());
                }
                let folder = self.0.join("Download").join(folder);
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::copy(from, folder.join(name)).unwrap();
                Ok(Published { name: name.into(), uri: folder.join(name).to_string_lossy().into() })
            }
            fn unpublish(&self, file: &Published) {
                std::fs::remove_file(&file.uri).unwrap();
            }
        }
        let scratch = Scratch::new();
        scratch.file("uno", "contenido");
        let env: Arc<dyn Env> = Arc::new(Phone(scratch.0.clone()));
        let task = Task::Archive(super::super::archive::Task::Create { format: super::super::archive::Format::Zip, name: "p.zip".into() });
        let own = Source { name: "nombre.txt".into(), size: None, place: Origin::Uri("uno".into()) };
        let outcome = wait(Work::start(&env, task, vec![own], Some(Target { folder: None, name: "x".into(), always_folder: false }))).unwrap();
        let saved = outcome.saved.unwrap();
        assert_eq!((saved.name.as_str(), saved.uri.is_some(), saved.path), ("p.zip", true, None));
        assert_eq!(list(&scratch.0), ["Download/", "Download/p.zip", "cache/", "cache/files/", "uno"]);

        // Several files go to a folder, or none if one fails.
        for (names, left) in [(["a.txt", "b.txt"], 2), (["a.txt", "falla.txt"], 0)] {
            let sources = names.map(|name| Source { name: name.into(), size: None, place: Origin::Uri("uno".into()) }).to_vec();
            let zip = Target { folder: Some(scratch.0.clone()), name: "x".into(), always_folder: false };
            let task = Task::Archive(super::super::archive::Task::Create { format: super::super::archive::Format::Zip, name: "varios.zip".into() });
            let made = wait(Work::start(&env, task, sources, Some(zip))).unwrap().saved.unwrap().path.unwrap();
            let target = Target { folder: None, name: "todo".into(), always_folder: true };
            let result = wait(Work::start(&env, Task::Archive(super::super::archive::Task::Extract(None)), vec![source(&made)], Some(target)));
            assert_eq!(result.is_ok(), left > 0, "{result:?}");
            assert_eq!(result.map_or(0, |outcome| outcome.files.iter().filter(|file| file.uri.is_some()).count()), left);
            assert_eq!(std::fs::read_dir(scratch.0.join("Download/todo")).unwrap().count(), left);
            let _ = std::fs::remove_dir_all(scratch.0.join("Download/todo"));
        }
    }
}
