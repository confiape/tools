//! Listens to what sounds in the computer, in English, and writes it in Spanish. Everything stays here: it does
//! not know how to use the network. `core/src/listen/` starts it and reads what it writes.
//!
//! Each line of its output is a JSON object with one of these: `gpu` (only with --probe), `ready`, `partial`,
//! `final`, `lost`, `error`. It ends when its input is closed, so it never lives more than who started it.

mod audio;
mod engine;
mod segment;
mod vulkan;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

const HELP: &str = "\
Usage: tools-listener --probe
       tools-listener --speech FILE --voice FILE --translator FOLDER [--cpu] [--device NAME] [--file AUDIO]
  --probe    tells the graphics card that it would use, or null
  --speech   model of whisper.cpp
  --voice    model of Silero for whisper.cpp, which finds where someone speaks
  --translator  Opus-MT for CTranslate2
  --cpu      does not use the graphics card
  --device   another source of sound of PulseAudio, or the identifier of an output of Windows
  --file     raw sound instead of the one of the computer: 16 kHz, mono, 16 bits. For tests";

#[derive(Default)]
pub struct Options {
    speech: PathBuf,
    voice: PathBuf,
    translator: PathBuf,
    cpu: bool,
    device: Option<String>,
    file: Option<PathBuf>,
}

pub enum Event {
    Ready { gpu: Option<String> },
    Partial { es: String },
    Final { es: String, en: String, delay: Duration },
    /// The sound cannot be captured now. It goes on trying.
    Lost(String),
    Error(String),
}

pub fn emit(event: Event) {
    write(match event {
        Event::Ready { gpu } => json!({ "ready": { "gpu": gpu } }),
        Event::Partial { es } => json!({ "partial": es }),
        Event::Final { es, en, delay } => json!({ "final": { "es": es, "en": en, "ms": delay.as_millis() as u64 } }),
        Event::Lost(reason) => json!({ "lost": reason }),
        Event::Error(reason) => json!({ "error": reason }),
    });
}

fn write(line: serde_json::Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        leave(0);
    }
}

/// Without waiting for the threads, which can be in the middle of a phrase.
fn leave(code: i32) -> ! {
    #[cfg(unix)]
    // SAFETY: it only ends the process.
    unsafe {
        libc::_exit(code)
    }
    #[cfg(windows)]
    // SAFETY: it only ends the process.
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), code as u32);
        unreachable!()
    }
}

fn parse() -> Option<Options> {
    let mut options = Options::default();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str()? {
            "--speech" => options.speech = arguments.next()?.into(),
            "--voice" => options.voice = arguments.next()?.into(),
            "--translator" => options.translator = arguments.next()?.into(),
            "--cpu" => options.cpu = true,
            "--device" => options.device = Some(arguments.next()?.into_string().ok()?),
            "--file" => options.file = Some(arguments.next()?.into()),
            _ => return None,
        }
    }
    let has_models = [&options.speech, &options.voice, &options.translator].iter().all(|path| !path.as_os_str().is_empty());
    has_models.then_some(options)
}

fn main() {
    // With many threads, glibc keeps a lot of free memory for each one.
    #[cfg(target_env = "gnu")]
    // SAFETY: there are no other threads yet.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2)
    };
    // If it fails, the system does not write its memory to the disk: it can have what someone said, and it takes long.
    #[cfg(target_os = "linux")]
    // SAFETY: it only changes a setting of this process.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0)
    };
    #[cfg(windows)]
    // SAFETY: they only change settings of this process.
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
        unsafe extern "C" {
            fn _set_abort_behavior(flags: u32, mask: u32) -> u32;
        }
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        // Neither the message nor the report of an abort of C++.
        _set_abort_behavior(0, 0b11);
    }
    // They go nowhere: without this, whisper.cpp writes a lot.
    whisper_rs::install_logging_hooks();
    if std::env::args().skip(1).eq(["--probe"]) {
        write(json!({ "gpu": vulkan::dedicated_gpu().map(|gpu| gpu.name) }));
        leave(0);
    }
    let Some(options) = parse() else {
        eprintln!("{HELP}");
        std::process::exit(2);
    };
    std::thread::spawn(|| {
        let mut input = std::io::stdin().lock();
        while input.read(&mut [0; 64]).is_ok_and(|count| count > 0) {}
        leave(0);
    });
    let result = engine::run(options);
    if let Err(error) = &result {
        emit(Event::Error(format!("{error:#}")));
    }
    leave(result.is_err() as i32);
}
