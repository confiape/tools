//! The small status window: what it shows, how often, and where it is.

use std::rc::Rc;
use std::time::{Duration, Instant};

use i_slint_core::platform::Clipboard;
use i_slint_core::window::WindowInner;
use slint::{ComponentHandle, Global, Model, PhysicalPosition, SharedString, Timer, TimerMode, VecModel};
use tools_core::env::Env;
use tools_core::status::{Hidden, Line, Measure, Monitor, Part};

use super::{App, with};
use crate::platform::{self, Area, Place};
use crate::ui::{Mini, MiniLine, MiniPart, MiniWindow, Theme, ThemeChoice};

const REFRESH: Duration = Duration::from_secs(2);
/// While an answer is about to come.
const SOON: Duration = Duration::from_millis(300);
/// What the desktop takes to put the window where it was told.
const PLACED: Duration = Duration::from_millis(500);
/// The one of `MiniWindow`.
const WIDTH: f32 = 246.0;
/// The size of the screens and of the letters.
const SURROUNDINGS: Duration = Duration::from_secs(60);

pub struct Small {
    pub window: MiniWindow,
    monitor: Monitor,
    hidden: Hidden,
    lines: Vec<Line>,
    model: Rc<VecModel<MiniLine>>,
    start: Instant,
    looked: Instant,
    place: Place,
    /// Where it was put, to know when the user moves it.
    known: Option<Area>,
    refresh: Timer,
    settle: Timer,
    check: Timer,
    feedback: Timer,
}

impl Small {
    fn mini(&self) -> Mini<'_> {
        Mini::get(&self.window)
    }

    /// Where the window is, if the desktop tells.
    fn area(&self) -> Area {
        let (position, size) = (self.window.window().position(), self.window.window().size());
        Area { x: position.x, y: position.y, width: size.width as i32, height: size.height as i32 }
    }

    /// Puts it at its place with its size of now.
    fn put(&mut self, width: i32, height: i32) {
        if let Some((x, y)) = self.place.find(width, height, &platform::screens()) {
            self.window.window().set_position(PhysicalPosition::new(x, y));
            self.check.start(TimerMode::SingleShot, PLACED, || with(App::check_mini_place));
        }
    }

    pub fn follow_theme(&self, choice: ThemeChoice) {
        Theme::get(&self.window).set_choice(choice);
    }
}

pub fn parts(hidden: &Hidden) -> Vec<MiniPart> {
    Part::ALL.iter().map(|&(part, _, name)| MiniPart { name: name.into(), shown: !hidden.has(part) }).collect()
}

impl App {
    pub(super) fn hidden_parts(&self) -> Hidden {
        Hidden::parse(&self.services.setting("mini-hidden").unwrap_or_default())
    }

    pub(super) fn is_mini_above(&self) -> bool {
        self.services.setting("mini-above").as_deref() != Some("off")
    }

    pub(super) fn open_mini(&mut self) {
        if self.desktop.mini.is_some() {
            return;
        }
        let window = match platform::create_mini(MiniWindow::new) {
            Ok(window) => window,
            Err(error) => return eprintln!("tools-slint: {error}"),
        };
        let model = Rc::new(VecModel::default());
        let mini = Mini::get(&window);
        mini.set_name(platform::device_name().into());
        mini.set_lines(model.clone().into());
        mini.set_above(self.is_mini_above());
        mini.set_covered(self.is_on("mini-covered"));
        mini.on_open(|| later(|app| app.show_window(None)));
        mini.on_close(|| later(|app| app.set_mini(false)));
        mini.on_cover(|on| with(|app| app.cover(on)));
        mini.on_copy(|line| with(|app| app.copy_line(line as usize)));
        mini.on_measure(|| with(App::measure_speed));
        window.window().on_close_requested(|| {
            later(|app| app.set_mini(false));
            slint::CloseRequestResponse::KeepWindowShown
        });
        let place = self.services.setting("mini-place").and_then(|text| Place::parse(&text)).unwrap_or_default();
        let now = Instant::now();
        let mut small = Small {
            window,
            monitor: Monitor::default(),
            hidden: self.hidden_parts(),
            lines: Vec::new(),
            model,
            start: now,
            looked: now,
            place,
            known: None,
            refresh: Timer::default(),
            settle: Timer::default(),
            check: Timer::default(),
            feedback: Timer::default(),
        };
        let theme = Theme::get(&small.window);
        theme.set_mono(platform::mono_font().into());
        theme.set_choice(Theme::get(&self.window).get_choice());
        small.monitor.tick(Duration::ZERO, &small.hidden);
        self.desktop.mini = Some(small);
        self.write_mini();
        let Some(small) = &mut self.desktop.mini else { return };
        // Close enough to its size, so that it does not jump once it is there.
        let scale = small.window.window().scale_factor();
        small.put((WIDTH * scale) as i32, (small.window.get_tall() * scale) as i32);
        if let Err(error) = small.window.show() {
            eprintln!("tools-slint: {error}");
        }
        let weak = small.window.as_weak();
        platform::prepare_mini(small.window.window(), move || weak.upgrade().map(|window| (WIDTH, window.get_tall())));
        self.settle_mini();
        self.refresh_mini();
    }

    /// Its settings change apart.
    pub(super) fn close_mini(&mut self) {
        self.keep_mini_place();
        if let Some(small) = self.desktop.mini.take() {
            let _ = small.window.hide();
        }
    }

    /// What can happen from the window itself has to wait until it is done.
    fn tick_mini(&mut self) {
        self.keep_mini_place();
        let Some(small) = &mut self.desktop.mini else { return };
        if small.looked.elapsed() >= SURROUNDINGS {
            small.looked = Instant::now();
            platform::follow_scale();
            // The screens can be others.
            let area = small.area();
            if small.known == Some(area) {
                small.put(area.width, area.height);
            }
        }
        small.monitor.tick(small.start.elapsed(), &small.hidden);
        self.write_mini();
        self.refresh_mini();
    }

    fn refresh_mini(&mut self) {
        let Some(small) = &self.desktop.mini else { return };
        let time = if small.monitor.is_asking() { SOON } else { REFRESH };
        small.refresh.start(TimerMode::SingleShot, time, || with(App::tick_mini));
    }

    /// Changes only what is different, so that only that is drawn.
    fn write_mini(&mut self) {
        let covered = self.is_on("mini-covered");
        let Some(small) = &mut self.desktop.mini else { return };
        small.lines = small.monitor.lines(&small.hidden);
        let shown = small.lines.iter().map(|line| MiniLine {
            label: line.label.as_str().into(),
            value: if line.is_address && covered { "••••••••".into() } else { SharedString::from(&line.value) },
            copyable: line.is_address,
            measurable: line.measure.is_some(),
            measuring: line.measure == Some(Measure::Stop),
            // More detail than this is not seen.
            part: (line.part * 22.0).round() / 22.0,
        });
        let shown: Vec<MiniLine> = shown.collect();
        if shown.len() == small.model.row_count() {
            for (at, line) in shown.into_iter().enumerate() {
                if small.model.row_data(at).as_ref() != Some(&line) {
                    small.model.set_row_data(at, line);
                }
            }
        } else {
            small.model.set_vec(shown);
        }
        self.settle_mini();
    }

    /// The window has its new size a moment later.
    fn settle_mini(&mut self) {
        let Some(small) = &self.desktop.mini else { return };
        if small.settle.running() {
            return;
        }
        small.settle.start(TimerMode::SingleShot, Duration::from_millis(60), || {
            with(|app| {
                let Some(small) = &mut app.desktop.mini else { return };
                let area = small.area();
                let is_other = small.known.is_none_or(|known| (known.width, known.height) != (area.width, area.height));
                if !is_other || area.width == 0 {
                    return;
                }
                // On a screen with another scale it changes its size because the user took it there.
                if let Some(place) = small.known.and_then(|_| small.place.moved(area, &platform::screens())) {
                    small.place = place;
                    small.known = Some(area);
                    app.services.set_setting("mini-place", &place.text());
                    return;
                }
                small.put(area.width, area.height);
                small.known = Some(small.area());
            });
        });
    }

    /// Some desktops put it where they want, as Sway. That is not a place that the user chose.
    fn check_mini_place(&mut self) {
        let Some(small) = &mut self.desktop.mini else { return };
        let area = small.area();
        let mut notes = Vec::new();
        if small.known.is_some_and(|known| is_moved(known, area)) {
            small.known = Some(area);
            notes.push("Este escritorio elige su lugar: puedes arrastrarla, pero volverá a donde él la ponga.");
        }
        if !platform::keeps_mini_above() {
            notes.push("Este escritorio no la mantiene encima, así que otras ventanas pueden taparla.");
        }
        if !notes.is_empty() {
            self.options().set_mini_note(notes.join(" ").into());
        }
    }

    /// Remembers where the user left it.
    pub(super) fn keep_mini_place(&mut self) {
        let Some(small) = self.desktop.mini.as_mut().filter(|small| !small.check.running()) else { return };
        let area = small.area();
        let Some(known) = small.known.filter(|known| (known.width, known.height) == (area.width, area.height) && *known != area) else { return };
        small.known = Some(area);
        if let Some(place) = Place::of(area, &platform::screens()).filter(|_| is_moved(known, area)) {
            small.place = place;
            self.services.set_setting("mini-place", &place.text());
        }
    }

    pub(super) fn set_mini(&mut self, on: bool) {
        self.services.set_setting("mini", if on { "on" } else { "off" });
        self.options().set_mini(on);
        platform::mark_mini(on);
        if on {
            self.open_mini();
            self.options().set_mini_note(if platform::is_mini_free() { "" } else { "Este escritorio no deja elegir su lugar ni tenerla encima de las demás." }.into());
            return;
        }
        self.close_mini();
        // Nothing would be left on the screen to open it again.
        if self.desktop.is_hidden && !self.desktop.has_tray {
            let _ = slint::quit_event_loop();
        }
    }

    pub(super) fn set_mini_above(&mut self, on: bool) {
        self.services.set_setting("mini-above", if on { "on" } else { "off" });
        self.options().set_mini_above(on);
        if let Some(small) = &self.desktop.mini {
            small.mini().set_above(on);
        }
    }

    pub(super) fn set_mini_part(&mut self, at: usize, on: bool) {
        let mut hidden = self.hidden_parts();
        hidden.set(Part::ALL[at].0, !on);
        self.services.set_setting("mini-hidden", &hidden.text());
        self.options().set_mini_parts(Rc::new(VecModel::from(parts(&hidden))).into());
        if let Some(small) = &mut self.desktop.mini {
            small.hidden = hidden;
            small.monitor.resume();
            self.tick_mini();
        }
    }

    fn cover(&mut self, on: bool) {
        self.services.set_setting("mini-covered", if on { "on" } else { "off" });
        if let Some(small) = &self.desktop.mini {
            small.mini().set_covered(on);
        }
        self.write_mini();
    }

    fn measure_speed(&mut self) {
        let Some(small) = &mut self.desktop.mini else { return };
        small.monitor.measure();
        self.write_mini();
        self.refresh_mini();
    }

    fn copy_line(&mut self, at: usize) {
        let Some(small) = &self.desktop.mini else { return };
        let Some(line) = small.lines.get(at).filter(|line| line.is_address) else { return };
        if !platform::copy_from_mini(&line.value) {
            let context = WindowInner::from_pub(self.window.window()).context().clone();
            context.platform().set_clipboard_text(&line.value, Clipboard::DefaultClipboard);
        }
        small.mini().set_copied(at as i32);
        small.feedback.start(TimerMode::SingleShot, Duration::from_millis(1400), || {
            with(|app| {
                if let Some(small) = &app.desktop.mini {
                    small.mini().set_copied(-1);
                }
            });
        });
    }
}

/// The desktop can move it a little by itself when it appears.
fn is_moved(known: Area, area: Area) -> bool {
    (known.x - area.x).abs() + (known.y - area.y).abs() > 2
}

/// Once the window is done with what the user pressed.
pub(super) fn later(action: impl FnOnce(&mut App) + 'static) {
    Timer::single_shot(Duration::ZERO, || with(action));
}
