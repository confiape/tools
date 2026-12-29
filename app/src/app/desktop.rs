//! The window among the others of a computer: the tray, a single window, the
//! global shortcut, and their settings.

use std::rc::Rc;
use std::time::Duration;

use slint::{CloseRequestResponse, ComponentHandle, Global, ModelRc, SharedString, Timer, VecModel};
use tools_core::env::Env;
use tools_core::registry::find;
use tools_core::ui::View;

use super::{App, Overlay, paint_title_soon, with};
use crate::platform::signal::{self, Shortcut, Signal};
use crate::platform::{self, SHORTCUTS, autostart};
use crate::ui::{MiniLine, Options};

/// While the session starts, the tray can take this long.
const SESSION_START: Duration = Duration::from_secs(30);
const NORMAL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Desktop {
    pub is_hidden: bool,
    pub is_focused: bool,
    /// The icon is on the screen.
    pub has_tray: bool,
    shortcut: Shortcut,
    /// The last screen of the tool while the window was hidden.
    late: Option<View>,
    /// The small window, while it is on the screen.
    pub mini: Option<super::mini::Small>,
    pub status: Option<super::status::Status>,
    /// For the small window and the panel.
    pub status_lines: Rc<VecModel<MiniLine>>,
    pub panel: super::panel::Panel,
}

/// Before anything else in the process.
pub fn prepare() {
    // SAFETY: there are no other threads yet.
    // Without this, a hidden window keeps its memory on Windows and X11.
    unsafe { std::env::set_var("SLINT_DESTROY_WINDOW_ON_HIDE", "1") };
}

pub fn connect(options: &Options) {
    options.set_is_desktop(true);
    options.set_system_chooses_shortcut(platform::system_chooses_shortcut());
    options.set_shortcuts(ModelRc::new(VecModel::from(SHORTCUTS.iter().map(|keys| keys.name.into()).collect::<Vec<SharedString>>())));
    options.on_set_clipboard(|on| with(|app| app.set_clipboard(on)));
    options.on_set_shortcut(|on, choice| with(|app| app.set_shortcut(on.then_some(choice as usize))));
    options.on_set_tray(|on| with(|app| app.set_tray(on)));
    options.on_set_autostart(|on| with(|app| app.set_autostart(on)));
    options.on_set_mini(|on| with(|app| app.set_mini(on)));
    options.on_set_mini_above(|on| with(|app| app.set_mini_above(on)));
    options.on_set_mini_part(|at, on| with(|app| app.set_mini_part(at as usize, on)));
    options.on_set_panel_status(|on| with(|app| app.set_panel_status(on)));
    super::panel::connect(options);
    options.on_dismiss_notice(|| with(App::dismiss_notice));
}

pub fn receive_signals() {
    with(|app| signal::take().into_iter().for_each(|signal| app.hear(signal)));
}

impl App {
    pub(super) fn options(&self) -> Options<'_> {
        Options::get(&self.window)
    }

    pub(super) fn is_on(&self, setting: &str) -> bool {
        self.services.setting(setting).as_deref() == Some("on")
    }

    /// The keys that the user wants. Nobody has them until they turn it on.
    fn wanted_shortcut(&self) -> Option<usize> {
        match self.services.setting("shortcut").as_deref() {
            None | Some("off") => None,
            Some(choice) => choice.parse().ok().filter(|&choice| choice < SHORTCUTS.len()).or(Some(0)),
        }
    }

    pub fn start_desktop(&mut self, hidden: bool) {
        self.desktop.is_hidden = hidden;
        let has_mini = self.is_on("mini");
        if self.is_on("tray") || (hidden && !has_mini) {
            platform::set_tray(true, if hidden { SESSION_START } else { NORMAL });
        }
        let shortcut = self.wanted_shortcut();
        if shortcut.is_some() {
            platform::set_shortcut(shortcut);
        }
        let options = self.options();
        options.set_clipboard(self.services.setting("clipboard").as_deref() != Some("off"));
        options.set_tray(self.is_on("tray"));
        options.set_shortcut(shortcut.is_some());
        options.set_shortcut_choice(shortcut.unwrap_or_default() as i32);
        options.set_mini_above(self.is_mini_above());
        options.set_mini_parts(super::status::parts(&self.hidden_parts()));
        if has_mini {
            self.set_mini(true);
        }
        self.start_panel();
        self.window.window().on_close_requested(|| with(App::close));
    }

    pub(super) fn close(&mut self) -> CloseRequestResponse {
        platform::undock();
        if (self.is_on("tray") && self.desktop.has_tray) || self.desktop.mini.is_some() {
            self.desktop.is_hidden = true;
            self.desktop.is_focused = false;
            self.hide_offer();
            // The window goes away after this returns.
            Timer::single_shot(Duration::from_millis(500), platform::release_memory);
        } else {
            let _ = slint::quit_event_loop();
        }
        self.follow_status();
        CloseRequestResponse::HideWindow
    }

    fn hear(&mut self, signal: Signal) {
        match signal {
            Signal::Show { tool, token } => {
                self.show_window(token);
                if let Some(tool) = tool.filter(|tool| is_page(tool) && tool != self.page()) {
                    self.open_beside(&tool);
                }
            }
            Signal::Search { token } => {
                // KDE does not give a permission with its shortcuts, and without one only a new
                // window takes the keyboard.
                if token.is_none() && !self.desktop.panel.is_on && platform::system_chooses_shortcut() && !self.desktop.is_hidden && !self.desktop.is_focused {
                    let _ = self.window.hide();
                    self.desktop.is_hidden = true;
                }
                self.show_window(token);
                if self.overlay != Some(Overlay::Palette) {
                    self.open(Overlay::Palette);
                }
            }
            Signal::Quit => {
                let _ = slint::quit_event_loop();
            }
            Signal::ToggleMini => self.set_mini(!self.is_on("mini")),
            Signal::TogglePanel => self.set_panel(!self.desktop.panel.is_on),
            Signal::Screens => self.follow_screens(),
            Signal::Filled(is_filled) => self.cover_panel(is_filled),
            Signal::MiniLost => {
                self.close_mini();
                // The desktop starts its X server again.
                Timer::single_shot(NORMAL, || {
                    with(|app| {
                        if app.is_on("mini") {
                            app.set_mini(true);
                        }
                    });
                });
            }
            Signal::Tray(is_shown) => {
                self.desktop.has_tray = is_shown;
                self.update_tray_note();
                if !is_shown && self.desktop.is_hidden && self.desktop.mini.is_none() {
                    self.show_window(None);
                }
            }
            Signal::Shortcut(shortcut) => {
                self.desktop.shortcut = shortcut;
                self.update_shortcut_note();
            }
        }
    }

    pub fn show_window(&mut self, token: Option<String>) {
        if self.desktop.is_hidden {
            self.desktop.is_hidden = false;
            if let Some(view) = self.desktop.late.take() {
                self.screen.update(view);
            }
            self.show_panel();
            self.follow_status();
            if let Err(error) = self.window.show() {
                eprintln!("tools-slint: {error}");
            }
            paint_title_soon();
            // The window is there a moment later.
            Timer::single_shot(Duration::from_millis(80), move || {
                with(|app| {
                    platform::activate(app.window.window(), token.as_deref());
                    app.keep_focus();
                });
            });
        } else {
            platform::activate(self.window.window(), token.as_deref());
        }
    }

    /// Keeps the screen for later while the window is hidden, where nothing is drawn.
    /// A question to the user shows it.
    pub fn show_later(&mut self, view: View) -> Option<View> {
        if !self.desktop.is_hidden {
            return Some(view);
        }
        let asks = self.page() == "send-files" && view.find("accept").is_some();
        self.desktop.late = Some(view);
        if asks {
            self.show_window(None);
        }
        None
    }

    pub fn forget_late(&mut self) {
        self.desktop.late = None;
    }

    pub fn focused(&mut self, is_focused: bool) {
        self.desktop.is_focused = is_focused;
        if is_focused {
            self.look_at_clipboard();
        }
    }

    // Settings.

    /// Another program or the system can change it.
    pub fn read_autostart(&self) {
        let is_on = autostart::is_on();
        self.options().set_autostart(is_on);
        let note = if is_on && autostart::is_ignored() { "Este escritorio no suele abrir programas al iniciar. Si Tools no aparece, añade a su configuración que ejecute «tools-slint --hidden»." } else { "" };
        self.options().set_autostart_note(note.into());
    }

    fn set_clipboard(&mut self, on: bool) {
        self.services.set_setting("clipboard", if on { "on" } else { "off" });
        self.options().set_clipboard(on);
        if !on {
            self.hide_offer();
        }
    }

    fn set_shortcut(&mut self, choice: Option<usize>) {
        self.services.set_setting("shortcut", &choice.map_or("off".into(), |choice| choice.to_string()));
        self.options().set_shortcut(choice.is_some());
        if let Some(choice) = choice {
            self.options().set_shortcut_choice(choice as i32);
        }
        platform::set_shortcut(choice);
    }

    fn set_tray(&mut self, on: bool) {
        self.services.set_setting("tray", if on { "on" } else { "off" });
        self.options().set_tray(on);
        self.options().set_tray_note(SharedString::default());
        self.desktop.has_tray = false;
        platform::set_tray(on, NORMAL);
    }

    fn set_autostart(&mut self, on: bool) {
        let result = autostart::set(on);
        self.read_autostart();
        if let Err(error) = result {
            eprintln!("tools-slint: autostart: {error}");
            self.options().set_autostart_note("El sistema no dejó cambiarlo.".into());
        }
    }

    fn update_tray_note(&self) {
        let is_missing = self.is_on("tray") && !self.desktop.has_tray;
        self.options().set_tray_note(if is_missing { "Este escritorio no tiene bandeja, así que al cerrar la ventana Tools termina." } else { "" }.into());
    }

    fn update_shortcut_note(&self) {
        let options = self.options();
        let (note, is_error) = match &self.desktop.shortcut {
            Shortcut::Off => (String::new(), false),
            Shortcut::Waiting => ("El sistema te pregunta por el atajo en otra ventana.".to_owned(), false),
            Shortcut::Ready(keys) if platform::system_chooses_shortcut() => (format!("Activo. Según el sistema: {keys}"), false),
            Shortcut::Ready(keys) => (format!("Activo: {keys}"), false),
            Shortcut::Failed(reason) => (reason.clone(), true),
        };
        let is_known = self.services.setting("shortcut-warned").is_some();
        options.set_notice(if is_error && !is_known { format!("El atajo global no está activo. {note}") } else { String::new() }.into());
        options.set_shortcut_note(note.into());
        options.set_shortcut_failed(is_error);
    }

    fn dismiss_notice(&mut self) {
        self.services.set_setting("shortcut-warned", "yes");
        self.options().set_notice(SharedString::default());
        self.keep_focus();
    }
}

/// For the tests.
#[cfg(all(feature = "inspect", target_os = "linux"))]
pub fn mini_window() -> Option<crate::ui::MiniWindow> {
    super::with(|app| app.desktop.mini.as_ref().map(|small| small.window.clone_strong()))
}

pub fn is_page(name: &str) -> bool {
    find(name).is_some() || matches!(name, "about" | "settings")
}
