//! What sounds in the computer, from English to Spanish. Another program does the work (`listener/` in the
//! repository): here it is downloaded, started and read.

pub mod parts;

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use serde_json::Value;

use crate::component;
use crate::error::{Error, Result};
use crate::files::disk;
use crate::net::{Task, lock};

/// Phrases that are kept: more than a day of talking.
const MAX_LINES: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub time: String,
    pub es: String,
    pub en: String,
}

#[derive(Debug, Default)]
pub struct Listening {
    /// It is already listening, and with this: the name of a graphics card, or "" for the processor.
    pub with: Option<String>,
    pub partial: String,
    pub lines: VecDeque<Line>,
    /// Why there is no sound now.
    pub lost: Option<String>,
    pub error: Option<String>,
}

pub struct Settings {
    pub program: PathBuf,
    pub speech: PathBuf,
    pub voice: PathBuf,
    pub translator: PathBuf,
    pub cpu: bool,
}

/// The graphics card that the program would use.
pub fn card(program: &Path) -> Result<Option<String>> {
    let mut command = Command::new(program);
    command.arg("--probe").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let output = component::start(&mut command).and_then(|child| child.wait_with_output()).map_err(|error| cannot_start(&error))?;
    let answer: Value = serde_json::from_slice(&output.stdout).map_err(|_| Error::new(explain(&String::from_utf8_lossy(&output.stderr))))?;
    Ok(answer["gpu"].as_str().map(str::to_owned))
}

/// Listens until it is dropped.
pub fn listen(settings: Settings, lines: VecDeque<Line>) -> Task<Listening> {
    let state = Listening { lines, ..Listening::default() };
    Task::start("listener", state, move |handle| {
        let mut command = Command::new(&settings.program);
        command.arg("--speech").arg(&settings.speech).arg("--voice").arg(&settings.voice).arg("--translator").arg(&settings.translator);
        if settings.cpu {
            command.arg("--cpu");
        }
        // It ends when its input is closed, which also happens if this program is killed.
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = match component::start(&mut command) {
            Ok(child) => child,
            Err(error) => return handle.update(|state| state.error = Some(cannot_start(&error).message)),
        };
        let (output, mut errors) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
        let said = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = (&mut errors).take(64 * 1024).read_to_end(&mut text);
            let _ = std::io::copy(&mut errors, &mut std::io::sink());
            String::from_utf8_lossy(&text).into_owned()
        });
        let child = Arc::new(std::sync::Mutex::new(child));
        let killer = child.clone();
        handle.stop().on_set(move || drop(lock(&killer).kill()));
        for line in BufReader::new(output).lines().map_while(std::io::Result::ok) {
            if let Ok(message) = serde_json::from_str(&line) {
                handle.update(|state| state.take(&message, &now()));
            }
        }
        // Its output is closed, so it has ended or is about to.
        let _ = lock(&child).wait();
        let said = said.join().unwrap_or_default();
        handle.update(|state| {
            state.partial.clear();
            if !handle.stop().is_set() && state.error.is_none() {
                state.error = Some(explain(&said));
            }
        });
    })
}

impl Listening {
    fn take(&mut self, message: &Value, time: &str) {
        let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
        if let Some(ready) = message.get("ready") {
            self.with = Some(text(&ready["gpu"]));
        } else if let Some(partial) = message.get("partial") {
            self.lost = None;
            self.partial = text(partial);
        } else if let Some(line) = message.get("final") {
            self.lost = None;
            self.partial.clear();
            let (es, en) = (text(&line["es"]), text(&line["en"]));
            if !es.is_empty() {
                self.lines.push_back(Line { time: time.into(), es, en });
                if self.lines.len() > MAX_LINES {
                    self.lines.pop_front();
                }
            }
        } else if let Some(reason) = message.get("lost") {
            self.lost = Some(text(reason));
        } else if let Some(reason) = message.get("error") {
            self.error = Some(format!("El traductor falló: {}", text(reason)));
        }
    }
}

fn now() -> String {
    jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string()
}

fn cannot_start(error: &std::io::Error) -> Error {
    Error::new(format!("No se pudo iniciar el traductor: {}. Elimínalo y vuelve a descargarlo.", disk::explain(error)))
}

/// Why it ended, by what it wrote for programmers.
fn explain(said: &str) -> String {
    if !said.trim().is_empty() {
        eprintln!("tools-listener: {}", said.trim());
    }
    if said.contains("GLIBC") {
        "Este sistema es demasiado antiguo para el traductor: necesita glibc 2.38, como Ubuntu 24.04 o Debian 13.".into()
    } else if said.contains("memory") || said.contains("bad_alloc") {
        "El traductor se quedó sin memoria. Cierra otros programas, o usa solo el procesador.".into()
    } else {
        "El traductor se cerró de forma inesperada. Este equipo puede no ser compatible.".into()
    }
}

/// The history as a text file, in the order in which it was said.
pub fn to_text<'a>(lines: impl IntoIterator<Item = &'a Line>, with_english: bool) -> String {
    let mut text = String::new();
    for line in lines {
        text += &format!("[{}] {}\n", line.time, line.es);
        if with_english {
            text += &format!("           {}\n\n", line.en);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn follows_what_is_said() {
        let mut state = Listening::default();
        state.take(&json!({ "ready": { "gpu": null } }), "");
        assert_eq!(state.with.as_deref(), Some(""));
        state.take(&json!({ "partial": "Hola a" }), "");
        assert_eq!(state.partial, "Hola a");
        state.take(&json!({ "final": { "es": " Hola a todos. ", "en": "Hello all.", "ms": 5 } }), "10:00:01");
        // A noise leaves nothing.
        state.take(&json!({ "partial": "mmm" }), "");
        state.take(&json!({ "final": { "es": "", "en": "", "ms": 5 } }), "10:00:02");
        assert_eq!((state.partial.as_str(), state.lines.len()), ("", 1));
        state.take(&json!({ "lost": "sin sonido" }), "");
        assert_eq!(state.lost.as_deref(), Some("sin sonido"));
        state.take(&json!({ "partial": "Y" }), "");
        assert!(state.lost.is_none());
        state.take(&json!({ "algo nuevo": 1 }), "");
        state.take(&json!([1]), "");
        for at in 0..MAX_LINES {
            state.take(&json!({ "final": { "es": at.to_string(), "en": "" } }), "");
        }
        assert_eq!((state.lines.len(), state.lines[0].es.as_str()), (MAX_LINES, "0"));
    }

    #[test]
    fn writes_the_history() {
        let line = |time: &str, es: &str, en: &str| Line { time: time.into(), es: es.into(), en: en.into() };
        let lines = [line("10:00:01", "Hola.", "Hello."), line("10:00:05", "Adiós.", "Bye.")];
        assert_eq!(to_text(&lines, false), "[10:00:01] Hola.\n[10:00:05] Adiós.\n");
        assert_eq!(to_text(&lines[..1], true), "[10:00:01] Hola.\n           Hello.\n\n");
    }

    #[test]
    fn explains_why_it_ended() {
        assert!(explain("version `GLIBC_2.39' not found").contains("antiguo"));
        assert!(explain("std::bad_alloc").contains("memoria"));
        assert!(explain("").contains("inesperada"));
    }
}
