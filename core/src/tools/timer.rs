//! Stopwatch and timer as plain states. Every time comes from subtracting
//! clock readings, never from counting ticks, so they stay exact when the
//! system slows down or pauses the application.
//!
//! They go on while another tool is open, and are lost when the app closes.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::world_clock::now;
use crate::Error;
use crate::env::Env;
use crate::js;
use crate::ui::{Cell, Row, Tone, Ui};

/// All times are in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stopwatch {
    /// Clock reading at the last start; nothing while paused.
    started_at: Option<i64>,
    /// Time from before the last start.
    elapsed: i64,
    /// Total time at each lap.
    laps: Vec<i64>,
}

impl Stopwatch {
    const fn new() -> Self {
        Self { started_at: None, elapsed: 0, laps: Vec::new() }
    }

    fn elapsed_at(&self, now: i64) -> i64 {
        // The clock can be set back while it runs.
        self.elapsed + self.started_at.map_or(0, |start| (now - start).max(0))
    }

    fn start(&mut self, now: i64) {
        self.started_at.get_or_insert(now);
    }

    fn pause(&mut self, now: i64) {
        self.elapsed = self.elapsed_at(now);
        self.started_at = None;
    }

    fn lap(&mut self, now: i64) {
        self.laps.push(self.elapsed_at(now));
    }

    /// Duration and total of each lap.
    fn laps(&self) -> Vec<(i64, i64)> {
        self.laps.iter().enumerate().map(|(i, &total)| (total - i.checked_sub(1).map_or(0, |i| self.laps[i]), total)).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Running { ends_at: i64 },
    Paused { remaining: i64 },
    Finished { ended_at: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timer {
    phase: Phase,
    duration: i64,
}

impl Timer {
    fn remaining_at(&self, now: i64) -> i64 {
        match self.phase {
            Phase::Ready => self.duration,
            Phase::Running { ends_at } => (ends_at - now).clamp(0, self.duration),
            Phase::Paused { remaining } => remaining,
            Phase::Finished { .. } => 0,
        }
    }

    /// Starts, or goes on after a pause.
    fn start(&mut self, now: i64) {
        if self.duration > 0 && !matches!(self.phase, Phase::Running { .. }) {
            let remaining = if let Phase::Paused { remaining } = self.phase { remaining } else { self.duration };
            self.phase = Phase::Running { ends_at: now + remaining };
        }
    }

    fn pause(&mut self, now: i64) {
        if let Phase::Running { .. } = self.phase {
            self.phase = Phase::Paused { remaining: self.remaining_at(now) };
        }
    }

    /// Finishes when the time is over. Returns how late it noticed.
    fn check(&mut self, now: i64) -> Option<i64> {
        match self.phase {
            Phase::Running { ends_at } if now >= ends_at => {
                self.phase = Phase::Finished { ended_at: ends_at };
                Some(now - ends_at)
            }
            _ => None,
        }
    }
}

struct Clocks {
    stopwatch: Stopwatch,
    timer: Timer,
    /// A thread waits for the timer.
    is_watched: bool,
}

static CLOCKS: Mutex<Clocks> =
    Mutex::new(Clocks { stopwatch: Stopwatch::new(), timer: Timer { phase: Phase::Ready, duration: 5 * 60_000 }, is_watched: false });
static CHANGED: Condvar = Condvar::new();

fn clocks() -> MutexGuard<'static, Clocks> {
    CLOCKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits for the end of the timer in its own thread, whatever tool is open.
fn watch(env: &Arc<dyn Env>) {
    let mut state = clocks();
    CHANGED.notify_all();
    if state.is_watched || !matches!(state.timer.phase, Phase::Running { .. }) {
        return;
    }
    let env = env.clone();
    let spawned = std::thread::Builder::new().name("timer".into()).stack_size(256 * 1024).spawn(move || {
        let mut state = clocks();
        while let Phase::Running { ends_at } = state.timer.phase {
            if let Some(delay) = state.timer.check(now()) {
                let delay = describe_delay(delay);
                let space = if delay.is_empty() { "" } else { " " };
                env.alarm("timer", &format!("El temporizador terminó{space}{delay}"));
                break;
            }
            // In short waits, because they do not count while the computer sleeps, and the clock can be changed.
            let wait = Duration::from_millis((ends_at - now()).clamp(1, 1000) as u64);
            state = CHANGED.wait_timeout(state, wait).unwrap_or_else(PoisonError::into_inner).0;
        }
        state.is_watched = false;
    });
    state.is_watched = spawned.is_ok();
}

pub const MAX_DURATION: i64 = (99 * 3600 + 59 * 60 + 59) * 1000;

/// Time in the three fields; 90 minutes is fine. `None` when something is not a number.
pub fn read_duration(hours: &str, minutes: &str, seconds: &str) -> Option<i64> {
    let read = |text: &str| {
        let text = js::trim(text);
        if text.len() > 5 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(text.parse::<i64>().unwrap_or(0))
    };
    let seconds = (read(hours)? * 60 + read(minutes)?) * 60 + read(seconds)?;
    Some((seconds * 1000).min(MAX_DURATION))
}

/// 1:02:03, or 02:03 under an hour. With hundredths, 02:03,45.
pub fn format_time(milliseconds: i64, with_hundredths: bool) -> String {
    let total = milliseconds / 10;
    let seconds = total / 100;
    let hours = seconds / 3600;
    let mut out = if hours > 0 { format!("{hours}:") } else { String::new() };
    out.push_str(&format!("{:02}:{:02}", seconds / 60 % 60, seconds % 60));
    if with_hundredths {
        out.push_str(&format!(",{:02}", total % 100));
    }
    out
}

/// For a countdown: it shows 0 only when the time is really over.
pub fn format_countdown(milliseconds: i64) -> String {
    format_time((milliseconds + 999) / 1000 * 1000, false)
}

/// How long ago the timer ended, or "" when it has just ended.
pub fn describe_delay(milliseconds: i64) -> String {
    let seconds = milliseconds / 1000;
    let minutes = seconds / 60;
    match seconds {
        ..=2 => String::new(),
        3..=59 => format!("hace {seconds} s"),
        60..=3599 => format!("hace {minutes} min"),
        _ => format!("hace {} h {} min", minutes / 60, minutes % 60),
    }
}

fn clock_time(milliseconds: i64) -> String {
    let time = Timestamp::from_millisecond(milliseconds).unwrap_or_default().to_zoned_datetime(TimeZone::system());
    format!("{}:{:02}:{:02}", time.hour(), time.minute(), time.second())
}

const PRESETS: [i64; 6] = [1, 5, 10, 15, 25, 45];
const FIELDS: [&str; 3] = ["hours", "minutes", "seconds"];

fn show_stopwatch(ui: &mut Ui, now: i64) {
    let mut state = clocks();
    let stopwatch = &mut state.stopwatch;
    if ui.clicked("toggle") {
        if stopwatch.started_at.is_some() { stopwatch.pause(now) } else { stopwatch.start(now) }
    } else if ui.clicked("lap") {
        stopwatch.lap(now);
    } else if ui.clicked("reset") {
        *stopwatch = Stopwatch::default();
    }
    let elapsed = stopwatch.elapsed_at(now);
    let is_running = stopwatch.started_at.is_some();
    ui.big_time("Tiempo transcurrido", &format_time(elapsed, true), Tone::Normal);
    ui.flow(|ui| {
        let label = if is_running {
            "Pausar"
        } else if elapsed > 0 {
            "Seguir"
        } else {
            "Iniciar"
        };
        ui.button("toggle", label, "").main();
        ui.button("lap", "Vuelta", "").disabled(!is_running);
        ui.button("reset", "Reiniciar", "").disabled(elapsed == 0 && !is_running && stopwatch.laps.is_empty());
    });
    let laps = stopwatch.laps();
    if !laps.is_empty() {
        let line = |(i, (lap, total)): (usize, &(i64, i64))| format!("{}\t{}\t{}", i + 1, format_time(*lap, true), format_time(*total, true));
        let text = laps.iter().enumerate().map(line).collect::<Vec<_>>().join("\n");
        ui.flow(|ui| {
            ui.heading("Vueltas");
            ui.copy_button("copy-laps", "Copiar vueltas", text);
        });
        let row = |(i, (lap, total)): (usize, &(i64, i64))| {
            Row::from(vec![Cell::mono((i + 1).to_string()), Cell::mono(format_time(*lap, true)), Cell::mono(format_time(*total, true))])
        };
        ui.table("laps", &["N.º", "Vuelta", "Total"], &[60.0, 110.0, 110.0], laps.iter().enumerate().rev().map(row).collect());
    }
    if is_running {
        ui.refresh_after(Duration::from_millis(40));
    }
}

fn show_timer(ui: &mut Ui, now: i64) {
    let preset = ui.clicked_with("preset:").and_then(|minutes| minutes.parse::<i64>().ok());
    if let Some(minutes) = preset {
        for (field, value) in FIELDS.into_iter().zip([String::new(), minutes.to_string(), String::new()]) {
            ui.set_text(field, &value);
        }
    }
    let duration = read_duration(&ui.text("hours"), &ui.text("minutes"), &ui.text("seconds"));
    let edited = preset.is_some() || FIELDS.into_iter().any(|field| ui.changed(field));
    // The notice goes away with any use of the timer. Not while the state is locked: it may wait for the window.
    if edited || ui.clicked("toggle") || ui.clicked("reset") {
        ui.env.dismiss_alarm();
    }
    if ui.clicked("test") {
        ui.env.test_sound();
        // By then it is known whether it could be heard.
        ui.refresh_after(Duration::from_millis(900));
    }
    let timer = {
        let timer = &mut clocks().timer;
        if edited {
            if let Some(duration) = duration {
                *timer = Timer { phase: Phase::Ready, duration };
            }
        } else if ui.clicked("reset") {
            timer.phase = Phase::Ready;
        } else if ui.clicked("toggle") {
            if matches!(timer.phase, Phase::Running { .. }) { timer.pause(now) } else { timer.start(now) }
        }
        *timer
    };
    watch(&ui.env);

    let is_finished = matches!(timer.phase, Phase::Finished { .. });
    ui.big_time("Tiempo restante", &format_countdown(timer.remaining_at(now)), if is_finished { Tone::Danger } else { Tone::Normal });
    match timer.phase {
        Phase::Finished { ended_at } => ui.status(&format!("Terminó a las {}", clock_time(ended_at))),
        Phase::Running { ends_at } => {
            ui.note(&format!("Termina a las {}", clock_time(ends_at)));
            // When the next second starts.
            ui.refresh_after(Duration::from_millis((ends_at - now).rem_euclid(1000) as u64 + 5));
        }
        _ => {}
    }
    ui.flow(|ui| {
        let label = match timer.phase {
            Phase::Ready => "Iniciar",
            Phase::Running { .. } => "Pausar",
            Phase::Paused { .. } => "Seguir",
            Phase::Finished { .. } => "Repetir",
        };
        ui.button("toggle", label, "").main().disabled(timer.duration == 0 || (timer.phase == Phase::Ready && duration.is_none()));
        ui.button("reset", "Reiniciar", "").disabled(timer.phase == Phase::Ready);
        ui.button("test", "Probar sonido", "");
    });
    if ui.env.is_silent() {
        ui.error(&Error::new("No se pudo reproducir el sonido en este equipo. El aviso se verá en pantalla, pero sin alarma."), "");
    }
    if matches!(timer.phase, Phase::Ready | Phase::Finished { .. }) {
        ui.flow(|ui| {
            for (field, label) in FIELDS.into_iter().zip(["Horas", "Minutos", "Segundos"]) {
                ui.input(field, label, 58).placeholder("0");
            }
        });
        ui.flow(|ui| {
            for minutes in PRESETS {
                ui.button(&format!("preset:{minutes}"), &format!("{minutes} min"), "");
            }
        });
        if duration.is_none() {
            ui.error(&Error::new("Escribe solo números enteros"), "");
        }
    }
}

pub fn show(ui: &mut Ui) {
    if !ui.state::<bool>() {
        let state = clocks();
        let is_timer = state.timer.phase != Phase::Ready && state.stopwatch.started_at.is_none();
        let seconds = state.timer.duration / 1000;
        drop(state);
        ui.default_choice("mode", usize::from(is_timer));
        let text = |value: i64| if value > 0 { value.to_string() } else { String::new() };
        ui.default_text("hours", &text(seconds / 3600));
        ui.default_text("minutes", &(seconds / 60 % 60).to_string());
        ui.default_text("seconds", &text(seconds % 60));
    }
    ui.keep(true);
    let now = now();
    let is_timer = ui.segmented("mode", "Función", &["Cronómetro", "Temporizador"]) == 1;
    if is_timer { show_timer(ui, now) } else { show_stopwatch(ui, now) }
    let limits = match is_timer {
        false => "",
        true if cfg!(target_os = "android") => {
            "Deja la app abierta y la pantalla encendida: en segundo plano, Android puede pausarla y la alarma sonaría tarde, al volver a abrirla. La hora de fin sí es exacta. Para algo importante, usa el reloj del teléfono. "
        }
        true => "Suena aunque la ventana esté minimizada. Si el equipo se suspende, avisa al despertar. ",
    };
    ui.note(&format!("{limits}Sigue contando si abres otra herramienta, pero se pierde al cerrar la app."));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Driver, Event};

    #[test]
    fn measures_by_subtracting_times() {
        let mut watch = Stopwatch::default();
        watch.start(1000);
        assert_eq!(watch.elapsed_at(1000 + 3_600_000), 3_600_000);
        watch.pause(6000);
        assert_eq!(watch.elapsed_at(999_999), 5000);
        watch.start(10_000);
        watch.start(20_000);
        assert_eq!(watch.elapsed_at(10_500), 5500);
    }

    #[test]
    fn does_not_go_back_if_the_clock_does() {
        let mut watch = Stopwatch::default();
        watch.start(5000);
        assert_eq!(watch.elapsed_at(1000), 0);
    }

    #[test]
    fn records_laps() {
        let mut watch = Stopwatch::default();
        watch.start(0);
        watch.lap(1500);
        watch.lap(4000);
        assert_eq!(watch.laps(), [(1500, 1500), (2500, 4000)]);
    }

    #[test]
    fn runs_pauses_and_finishes_at_the_exact_time() {
        let mut timer = Timer { phase: Phase::Ready, duration: 60_000 };
        timer.start(1000);
        assert_eq!(timer.remaining_at(31_000), 30_000);
        timer.pause(31_000);
        assert_eq!(timer.remaining_at(999_000), 30_000);
        timer.start(100_000);
        assert_eq!(timer.check(129_999), None);
        assert_eq!(timer.check(500_000), Some(370_000));
        assert_eq!(timer, Timer { phase: Phase::Finished { ended_at: 130_000 }, duration: 60_000 });
        assert_eq!(timer.remaining_at(500_000), 0);
        timer.start(0);
        assert_eq!(timer.remaining_at(0), 60_000);
    }

    #[test]
    fn does_not_start_without_a_duration() {
        let mut timer = Timer { phase: Phase::Ready, duration: 0 };
        timer.start(0);
        assert_eq!(timer.phase, Phase::Ready);
    }

    #[test]
    fn reads_durations() {
        assert_eq!(read_duration("", "5", ""), Some(300_000));
        assert_eq!(read_duration("1", "90", "5"), Some((9000 + 5) * 1000));
        assert_eq!(read_duration("", "", ""), Some(0));
        assert_eq!(read_duration("", "1.5", ""), None);
        assert_eq!(read_duration("-1", "", ""), None);
        assert_eq!(read_duration("99999", "", ""), Some(MAX_DURATION));
    }

    #[test]
    fn formats_times() {
        assert_eq!([format_time(0, true), format_time(3_723_456, true), format_time(59_999, false)], ["00:00,00", "1:02:03,45", "00:59"]);
        assert_eq!([60_000, 59_001, 1, 0].map(format_countdown), ["01:00", "01:00", "00:01", "00:00"]);
        assert_eq!([500, 5000, 125_000, 7_500_000].map(describe_delay), ["", "hace 5 s", "hace 2 min", "hace 2 h 5 min"]);
    }

    /// The only test that touches the shared state.
    #[test]
    fn rings_whatever_tool_is_open() {
        #[derive(Default)]
        struct Bell(Mutex<Vec<String>>);
        impl Env for Bell {
            fn setting(&self, _: &str) -> Option<String> {
                None
            }
            fn set_setting(&self, _: &str, _: &str) {}
            fn alarm(&self, tool: &'static str, message: &str) {
                self.0.lock().unwrap().push(format!("{tool}: {message}"));
            }
        }
        let bell = Arc::new(Bell::default());
        let mut ui = Ui::new(bell.clone());
        ui.run(show, "", Event::Tick);
        ui.run(show, "mode", Event::Choose(1));
        ui.run(show, "minutes", Event::Text("0".into()));
        ui.run(show, "seconds", Event::Text("1".into()));
        ui.run(show, "toggle", Event::Click);
        // The tool is closed.
        drop(ui);
        std::thread::sleep(Duration::from_millis(500));
        assert!(bell.0.lock().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(*bell.0.lock().unwrap(), ["timer: El temporizador terminó"]);
        // It opens again where it was.
        let mut tool = Driver::new(show);
        assert_eq!(&*tool.view.find("toggle").unwrap().label, "Repetir");
        assert_eq!(&*tool.view.find("time").unwrap().text, "00:00");
        tool.choose("mode", 0).click("toggle");
        std::thread::sleep(Duration::from_millis(5));
        tool.click("lap").click("lap").click("toggle");
        assert_eq!(tool.view.find("laps").unwrap().rows.len(), 2);
        assert_eq!(&*tool.view.find("toggle").unwrap().label, "Seguir");
    }
}
