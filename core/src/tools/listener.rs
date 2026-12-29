//! What sounds in the computer, from English to Spanish. The work lives in the state, so it ends when the tool is closed.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::Error;
use crate::listen::parts::{PARTS, Parts, Place};
use crate::listen::{self, Line, Listening, Settings};
use crate::net::Task;
use crate::tools::file_panel::{show_progress, size};
use crate::ui::{Cell, Content, Row, Tone, Ui};

const REFRESH: Duration = Duration::from_millis(200);
/// Phrases on the screen.
const SHOWN: usize = 200;
const CPU: &str = "listener.cpu";

/// What the download is doing, and how it ended.
#[derive(Default)]
struct Download {
    done: u64,
    total: u64,
    error: Option<String>,
}

/// Its name, if there is one, or why the program does not work here.
type Card = Result<Option<String>, String>;

struct State {
    parts: &'static Parts,
    download: Option<Task<Download>>,
    /// The graphics card of this computer, as the program tells it. The first time it can take a second.
    card: Option<Task<Option<Card>>>,
    listening: Option<Task<Listening>>,
    /// The history, while it does not listen.
    lines: VecDeque<Line>,
    error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        #[cfg(all(test, unix))]
        let parts = tests::PARTS_HERE.with(std::cell::Cell::get).unwrap_or(&PARTS);
        #[cfg(not(all(test, unix)))]
        let parts = &PARTS;
        Self { parts, download: None, card: None, listening: None, lines: VecDeque::new(), error: None }
    }
}

pub fn show(ui: &mut Ui) {
    let mut state: State = ui.state();
    match ui.env.cache_folder() {
        Some(cache) if cfg!(target_arch = "x86_64") => state.show(ui, &Place::new(&cache)),
        _ => ui.note("Esta herramienta solo está en Linux y Windows de 64 bits (x86-64)."),
    }
    ui.keep(state);
}

impl State {
    fn show(&mut self, ui: &mut Ui, place: &Place) {
        if ui.changed("cpu") {
            ui.env.set_setting(CPU, if ui.is_checked("cpu") { "1" } else { "" });
        }
        if let Some(download) = self.download.take_if(|download| download.is_done()) {
            self.error = download.look(|state| state.error.take());
        }
        if ui.clicked("cancel") {
            // Dropping it stops it. What came stays.
            self.download = None;
        }
        if ui.clicked("remove") && self.listening.is_none() && self.download.is_none() {
            self.error = place.remove().err().map(|error| error.message);
            self.card = None;
        }
        if ui.clicked("stop") {
            self.stop();
        }
        if ui.clicked("clear") {
            self.lines.clear();
            if let Some(task) = &self.listening {
                task.look(|state| state.lines.clear());
            }
        }

        let program = if self.download.is_none() { place.program(self.parts) } else { None };
        if let (Some(program), None) = (&program, &self.card) {
            let program = program.clone();
            self.card = Some(Task::start("listener-card", None, move |handle| {
                let card = listen::card(&program).map_err(|error| error.message);
                handle.update(|state| *state = Some(card));
            }));
        }
        let card = self.card.as_ref().filter(|_| program.is_some()).and_then(|task| task.look(|card| card.clone()));
        let is_looking = program.is_some() && card.is_none();
        let has_card = matches!(&card, Some(Ok(Some(_))));
        let cpu = if ui.has_value("cpu") { ui.is_checked("cpu") } else { ui.env.setting(CPU).is_some_and(|value| value == "1") };
        let with_card = has_card && !cpu;
        let missing = if program.is_some() { place.missing(self.parts, with_card) } else { Vec::new() };
        let is_ready = matches!(card, Some(Ok(_))) && missing.is_empty();

        if ui.clicked("download") && self.download.is_none() && !is_ready {
            self.start_download(place, cpu);
        }
        if ui.clicked("listen")
            && self.listening.is_none()
            && is_ready
            && let Some(program) = &program
        {
            self.listen(program.clone(), place, with_card);
        }

        if let Some(download) = &self.download {
            self.explain(ui, 0);
            let (done, total) = download.look(|state| (state.done, state.total));
            if done >= total {
                show_progress(ui, -1.0, "Preparando");
            } else {
                show_progress(ui, done as f32 / total as f32, "Descargando");
                ui.note(&format!("{} de {}", size(done), size(total)));
            }
            ui.flow(|ui| {
                ui.button("cancel", "Cancelar", "close");
            });
            ui.refresh_after(REFRESH);
        } else if is_looking {
            ui.progress("Comprobando este equipo…", -1.0);
            ui.refresh_after(REFRESH);
        } else if let Some(Err(error)) = card {
            ui.error(&Error::new(error), "");
        } else if !is_ready {
            // Without the program, nobody knows yet if there is a card.
            self.explain(ui, missing.iter().map(|part| part.size).sum());
            if has_card {
                ui.check("cpu", "Usar solo el procesador", cpu);
            }
            ui.flow(|ui| {
                ui.button("download", "Descargar el traductor", "save").main();
            });
        } else {
            self.show_controls(ui, has_card, cpu);
        }
        if let Some(error) = &self.error {
            ui.error(&Error::new(error.clone()), "");
        }
        self.show_history(ui);
        if program.is_some() && self.listening.is_none() && ui.details("component", "Espacio que ocupa") {
            ui.flow(|ui| {
                ui.note(&format!("El programa y los modelos ocupan {}. Si los eliminas, se pueden volver a descargar.", size(place.used())));
                ui.button("remove", "Eliminar", "close");
            });
        }
    }

    /// What it is, before any download. `missing` when it is known.
    fn explain(&self, ui: &mut Ui, missing: u64) {
        let Parts { engine, speech, voice, translator, .. } = self.parts;
        let common = voice.size + translator.iter().map(|part| part.size).sum::<u64>();
        ui.heading("Hace falta descargar el traductor");
        ui.note("Escucha lo que suena en este equipo en inglés y lo escribe en español. Todo se hace aquí: el sonido y los textos no salen de este equipo, y después de descargarlo funciona sin conexión.");
        if self.download.is_none() {
            ui.note(&if missing > 0 {
                format!("Faltan {}.", size(missing))
            } else {
                format!(
                    "Son unos {}, o {} si hay una tarjeta gráfica dedicada, que da menos errores y menos espera. Si se corta, sigue donde iba.",
                    size(engine.size + common + speech[1].size),
                    size(engine.size + common + speech[0].size)
                )
            });
        }
        ui.note("El programa es de github.com/confiape/tools. Los modelos vienen de huggingface.co: Whisper, de OpenAI, y Silero VAD (MIT), y OPUS-MT, de Helsinki-NLP (CC-BY 4.0), convertido por CristianRojaas.");
    }

    fn start_download(&mut self, place: &Place, cpu: bool) {
        self.error = None;
        let (parts, place) = (self.parts, place.clone());
        let state = Download { total: parts.engine.size, ..Download::default() };
        self.download = Some(Task::start("listener-download", state, move |handle| {
            let tell = |done, total| handle.update(|state| (state.done, state.total) = (done, total));
            let result = place.install(parts, handle.stop(), &tell).and_then(|program| {
                let with_card = !cpu && listen::card(&program)?.is_some();
                place.download(&place.missing(parts, with_card), handle.stop(), &tell)
            });
            handle.update(|state| state.error = result.err().map(|error| error.message));
        }));
    }

    fn listen(&mut self, program: PathBuf, place: &Place, with_card: bool) {
        self.error = None;
        let speech = place.path(&self.parts.speech[usize::from(!with_card)]);
        let settings = Settings { program, speech, voice: place.path(&self.parts.voice), translator: place.translator(), cpu: !with_card };
        self.listening = Some(listen::listen(settings, std::mem::take(&mut self.lines)));
    }

    fn stop(&mut self) {
        if let Some(task) = self.listening.take() {
            self.lines = task.look(|state| std::mem::take(&mut state.lines));
        }
    }

    fn show_controls(&mut self, ui: &mut Ui, has_card: bool, cpu: bool) {
        if let Some(task) = &self.listening
            && (task.is_done() || task.look(|state| state.error.is_some()))
        {
            self.error = task.look(|state| state.error.take());
            self.stop();
        }
        let Some(task) = &self.listening else {
            ui.flow(|ui| {
                ui.button("listen", "Escuchar", "").main();
                if has_card {
                    ui.check("cpu", "Usar solo el procesador", cpu);
                }
            });
            if !has_card || cpu {
                ui.note("Con el procesador, cada frase puede tardar varios segundos en salir.");
            }
            return;
        };
        let (with, partial, lost) = task.look(|state| (state.with.clone(), state.partial.clone(), state.lost.clone()));
        ui.flow(|ui| {
            ui.button("stop", "Detener", "close").main();
        });
        match with {
            None => ui.progress("Preparando los modelos…", -1.0),
            Some(with) => {
                let with = if with.is_empty() { "el procesador".into() } else { with };
                ui.status(&format!("Escuchando el sonido de este equipo, con {with}"));
                if let Some(reason) = lost {
                    ui.warnings(vec![format!("No llega el sonido: {reason}. Se sigue intentando.")]);
                }
                ui.output("Ahora", partial).lines(3);
            }
        }
        ui.refresh_after(REFRESH);
    }

    fn show_history(&self, ui: &mut Ui) {
        let look = |lines: &VecDeque<Line>, with_english: bool| {
            let row = |line: &Line| {
                let text = Cell::new(line.es.clone()).note(if with_english { line.en.clone() } else { String::new() });
                Row::from(vec![Cell::new(line.time.clone()).tone(Tone::Muted), text])
            };
            let rows: Vec<Row> = lines.iter().rev().take(SHOWN).map(row).collect();
            (rows, lines.len(), listen::to_text(lines, with_english))
        };
        let with_english = ui.is_checked("english");
        let (rows, count, text) = match &self.listening {
            Some(task) => task.look(|state| look(&state.lines, with_english)),
            None => look(&self.lines, with_english),
        };
        if count == 0 {
            return;
        }
        ui.heading("Historial");
        ui.flow(|ui| {
            ui.check("english", "Mostrar el inglés", false);
            ui.copy_button("copy", "Copiar todo", text.as_str());
            ui.save("Guardar", "traducción.txt", Content::Text(text.as_str().into()));
            ui.button("clear", "Limpiar", "close");
        });
        ui.note(&if count > SHOWN {
            format!("Lo más nuevo, arriba. Se ven las últimas {SHOWN} frases de {count}; al copiar y guardar van todas. Se pierde al salir de la herramienta.")
        } else {
            "Lo más nuevo, arriba. No se guarda solo: se pierde al salir de la herramienta.".into()
        });
        ui.table("history", &[], &[70.0, 1.0], rows);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::Cell as Slot;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::env::Env;
    use crate::files::disk::tests::{Scratch, list};
    use crate::listen::parts::tests::parts;
    use crate::tools::file_panel::tests::{screen, settle};
    use crate::ui::Driver;

    thread_local! {
        pub static PARTS_HERE: Slot<Option<&'static Parts>> = const { Slot::new(None) };
    }

    struct Computer(PathBuf, Mutex<String>);

    impl Env for Computer {
        fn setting(&self, _: &str) -> Option<String> {
            Some(self.1.lock().unwrap().clone())
        }

        fn set_setting(&self, _: &str, value: &str) {
            *self.1.lock().unwrap() = value.into();
        }

        fn cache_folder(&self) -> Option<PathBuf> {
            Some(self.0.join("cache"))
        }
    }

    fn open(scratch: &Scratch, parts: &'static Parts) -> Driver {
        PARTS_HERE.with(|here| here.set(Some(parts)));
        Driver::with(Arc::new(Computer(scratch.0.clone(), Mutex::default())), show)
    }

    /// A program that says it has a card, and that writes these lines when it listens.
    fn script(card: &str, lines: &str) -> String {
        format!("#!/bin/sh\nif [ \"$1\" = --probe ]; then echo '{{\"gpu\":{card}}}'; exit; fi\necho \"$@\" > \"${{0%/*}}/../../arguments\"\n{lines}\n")
    }

    fn until(tool: &mut Driver, condition: impl Fn(&Driver) -> bool) {
        for _ in 0..1000 {
            if condition(tool) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
            tool.send("", crate::ui::Event::Tick);
        }
        panic!("it does not come: {} {:?}", screen(tool), tool.error());
    }

    const TALK: &str = "echo '{\"ready\":{\"gpu\":null}}'\necho '{\"final\":{\"es\":\"Hola.\",\"en\":\"Hello.\",\"ms\":1}}'\necho '{\"partial\":\"Y ahora\"}'\nexec cat";

    #[test]
    fn asks_before_it_downloads_and_listens() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, parts(&script("null", TALK)));
        let text = screen(&tool);
        assert!(text.contains("huggingface.co") && text.contains("CC-BY 4.0") && tool.view.refresh.is_none(), "{text}");
        assert!(!scratch.0.join("cache").exists(), "nothing happens until the button");
        tool.click("download");
        settle(&mut tool);
        assert!(tool.error().is_none() && tool.view.find("cpu").is_none(), "{}", screen(&tool));
        assert!(!scratch.0.join("cache/listener/arguments").exists(), "nor does it listen by itself");
        assert!(scratch.0.join("cache/listener/small.bin").exists() && !scratch.0.join("cache/listener/large.bin").exists());

        tool.click("listen");
        until(&mut tool, |tool| screen(tool).contains("Y ahora"));
        let text = screen(&tool);
        assert!(text.contains("con el procesador") && text.contains("Hola.") && !text.contains("Hello."), "{text}");
        assert!(std::fs::read_to_string(scratch.0.join("cache/listener/arguments")).unwrap().trim().ends_with("--cpu"));
        tool.check("english", true);
        assert!(screen(&tool).contains("Hello.") && tool.view.find("copy").unwrap().text.contains("Hello."));
        // It stops, and what was said stays.
        tool.click("stop");
        assert!(tool.view.refresh.is_none() && tool.view.find("listen").is_some() && screen(&tool).contains("Hola."));
        // It goes on after what there was.
        tool.click("listen");
        until(&mut tool, |tool| tool.view.find("history").unwrap().rows.len() == 2);
        tool.click("clear");
        assert!(tool.view.find("history").is_none());
        tool.click("stop").check("component", true).click("remove");
        assert!(tool.view.find("download").is_some());
        assert_eq!(list(&scratch.0), ["cache/"]);
    }

    #[test]
    fn uses_the_card_unless_the_user_says_no() {
        let scratch = Scratch::new();
        let mut tool = open(&scratch, parts(&script("\"Tarjeta\"", "echo '{\"ready\":{\"gpu\":\"Tarjeta\"}}'\nexec cat")));
        tool.click("download");
        settle(&mut tool);
        assert!(scratch.0.join("cache/listener/large.bin").exists() && !scratch.0.join("cache/listener/small.bin").exists());
        tool.click("listen");
        until(&mut tool, |tool| screen(tool).contains("con Tarjeta"));
        assert!(!std::fs::read_to_string(scratch.0.join("cache/listener/arguments")).unwrap().contains("--cpu"));
        // The processor needs another model.
        tool.click("stop").check("cpu", true);
        assert!(tool.view.find("listen").is_none() && screen(&tool).contains("Faltan"), "{}", screen(&tool));
        tool.click("download");
        settle(&mut tool);
        assert!(tool.view.find("listen").is_some() && scratch.0.join("cache/listener/small.bin").exists());
    }

    #[test]
    fn a_failure_is_explained_and_keeps_the_history() {
        for (end, reason) in [
            ("echo '{\"error\":\"el modelo no se puede usar\"}'; exit 1", "el modelo no se puede usar"),
            ("exit 1", "inesperada"),
            ("echo \"version GLIBC_2.39 not found\" >&2; exit 1", "demasiado antiguo"),
        ] {
            let scratch = Scratch::new();
            let talk = TALK.replace("exec cat", end);
            let mut tool = open(&scratch, parts(&script("null", &talk)));
            tool.click("download");
            settle(&mut tool);
            tool.click("listen");
            settle(&mut tool);
            let error = tool.error().unwrap_or_default().to_owned();
            assert!(error.contains(reason), "{error}");
            assert!(tool.view.find("listen").is_some() && screen(&tool).contains("Hola."));
        }
    }

    #[test]
    fn the_program_ends_with_the_tool() {
        let scratch = Scratch::new();
        let talk = "echo $$ > \"${0%/*}/../../pid\"\necho '{\"ready\":{\"gpu\":null}}'\nexec sleep 60";
        let mut tool = open(&scratch, parts(&script("null", talk)));
        tool.click("download");
        settle(&mut tool);
        tool.click("listen");
        until(&mut tool, |tool| screen(tool).contains("Escuchando"));
        let pid = std::fs::read_to_string(scratch.0.join("cache/listener/pid")).unwrap();
        let process = PathBuf::from(format!("/proc/{}", pid.trim()));
        assert!(process.exists());
        drop(tool);
        assert!((0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            !process.exists()
        }));
    }
}
