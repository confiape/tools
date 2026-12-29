//! The window: navigation, theme, clipboard and the open tool.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_core::platform::Clipboard;
use i_slint_core::window::WindowInner;
use slint::{ComponentHandle, Global, ModelRc, SharedString, Timer, TimerMode, VecModel};
use tools_core::env::{Env, SavedFile};
use tools_core::registry::{CATEGORIES, TOOLS, Tool, find};
use tools_core::ui::{Event, Pick, Picked, View};

use crate::host::Host;
use crate::platform::{self, Saved};
use crate::screen::Screen;
use crate::services::Services;
use crate::settings::Settings;
use crate::ui::{self, MainWindow, Shell, Theme, ThemeChoice, ToolGroup, ToolLink};

#[cfg(not(target_os = "android"))]
mod desktop;
mod incoming;
#[cfg(not(target_os = "android"))]
mod mini;
#[cfg(not(target_os = "android"))]
mod panel;
#[cfg(not(target_os = "android"))]
mod status;
#[cfg(all(feature = "inspect", target_os = "linux"))]
pub use desktop::mini_window;
#[cfg(not(target_os = "android"))]
pub use desktop::receive_signals;
#[cfg(target_os = "android")]
pub use incoming::Shared;
#[cfg(not(target_os = "android"))]
pub use incoming::in_big_thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Drawer,
    Palette,
    /// Tools for something that came from outside.
    Chooser,
}

struct App {
    window: MainWindow,
    services: Arc<Services>,
    /// Visited pages, the current one last. "" is the start page.
    history: Vec<String>,
    overlay: Option<Overlay>,
    tool: Option<Host>,
    /// Changes with each opened tool, so late screens of the previous one are ignored.
    generation: u32,
    last_generation: u32,
    /// Tools that wait with their work until the user goes back.
    kept: Vec<incoming::Kept>,
    choice: Option<incoming::Choice>,
    offer: incoming::Offer,
    screen: Screen,
    feedback: Rc<Timer>,
    refocus: Timer,
    /// Files dropped on the window, until the last one.
    #[cfg(not(target_os = "android"))]
    falling: Vec<Picked>,
    #[cfg(not(target_os = "android"))]
    landing: Timer,
    #[cfg(not(target_os = "android"))]
    desktop: desktop::Desktop,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `action` with the application, from the thread of the window.
fn with<R: Default>(action: impl FnOnce(&mut App) -> R) -> R {
    APP.with_borrow_mut(|app| app.as_mut().map(action).unwrap_or_default())
}

pub fn run() -> Result<(), slint::PlatformError> {
    // The name of a tool or page, or to start in the tray.
    let first = std::env::args().nth(1).unwrap_or_default();
    #[cfg(not(target_os = "android"))]
    let hidden = first == platform::autostart::HIDDEN;
    #[cfg(not(target_os = "android"))]
    {
        desktop::prepare();
        if !platform::claim(desktop::is_page(&first).then_some(&*first), hidden) {
            return Ok(());
        }
    }
    let services = Arc::new(Services { settings: Settings::load(platform::config_file()), notify });
    // A panel is always in its place, also when it starts with the session.
    #[cfg(not(target_os = "android"))]
    let hidden = {
        platform::set_panel(services.setting("panel").as_deref() == Some("on") && platform::can_dock());
        platform::prepare_windows()?;
        hidden && !platform::is_panel()
    };
    let window = MainWindow::new()?;

    let theme = Theme::get(&window);
    theme.set_touch(platform::TOUCH);
    theme.set_mono(platform::mono_font().into());
    theme.set_choice(match services.setting("theme").as_deref() {
        Some("light") => ThemeChoice::Light,
        Some("dark") => ThemeChoice::Dark,
        _ => ThemeChoice::System,
    });

    let shell = Shell::get(&window);
    shell.set_groups(groups());
    let debug = if cfg!(debug_assertions) { " (depuración)" } else { "" };
    shell.set_version(format!("{}{debug}", env!("CARGO_PKG_VERSION")).into());
    shell.set_platform(format!("{} {}", std::env::consts::OS, std::env::consts::ARCH).into());
    connect(&window);

    let env = services.clone();
    let cache = env.clone();
    std::thread::spawn(move || tools_core::tools::video_download::clean_cache(&*cache));

    let app = App {
        window: window.clone_strong(),
        services,
        history: vec![String::new()],
        overlay: None,
        tool: None,
        generation: 0,
        last_generation: 0,
        kept: Vec::new(),
        choice: None,
        offer: incoming::Offer::default(),
        screen: Screen::default(),
        feedback: Rc::default(),
        refocus: Timer::default(),
        #[cfg(not(target_os = "android"))]
        falling: Vec::new(),
        #[cfg(not(target_os = "android"))]
        landing: Timer::default(),
        #[cfg(not(target_os = "android"))]
        desktop: desktop::Desktop::default(),
    };
    shell.set_sections(ModelRc::from(app.screen.model.clone()));
    APP.set(Some(app));
    #[cfg(not(target_os = "android"))]
    with(|app| {
        app.start_desktop(hidden);
        if desktop::is_page(&first) { app.go(&first) } else { app.show_page() }
    });
    #[cfg(not(target_os = "android"))]
    receive_signals();
    #[cfg(target_os = "android")]
    {
        let _ = first;
        with(App::show_page);
        receive_shared();
    }

    #[cfg(all(feature = "inspect", any(target_os = "linux", target_os = "android")))]
    crate::inspect::start(window.as_weak());

    #[cfg(target_os = "android")]
    {
        let mut waiting = true;
        let notifier = window.window().set_rendering_notifier(move |state, _| {
            if waiting && matches!(state, slint::RenderingState::AfterRendering) {
                waiting = false;
                platform::ready();
                // Before the window exists nothing can have the keyboard, nor hear the back button.
                Timer::single_shot(Duration::from_millis(300), || with(|app| app.keep_focus()));
            }
        });
        if notifier.is_err() {
            platform::ready();
        }
    }
    #[cfg(target_os = "android")]
    let result = window.run();
    // The window can go away without ending the application.
    #[cfg(not(target_os = "android"))]
    let result = if hidden { Ok(()) } else { window.show() }.and_then(|()| slint::run_event_loop_until_quit());
    #[cfg(not(target_os = "android"))]
    let again = {
        platform::leave();
        with(|app| {
            app.close_mini();
            app.desktop.panel.restarts.then(|| app.page().to_owned())
        })
    };
    // Closes the open tool too, which stops its work.
    APP.set(None);
    platform::stop_sound();
    tools_core::net::shut_down(Duration::from_secs(4));
    tools_core::files::work::shut_down(Duration::from_secs(5));
    tools_core::tools::video_download::shut_down();
    tools_core::tools::video_download::clean_cache(&*env);
    #[cfg(not(target_os = "android"))]
    if let Some(page) = again {
        platform::restart(&page);
    }
    result
}

/// Something was shared with the application. From any thread, and before the window exists.
#[cfg(target_os = "android")]
pub fn receive_shared() {
    with(|app| {
        if let Some(shared) = platform::take_shared() {
            app.receive(shared);
        }
    });
}

/// Shows a notice over any tool, or hides it. From any thread.
fn notify(tool: &'static str, message: String) {
    let _ = slint::invoke_from_event_loop(move || {
        with(|app| {
            #[cfg(not(target_os = "android"))]
            if !message.is_empty() && app.desktop.is_hidden {
                app.show_window(None);
            }
            let shell = app.shell();
            shell.set_alarm_tool(tool.into());
            shell.set_alarm(message.into());
        });
    });
}

fn groups() -> ModelRc<ToolGroup> {
    let groups = CATEGORIES.iter().map(|category| {
        let tools = || TOOLS.iter().filter(|tool| tool.category == category.id);
        ToolGroup { name: category.name.into(), hint: tools().map(|tool| tool.name).collect::<Vec<_>>().join(" · ").into(), tools: links(tools()) }
    });
    ModelRc::new(VecModel::from(groups.collect::<Vec<_>>()))
}

fn links<'a>(tools: impl Iterator<Item = &'a Tool>) -> ModelRc<ToolLink> {
    let link = |tool: &Tool| ToolLink { id: tool.id.into(), name: tool.name.into(), description: tool.description.into() };
    ModelRc::new(VecModel::from(tools.map(link).collect::<Vec<_>>()))
}

fn connect(window: &MainWindow) {
    let shell = Shell::get(window);
    shell.on_go(|page| with(|app| app.go(&page)));
    shell.on_open_drawer(|| with(|app| app.open(Overlay::Drawer)));
    shell.on_open_palette(|| with(|app| app.open(Overlay::Palette)));
    shell.on_back(|| with(App::back));
    shell.on_search(|query| with(|app| app.search(&query)));
    shell.on_search_home(|query| with(|app| app.search_home(&query)));
    shell.on_dismiss_alarm(|| with(|app| app.services.dismiss_alarm()));
    shell.on_cycle_theme(|| with(|app| app.cycle_theme()));
    shell.on_set_theme(|choice| with(|app| app.set_theme(choice)));
    incoming::connect(&shell);
    #[cfg(not(target_os = "android"))]
    desktop::connect(&ui::Options::get(window));

    let global = ui::App::get(window);
    global.on_edited(|id, text| with(|app| app.send(&id, Event::Text(text.into()))));
    global.on_checked(|id, value| with(|app| app.send(&id, Event::Check(value))));
    global.on_chosen(|id, index| with(|app| app.send(&id, Event::Choose(index as usize))));
    global.on_clicked(|id| with(|app| app.click(&id)));
    global.on_resized(|id, width| with(|app| app.send(&id, Event::Width(width.max(1) as u32))));
    global.on_cell_edited(|id, row, column, text| with(|app| app.send(&id, Event::Cell(row as usize, column as usize, text.into()))));
    global.on_is_enter(|before, after| is_enter(&before, &after));
    global.on_cell_entered(|id, row, column| with(|app| app.send(&id, Event::Enter(row as usize, column as usize))));
    global.on_paste(|id| with(|app| app.paste(&id)));
    global.on_clear(|id| with(|app| app.replace(&id, String::new())));
    global.on_copy(|id| with(|app| app.copy_item(&id)));
    global.on_copy_cell(|key, id, row, column| with(|app| app.copy_cell(&key, &id, row as usize, column as usize)));
    global.on_save(|id| with(|app| app.save(&id)));
    global.on_pick(|id| with(|app| app.pick(&id)));
    #[cfg(not(target_os = "android"))]
    accept_files(window);
    global.on_edit_long(|id| with(|app| app.screen.edit_long(&id, true)));
    global.on_open_link(|url| platform::open_url(&url));
}

fn is_enter(before: &str, after: &str) -> bool {
    let same = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    after.len() == before.len() + 1 && after.as_bytes()[same] == b'\n' && after.as_bytes()[same + 1..] == before.as_bytes()[same..]
}

/// Slint does not pass on the files that other programs drop, so this listens to
/// the window itself. The library below does not support it on Wayland.
#[cfg(not(target_os = "android"))]
fn accept_files(window: &MainWindow) {
    use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::{ElementState, WindowEvent}};

    let wayland = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty())) && !platform::is_panel();
    ui::App::get(window).set_drops_files(cfg!(windows) || !wayland);
    let weak = window.as_weak();
    let mut is_new = true;
    window.window().on_winit_window_event(move |_, event| {
        // The system puts its own again when one of its settings changes, before coming back here.
        if std::mem::take(&mut is_new) || matches!(event, WindowEvent::Focused(true) | WindowEvent::ThemeChanged(_)) {
            paint_title_soon();
        }
        if let WindowEvent::Focused(is_focused) = event {
            // After this event, so that the window library is done with it.
            let is_focused = *is_focused;
            Timer::single_shot(Duration::ZERO, move || with(|app| app.focused(is_focused)));
        }
        if platform::is_panel() {
            match event {
                WindowEvent::MouseInput { state: ElementState::Pressed, .. } | WindowEvent::Touch(_) => {
                    if let Some(window) = weak.upgrade() {
                        platform::focus_panel(window.window());
                    }
                }
                WindowEvent::ScaleFactorChanged { .. } => platform::signal::send(platform::signal::Signal::Screens),
                _ => {}
            }
        }
        let dragging = matches!(event, WindowEvent::HoveredFile(_));
        if (dragging || matches!(event, WindowEvent::HoveredFileCancelled | WindowEvent::DroppedFile(_)))
            && let Some(window) = weak.upgrade()
        {
            ui::App::get(&window).set_dragging(dragging);
        }
        if let WindowEvent::DroppedFile(path) = event {
            with(|app| app.dropped(path.clone()));
        }
        EventResult::Propagate
    });
}

/// Slint knows which theme results from the choice a moment later.
#[cfg(not(target_os = "android"))]
fn paint_title_soon() {
    Timer::single_shot(Duration::from_millis(30), || with(|app| app.paint_title()));
}

impl App {
    fn shell(&self) -> Shell<'_> {
        Shell::get(&self.window)
    }

    fn page(&self) -> &str {
        self.history.last().map_or("", String::as_str)
    }

    // Navigation.

    fn go(&mut self, page: &str) {
        self.close_overlay();
        if page != self.page() {
            self.history.push(page.to_owned());
            self.show_page();
        }
    }

    fn back(&mut self) -> bool {
        if self.overlay.is_some() {
            self.close_overlay();
            return true;
        }
        let shell = self.shell();
        if self.page().is_empty() && !shell.get_home_query().is_empty() {
            shell.set_home_query(SharedString::default());
            return true;
        }
        // On the first page, the open category closes before leaving the application.
        if self.history.len() < 2 {
            let is_open = shell.get_home_open() >= 0;
            shell.set_home_open(-1);
            return is_open;
        }
        self.history.pop();
        self.show_page();
        true
    }

    fn open(&mut self, overlay: Overlay) {
        self.close_overlay();
        if overlay == Overlay::Palette && self.page().is_empty() {
            // The start page has its own search.
            let shell = self.shell();
            return shell.set_home_focus(shell.get_home_focus().wrapping_add(1));
        }
        self.overlay = Some(overlay);
        if overlay == Overlay::Palette {
            self.search("");
        }
        self.shell().set_drawer(overlay == Overlay::Drawer);
        self.shell().set_palette(overlay == Overlay::Palette);
    }

    fn close_overlay(&mut self) {
        self.overlay = None;
        self.choice = None;
        self.shell().set_drawer(false);
        self.shell().set_palette(false);
        self.shell().set_chooser(false);
        self.keep_focus();
    }

    fn search(&mut self, query: &str) {
        self.shell().set_result(0);
        self.shell().set_results(links(tools_core::fuzzy::search(TOOLS, query).into_iter()));
    }

    fn search_home(&mut self, query: &str) {
        self.shell().set_home_result(0);
        self.shell().set_home_results(links(tools_core::fuzzy::search(TOOLS, query).into_iter()));
    }

    fn show_page(&mut self) {
        let page = self.page().to_owned();
        // The previous tool, its thread and its screen go away here.
        self.tool = None;
        self.last_generation += 1;
        self.generation = self.last_generation;
        #[cfg(not(target_os = "android"))]
        self.forget_late();
        let kept = self.take_kept();
        self.screen.update(kept.as_ref().map(|kept| kept.view.clone()).unwrap_or_default());
        let tool = find(&page);
        let shell = self.shell();
        shell.set_title(match tool {
            Some(tool) => tool.name.into(),
            None if page == "about" => "Acerca de".into(),
            None if page == "settings" => "Ajustes".into(),
            None => "Tools".into(),
        });
        shell.set_route((&page).into());
        // The menu shows where the open tool is, and nothing else.
        let category = tool.and_then(|tool| CATEGORIES.iter().position(|category| category.id == tool.category));
        shell.set_menu_open(category.map_or(-1, |at| at as i32));
        shell.set_home_query(SharedString::default());
        shell.set_page_serial(shell.get_page_serial().wrapping_add(1));
        self.hide_offer();
        self.keep_focus();
        #[cfg(not(target_os = "android"))]
        match &*page {
            "" => self.look_at_clipboard(),
            "settings" => self.read_autostart(),
            _ => {}
        }
        let Some(tool) = tool else { return };
        if let Some(kept) = kept {
            self.generation = kept.generation;
            self.tool = kept.host;
            return;
        }
        let generation = self.generation;
        let deliver = move |view| {
            // Fails only while closing.
            let _ = slint::invoke_from_event_loop(move || with(|app| app.show(generation, view)));
        };
        match Host::open(tool, self.services.clone(), deliver) {
            Ok(host) => self.tool = Some(host),
            Err(error) => eprintln!("tools-slint: {error}"),
        }
    }

    fn cycle_theme(&mut self) {
        self.set_theme(match Theme::get(&self.window).get_choice() {
            ThemeChoice::System => ThemeChoice::Light,
            ThemeChoice::Light => ThemeChoice::Dark,
            ThemeChoice::Dark => ThemeChoice::System,
        });
    }

    fn set_theme(&mut self, choice: ThemeChoice) {
        Theme::get(&self.window).set_choice(choice);
        #[cfg(not(target_os = "android"))]
        if let Some(small) = &self.desktop.mini {
            small.follow_theme(choice);
        }
        let name = match choice {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        };
        self.services.set_setting("theme", name);
        #[cfg(not(target_os = "android"))]
        paint_title_soon();
    }

    // The open tool.

    fn show(&mut self, generation: u32, view: View) {
        if generation != self.generation {
            if let Some(kept) = self.kept.iter_mut().find(|kept| kept.generation == generation) {
                kept.view = view;
            }
            return;
        }
        #[cfg(not(target_os = "android"))]
        let Some(view) = self.show_later(view) else { return };
        let focus = view.focus.clone();
        self.screen.update(view);
        if let Some(focus) = focus {
            self.focus(&focus.id, focus.start, focus.end);
        }
        self.keep_focus();
    }

    /// The control with the keyboard can be gone with the previous screen.
    /// It is only known once the new one is drawn.
    fn keep_focus(&self) {
        if self.refocus.running() {
            return;
        }
        let window = self.window.as_weak();
        self.refocus.start(TimerMode::SingleShot, Duration::from_millis(60), move || {
            if let Some(window) = window.upgrade()
                && WindowInner::from_pub(window.window()).focus_item.borrow().upgrade().is_none()
            {
                window.invoke_take_focus();
            }
        });
    }

    fn send(&mut self, id: &str, event: Event) {
        if let Some(tool) = &self.tool {
            tool.send(id, event);
        }
    }

    fn click(&mut self, id: &str) {
        if id != "go-to-error" {
            return match self.screen.view.find(id).map(|item| item.pick) {
                Some(Pick::Folder) => self.pick(id),
                _ => self.send(id, Event::Click),
            };
        }
        let Some(error) = self.screen.view.find("error") else { return };
        let (Some(start), target) = (error.offset, error.target.clone()) else { return };
        let text = self.screen.view.find(&target).map(|item| item.text.clone()).unwrap_or_default();
        let next = text.get(start..).and_then(|rest| rest.chars().next()).map_or(0, char::len_utf8);
        self.focus(&target, start, start + next);
    }

    fn focus(&self, id: &str, start: usize, end: usize) {
        let line = self.screen.row_at(id, start);
        ui::App::get(&self.window).invoke_focus(id.into(), start as i32, end as i32, line as i32);
    }

    fn replace(&mut self, id: &str, text: String) {
        let end = text.len();
        self.screen.edit_long(id, false);
        self.send(id, Event::Replace(text));
        self.focus(id, end, end);
    }

    // Clipboard.

    fn clipboard_text(&self) -> String {
        let context = WindowInner::from_pub(self.window.window()).context().clone();
        context.platform().clipboard_text(Clipboard::DefaultClipboard).unwrap_or_default()
    }

    fn paste(&mut self, id: &str) {
        match self.clipboard_text() {
            text if !text.is_empty() => self.replace(id, text),
            _ => self.report(&format!("paste:{id}"), Err("Portapapeles sin texto o sin permiso")),
        }
    }

    fn copy_item(&mut self, id: &str) {
        let text = self.screen.view.find(id).map(|item| item.text.clone()).unwrap_or_default();
        self.copy(&format!("copy:{id}"), &text);
    }

    fn copy_cell(&mut self, key: &str, id: &str, row: usize, column: usize) {
        let cell = self.screen.view.find(id).and_then(|item| item.rows.get(row)?.cells.get(column));
        let text = cell.map(|cell| cell.text.clone()).unwrap_or_default();
        self.copy(key, &text);
    }

    fn copy(&mut self, key: &str, text: &str) {
        self.copied(text);
        #[cfg(target_os = "android")]
        let result = platform::copy(text);
        #[cfg(not(target_os = "android"))]
        let result = {
            let context = WindowInner::from_pub(self.window.window()).context().clone();
            context.platform().set_clipboard_text(text, Clipboard::DefaultClipboard);
            Ok(())
        };
        self.report(key, result.map(|()| "Copiado").map_err(|()| "Demasiado largo para copiar"));
    }

    // Files.

    fn save(&mut self, id: &str) {
        let Some(file) = self.screen.view.find(id).and_then(|item| item.file.clone()) else { return };
        let (key, id, generation) = (format!("save:{id}"), id.to_owned(), self.generation);
        platform::save_file(file, move |saved| {
            let _ = slint::invoke_from_event_loop(move || {
                with(|app| match saved {
                    Saved::Done(file) => app.saved(&key, "Guardado", &id, generation, file),
                    Saved::InDownloads(file) => app.saved(&key, "Guardado en Descargas", &id, generation, file),
                    Saved::Cancelled => {}
                    Saved::Failed(error) => {
                        eprintln!("tools-slint: {error}");
                        app.report(&key, Err("No se pudo guardar"));
                    }
                });
            });
        });
    }

    /// The tool, if it is still there, offers to open the file.
    fn saved(&mut self, key: &str, message: &str, id: &str, generation: u32, file: SavedFile) {
        self.report(key, Ok(message));
        if generation == self.generation {
            self.send(id, Event::Saved(file));
        }
    }

    fn pick(&mut self, id: &str) {
        let pick = self.screen.view.find(id).map_or(Pick::Default, |item| item.pick);
        let (id, generation) = (id.to_owned(), self.generation);
        platform::pick(pick, move |picked| {
            let _ = slint::invoke_from_event_loop(move || {
                with(|app| {
                    if generation == app.generation {
                        app.deliver(&id, pick, picked);
                    }
                });
            });
        });
    }

    fn deliver(&mut self, id: &str, pick: Pick, mut picked: Vec<Picked>) {
        if picked.is_empty() {
            return;
        }
        self.send(id, if pick == Pick::Default { Event::File(picked.swap_remove(0)) } else { Event::Files(picked) });
    }

    /// The system draws the title bar, with its own theme unless told otherwise.
    #[cfg(not(target_os = "android"))]
    fn paint_title(&self) {
        use slint::winit_030::{WinitWindowAccessor, winit::window};
        let theme = if Theme::get(&self.window).get_dark() { window::Theme::Dark } else { window::Theme::Light };
        self.window.window().with_winit_window(|window| window.set_theme(Some(theme)));
    }

    /// The window tells each file apart, so this waits for all of them.
    #[cfg(not(target_os = "android"))]
    fn dropped(&mut self, path: std::path::PathBuf) {
        self.falling.push(platform::picked(path));
        self.landing.start(TimerMode::SingleShot, Duration::from_millis(60), || with(App::landed));
    }

    /// A tool has at most one place for files, so it does not matter where they fall.
    #[cfg(not(target_os = "android"))]
    fn landed(&mut self) {
        let picked = std::mem::take(&mut self.falling);
        let place = self.screen.view.items().find(|item| item.kind == tools_core::ui::Kind::FileDrop).map(|item| (item.id.clone(), item.pick));
        if let Some((id, pick)) = place {
            self.deliver(&id, pick, picked);
        }
    }

    /// Shows the result of an action, for a moment, in its button.
    fn report(&mut self, key: &str, result: Result<&str, &str>) {
        let global = ui::App::get(&self.window);
        let (Ok(text) | Err(text)) = result;
        global.set_feedback_ok(result.is_ok());
        global.set_feedback_text(text.into());
        global.set_feedback_key(key.into());
        let time = Duration::from_millis(if result.is_ok() { 1400 } else { 4000 });
        let window = self.window.as_weak();
        self.feedback.start(TimerMode::SingleShot, time, move || {
            if let Some(window) = window.upgrade() {
                ui::App::get(&window).set_feedback_key(SharedString::default());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::is_enter;

    #[test]
    fn recognizes_enter() {
        assert!(is_enter("", "\n") && is_enter("añb", "añ\nb") && is_enter("a\nb", "a\n\nb") && is_enter("ab", "ab\n"));
        assert!(!is_enter("ab", "ab") && !is_enter("ab", "abc") && !is_enter("ab", "a\nbc") && !is_enter("ab\n", "ab") && !is_enter("ab", "x\ny"));
    }
}
