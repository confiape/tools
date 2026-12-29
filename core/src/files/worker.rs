//! The second process: gets a request in its input and answers with messages,
//! one JSON in each line.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use super::{Input, Job, Message, NativePath, Task, archive, disk, media, ocr, office, pdf, picture, sheet};

/// Argument that starts the program as a worker.
pub const ARGUMENT: &str = "--worker";

/// Memory for one task. Beyond it the process ends, and the window tells so.
const MEMORY: u64 = if cfg!(target_os = "android") { 1 << 30 } else { 3 << 30 };
/// Parsers are recursive. Only the part that is used takes memory.
pub const STACK: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub task: Task,
    pub inputs: Vec<Input>,
    /// Files that an earlier process ended with.
    pub skip: Vec<usize>,
    pub folder: Option<NativePath>,
}

/// Runs the task of a request, and tells its results.
pub fn perform(task: &Task, job: &Job, skip: &[usize]) {
    if !task.is_for_each() {
        return job.step(0, || match task {
            Task::Pdf(task) => pdf::run(task, job),
            Task::Archive(task) => archive::run(task, job),
            _ => unreachable!("it is for each file"),
        });
    }
    for (at, input) in job.inputs.iter().enumerate().filter(|(at, _)| !skip.contains(at)) {
        job.step(at, || match task {
            Task::Pdf(task) => pdf::run_each(task, input, job),
            Task::Sheet(task) => sheet::run(task, input, job),
            Task::Office(task) => office::run(task, input, job).map(super::Found::Made),
            Task::Picture(task) => picture::run(task, input, job),
            Task::Media(task) => media::run(task, input, job),
            Task::Text => ocr::run(input, job).map(super::Found::Text),
            #[cfg(debug_assertions)]
            Task::Fail(fail) => fail.run(input),
            Task::Archive(_) => unreachable!("it is for all of them"),
        });
    }
}

/// Runs the process until the end of its only request.
pub fn main() -> ! {
    limit_memory();
    let mut line = String::new();
    let mut input = std::io::stdin().lock();
    let request = input.read_line(&mut line).ok().and_then(|_| serde_json::from_str::<Request>(&line).ok());
    drop(input);
    let Some(request) = request else { std::process::exit(2) };
    drop(line);
    let folder = request.folder.as_ref().map(NativePath::get);
    watch(folder.clone());
    let work = move || {
        let send = |message| {
            let mut line = serde_json::to_vec(&message).expect("messages are valid JSON");
            line.push(b'\n');
            let mut output = std::io::stdout().lock();
            // Nobody listens: the window is gone.
            if output.write_all(&line).and_then(|()| output.flush()).is_err() {
                std::process::exit(3);
            }
        };
        let folder = folder.unwrap_or_default();
        perform(&request.task, &Job::new(&request.inputs, &folder, &send, &AtomicBool::new(false)), &request.skip);
        send(Message::End);
    };
    let done = std::thread::Builder::new().stack_size(STACK).spawn(work).map(std::thread::JoinHandle::join);
    std::process::exit(if matches!(done, Ok(Ok(()))) { 0 } else { 4 })
}

/// The input stays open while the window lives. If it ends without stopping
/// this process, nothing is left behind.
fn watch(folder: Option<PathBuf>) {
    std::thread::spawn(move || {
        let mut rest = String::new();
        while std::io::stdin().read_line(&mut rest).is_ok_and(|count| count > 0) {
            rest.clear();
        }
        if let Some(folder) = folder {
            disk::remove(&folder);
        }
        std::process::exit(5);
    });
}

#[cfg(unix)]
fn limit_memory() {
    let limit = libc::rlimit { rlim_cur: MEMORY as _, rlim_max: MEMORY as _ };
    // SAFETY: the structure lives during the call. Files that are only mapped do not count.
    unsafe { libc::setrlimit(libc::RLIMIT_DATA, &limit) };
}

#[cfg(windows)]
fn limit_memory() {
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: the structure lives during the calls. The job lasts as long as the process,
    // and those that it started end with it.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        limits.ProcessMemoryLimit = MEMORY as usize;
        let size = std::mem::size_of_val(&limits) as u32;
        if !job.is_null() && SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) != 0 {
            AssignProcessToJobObject(job, GetCurrentProcess());
        }
    }
}

/// Ways to fail, to test that the window survives them.
#[cfg(debug_assertions)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fail {
    Panic,
    Memory,
    Stack,
    Hang,
}

#[cfg(debug_assertions)]
impl Fail {
    /// Only with the files named "bad".
    fn run(self, input: &Input) -> crate::Result<super::Found> {
        #[allow(unconditional_recursion)]
        fn dive(depth: u64) -> u64 {
            std::hint::black_box([depth; 64])[7] + dive(depth + 1)
        }
        if input.name == "bad" {
            match self {
                Self::Panic => std::process::abort(),
                Self::Memory => {
                    let mut blocks = Vec::new();
                    loop {
                        blocks.push(vec![1_u8; 1 << 26]);
                    }
                }
                Self::Stack => {
                    dive(0);
                }
                Self::Hang => loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                },
            }
        }
        Ok(super::Found::Made(super::Made { name: input.name.clone(), ..Default::default() }))
    }
}
