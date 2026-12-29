//! The small status window: where it is. What it shows is in `status`.

use std::time::{Duration, Instant};

use slint::{ComponentHandle, Global, PhysicalPosition, Timer, TimerMode};
use tools_core::env::Env;

use super::{App, with};
use crate::platform::{self, Area, Place};
use crate::ui::{Mini, MiniWindow, Theme, ThemeChoice};

/// What the desktop takes to put the window where it was told.
const PLACED: Duration = Duration::from_millis(500);
/// The one of `MiniWindow`.
const WIDTH: f32 = 246.0;
/// The size of the screens and of the letters.
const SURROUNDINGS: Duration = Duration::from_secs(60);

pub struct Small {
    pub window: MiniWindow,
    looked: Instant,
    place: Place,
    /// Where it was put, to know when the user moves it.
    known: Option<Area>,
    settle: Timer,
    check: Timer,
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

impl App {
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
        let mini = Mini::get(&window);
        self.connect_status(&mini);
        mini.set_above(self.is_mini_above());
        mini.on_open(|| later(|app| app.show_window(None)));
        mini.on_close(|| later(|app| app.set_mini(false)));
        window.window().on_close_requested(|| {
            later(|app| app.set_mini(false));
            slint::CloseRequestResponse::KeepWindowShown
        });
        let place = self.services.setting("mini-place").and_then(|text| Place::parse(&text)).unwrap_or_default();
        let small = Small {
            window,
            looked: Instant::now(),
            place,
            known: None,
            settle: Timer::default(),
            check: Timer::default(),
        };
        let theme = Theme::get(&small.window);
        theme.set_mono(platform::mono_font().into());
        theme.set_choice(Theme::get(&self.window).get_choice());
        self.desktop.mini = Some(small);
        self.follow_status();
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
    }

    /// Its settings change apart.
    pub(super) fn close_mini(&mut self) {
        self.keep_mini_place();
        if let Some(small) = self.desktop.mini.take() {
            let _ = small.window.hide();
        }
        self.follow_status();
    }

    /// The user can have moved it, and the screens can be others.
    pub(super) fn look_at_mini(&mut self) {
        self.keep_mini_place();
        let Some(small) = &mut self.desktop.mini else { return };
        if small.looked.elapsed() >= SURROUNDINGS {
            small.looked = Instant::now();
            platform::follow_scale();
            let area = small.area();
            if small.known == Some(area) {
                small.put(area.width, area.height);
            }
        }
    }

    /// The window has its new size a moment later.
    pub(super) fn settle_mini(&mut self) {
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

}

/// The desktop can move it a little by itself when it appears.
fn is_moved(known: Area, area: Area) -> bool {
    (known.x - area.x).abs() + (known.y - area.y).abs() > 2
}

/// Once the window is done with what the user pressed.
pub(super) fn later(action: impl FnOnce(&mut App) + 'static) {
    Timer::single_shot(Duration::ZERO, || with(action));
}
