//! One download from start to end: a single job at a time, cancelling, the
//! temporary folder and the final move to Downloads.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use url::Url;

use super::names::{file_name, is_media_extension};
use super::{ErrorCode, Format, List, MediaError, MediaInfo, Progress, Stage};

/// What talks to the sites. Both calls block, and should return soon after the
/// job is cancelled; the error they return then does not matter.
pub trait Backend: Send + Sync {
    fn info(&self, url: &Url, job: &Job) -> Result<MediaInfo, MediaError>;

    /// What a playlist or a channel has.
    fn list(&self, url: &Url, job: &Job) -> Result<List, MediaError>;

    /// Downloads one video into `folder`, which is empty and is deleted afterwards.
    fn download(&self, url: &Url, format: Format, folder: &Path, job: &Job, progress: &dyn Fn(Progress)) -> Result<Downloaded, MediaError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// The finished file, inside the folder that was given.
    pub file: PathBuf,
    pub title: String,
}

/// Makes an MP3 of a file, in the same folder.
pub type Convert<'a> = dyn Fn(&Path, &Job) -> Result<PathBuf, MediaError> + 'a;

/// Puts a finished file in the user's Downloads, under a free name.
pub trait Saver {
    type Saved;
    fn save(&self, file: &Path, name: &str) -> Result<Self::Saved, MediaError>;
}

/// The running operation, as seen by the backend. Clones share the same state.
#[derive(Clone, Default)]
pub struct Job(Arc<AtomicBool>);

impl Job {
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> Result<(), MediaError> {
        if self.is_cancelled() {
            Err(MediaError::new(ErrorCode::Cancelled))
        } else {
            Ok(())
        }
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Allows one job at a time.
#[derive(Default)]
pub struct Jobs(Mutex<Option<Job>>);

impl Jobs {
    pub fn run<T>(&self, work: impl FnOnce(&Job) -> Result<T, MediaError>) -> Result<T, MediaError> {
        let job = Job::default();
        {
            let mut current = self.0.lock().unwrap();
            if current.is_some() {
                return Err(MediaError::new(ErrorCode::Busy));
            }
            *current = Some(job.clone());
        }
        struct Clear<'a>(&'a Jobs);
        impl Drop for Clear<'_> {
            fn drop(&mut self) {
                *self.0 .0.lock().unwrap() = None;
            }
        }
        let _clear = Clear(self);
        let result = work(&job);
        // A backend that was stopped fails in its own way.
        if result.is_err() {
            job.check()?;
        }
        result
    }

    pub fn cancel(&self) {
        if let Some(job) = &*self.0.lock().unwrap() {
            job.cancel();
        }
    }

    /// Cancels and waits for the clean-up, for when the app closes.
    pub fn shut_down(&self, timeout: Duration) {
        self.cancel();
        let start = Instant::now();
        while self.0.lock().unwrap().is_some() && start.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

const LOCK: &str = ".lock";

/// A temporary folder, deleted when dropped. It stays locked meanwhile, so
/// another window of the app can tell it from one left by a crash.
pub struct WorkDir {
    path: PathBuf,
    lock: Option<File>,
}

impl WorkDir {
    pub fn new(root: &Path) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = root.join(name);
        // Left by an earlier process with the same number.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path)?;
        let mut dir = WorkDir { path, lock: None };
        let lock = File::create(dir.path.join(LOCK))?;
        let _ = lock.try_lock();
        dir.lock = Some(lock);
        Ok(dir)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        // Windows does not delete open files, and frees those of a stopped
        // process slightly late.
        self.lock = None;
        for _ in 0..20 {
            match fs::remove_dir_all(&self.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(50)),
                _ => return,
            }
        }
    }
}

/// Deletes the temporary folders that a crash left behind.
pub fn clean_stale(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for path in entries.flatten().map(|entry| entry.path()) {
        let in_use = match File::open(path.join(LOCK)) {
            Ok(lock) => matches!(lock.try_lock(), Err(TryLockError::WouldBlock)),
            // Without its lock yet: another window may be creating it right now.
            Err(_) => fs::metadata(&path)
                .and_then(|data| data.modified())
                .is_ok_and(|time| time.elapsed().is_ok_and(|age| age < Duration::from_secs(60))),
        };
        if !in_use {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// Downloads into a folder under `temp` and hands the finished file to `saver`.
/// On failure or cancelling, nothing is left behind.
#[allow(clippy::too_many_arguments)]
pub fn download<S: Saver>(
    backend: &dyn Backend,
    saver: &S,
    convert: &Convert,
    temp: &Path,
    url: &Url,
    format: Format,
    job: &Job,
    progress: &dyn Fn(Progress),
) -> Result<S::Saved, MediaError> {
    progress(Progress::stage(Stage::Preparing));
    let work = WorkDir::new(temp).map_err(|error| MediaError::from_io(&error))?;
    let mut done = backend.download(url, format, work.path(), job, progress)?;
    job.check()?;
    // Some sites already give an MP3.
    if format == Format::Mp3 && done.file.extension().is_none_or(|extension| extension != "mp3") {
        progress(Progress::stage(Stage::Converting));
        done.file = convert(&done.file, job)?;
        job.check()?;
    }

    let extension = done.file.extension().and_then(|extension| extension.to_str()).unwrap_or("");
    if !done.file.starts_with(work.path()) || !is_media_extension(extension) {
        return Err(MediaError::with_detail(ErrorCode::NoMedia, format!("Unexpected file type: \"{extension}\"")));
    }
    progress(Progress::stage(Stage::Saving));
    saver.save(&done.file, &file_name(&done.title, extension))
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{parse_url, save_into, Quality};
    use super::*;
    use std::sync::mpsc;

    /// A new empty folder for one test.
    pub fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("tools-core-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    struct Folder(PathBuf);
    impl Saver for Folder {
        type Saved = PathBuf;
        fn save(&self, file: &Path, name: &str) -> Result<PathBuf, MediaError> {
            save_into(&self.0, file, name).map_err(|error| MediaError::from_io(&error))
        }
    }

    /// Writes a file with this name, then does what the test asks.
    struct Fake<F>(&'static str, F);
    impl<F: Fn(&Job) -> Result<(), MediaError> + Send + Sync> Backend for Fake<F> {
        fn info(&self, _: &Url, _: &Job) -> Result<MediaInfo, MediaError> {
            unimplemented!()
        }
        fn list(&self, _: &Url, _: &Job) -> Result<List, MediaError> {
            unimplemented!()
        }
        fn download(&self, _: &Url, _: Format, folder: &Path, job: &Job, progress: &dyn Fn(Progress)) -> Result<Downloaded, MediaError> {
            let file = folder.join(self.0);
            fs::write(&file, "data").unwrap();
            progress(Progress { downloaded: Some(4), ..Progress::stage(Stage::Media) });
            (self.1)(job)?;
            Ok(Downloaded { file, title: "Mi: video".into() })
        }
    }

    fn run(root: &Path, backend: &dyn Backend, jobs: &Jobs) -> Result<PathBuf, MediaError> {
        let url = parse_url("https://example.com/v").unwrap();
        let format = Format::Video { quality: Quality::Best };
        jobs.run(|job| download(backend, &Folder(root.join("Descargas")), &|_, _| unreachable!(), &root.join("tmp"), &url, format, job, &|_| {}))
    }

    fn files(path: PathBuf) -> usize {
        fs::read_dir(path).map_or(0, |entries| entries.count())
    }

    #[test]
    fn saves_the_file_and_deletes_the_temporary_folder() {
        let root = scratch("done");
        let saved = run(&root, &Fake("media.mp4", |_: &Job| Ok(())), &Jobs::default()).unwrap();
        assert_eq!(saved, root.join("Descargas").join("Mi- video.mp4"));
        assert_eq!(files(root.join("tmp")), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn converts_to_mp3_only_what_is_not_one() {
        let root = scratch("mp3");
        let url = parse_url("https://example.com/v").unwrap();
        let converted = std::cell::Cell::new(0);
        let convert = |file: &Path, _: &Job| {
            converted.set(converted.get() + 1);
            let done = file.with_extension("mp3");
            fs::write(&done, "converted").unwrap();
            Ok(done)
        };
        for (name, times) in [("media.mp3", 0), ("media.m4a", 1)] {
            let backend = Fake(name, |_: &Job| Ok(()));
            let saved = Jobs::default().run(|job| download(&backend, &Folder(root.join(name)), &convert, &root.join("tmp"), &url, Format::Mp3, job, &|_| {})).unwrap();
            assert_eq!((saved.extension().unwrap().to_str(), converted.get()), (Some("mp3"), times));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failure_leaves_no_files() {
        let root = scratch("failed");
        let jobs = Jobs::default();
        let failed = run(&root, &Fake("media.mp4", |_: &Job| Err(MediaError::new(ErrorCode::Network))), &jobs);
        assert_eq!(failed.unwrap_err().code, ErrorCode::Network);
        let program = run(&root, &Fake("media.exe", |_: &Job| Ok(())), &jobs);
        assert_eq!(program.unwrap_err().code, ErrorCode::NoMedia);
        assert_eq!(files(root.join("tmp")) + files(root.join("Descargas")), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelling_stops_the_backend_and_leaves_no_files() {
        let root = scratch("cancelled");
        let jobs = Arc::new(Jobs::default());
        let (started, wait_start) = mpsc::channel();
        let started = Mutex::new(started);
        let backend = Fake("media.mp4", move |job: &Job| {
            started.lock().unwrap().send(()).unwrap();
            while !job.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(MediaError::with_detail(ErrorCode::Other, "killed"))
        });
        let worker = std::thread::spawn({
            let (root, jobs) = (root.clone(), jobs.clone());
            move || run(&root, &backend, &jobs)
        });
        wait_start.recv().unwrap();
        assert_eq!(jobs.run(|_| Ok(())).unwrap_err().code, ErrorCode::Busy);
        jobs.shut_down(Duration::from_secs(5));
        assert_eq!(worker.join().unwrap().unwrap_err().code, ErrorCode::Cancelled);
        assert_eq!(files(root.join("tmp")) + files(root.join("Descargas")), 0);
        assert!(jobs.run(|_| Ok(())).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deletes_only_the_folders_nobody_uses() {
        let root = scratch("stale");
        let used = WorkDir::new(&root).unwrap();
        let stale = root.join("crashed");
        fs::create_dir(&stale).unwrap();
        fs::write(stale.join(LOCK), "").unwrap();
        fs::write(stale.join("media.part"), "x").unwrap();
        clean_stale(&root);
        assert!(used.path().exists());
        assert!(!stale.exists());
        drop(used);
        fs::remove_dir_all(root).unwrap();
    }
}
