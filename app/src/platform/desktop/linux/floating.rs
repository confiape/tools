//! A small window without borders that goes through X11 even on Wayland, where a program
//! can neither choose the place of its windows nor keep them over the others. The window
//! library works with only one of both in each process, so this one is made here: Slint
//! draws it in memory, and what changes goes to the X server, or to the one that Wayland
//! desktops keep for old programs.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use i_slint_core::InternalToken;
use i_slint_core::platform::{Clipboard, Platform, WindowAdapter, WindowEvent};
use i_slint_core::renderer::Renderer;
use i_slint_core::window::{WindowAdapterInternal, WindowProperties};
use slint::platform::PointerEventButton;
use slint::winit_030::winit::event_loop::EventLoop;
use slint::winit_030::winit::platform::x11::{EventLoopBuilderExtX11, WindowAttributesExtX11, WindowType};
use slint::platform::software_renderer::{PremultipliedRgbaColor, RepaintBufferType, SoftwareRenderer, TargetPixel};
use slint::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, PlatformError, Timer, Window, WindowPosition, WindowSize};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, ImageFormat, KeyButMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::panel;
use crate::platform::Area;
use crate::platform::signal::{self, Signal};

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        CLIPBOARD, TARGETS, WM_PROTOCOLS, WM_DELETE_WINDOW, UTF8_STRING, _MOTIF_WM_HINTS, _NET_WM_NAME, _NET_WM_PID,
        _NET_WM_STATE, _NET_WM_STATE_ABOVE, _NET_WM_STATE_STICKY, _NET_WM_STATE_SKIP_TASKBAR, _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_DESKTOP, _NET_WM_WINDOW_TYPE, _NET_WM_WINDOW_TYPE_UTILITY, _NET_WM_WINDOW_TYPE_DOCK, _NET_WM_MOVERESIZE, _NET_WORKAREA, _NET_DESKTOP_GEOMETRY,
        _NET_CURRENT_DESKTOP, _NET_WM_STRUT, _NET_WM_STRUT_PARTIAL,
    }
}

/// The platform of the window library, except for the windows that ask to float.
struct Desktop(i_slint_backend_winit::Backend);

thread_local! {
    static IS_NEXT: Cell<bool> = const { Cell::new(false) };
    static CURRENT: RefCell<Weak<Floating>> = const { RefCell::new(Weak::new()) };
}

/// Before the first window.
pub fn prepare() -> Result<(), PlatformError> {
    let mut events = EventLoop::with_user_event();
    if panel::is_panel() {
        events.with_x11();
    }
    let backend = i_slint_backend_winit::Backend::builder().with_event_loop_builder(events).with_window_attributes_hook(|window| if panel::is_panel() { window.with_x11_window_type(vec![WindowType::Dock]) } else { window });
    slint::platform::set_platform(Box::new(Desktop(backend.build()?))).map_err(|error| PlatformError::Other(error.to_string()))?;
    // Desktops look for the icon and the name with it.
    slint::set_xdg_app_id(super::APPLICATION)
}

/// Creates a window that floats, or a normal one without an X server.
pub fn create<T>(new: impl FnOnce() -> T) -> T {
    IS_NEXT.set(true);
    let window = new();
    IS_NEXT.set(false);
    window
}

impl Platform for Desktop {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        if IS_NEXT.take() {
            match Floating::new() {
                Ok(window) => return Ok(window),
                Err(error) => eprintln!("tools-slint: no floating window: {error}"),
            }
        }
        self.0.create_window_adapter()
    }
    fn run_event_loop(&self) -> Result<(), PlatformError> {
        self.0.run_event_loop()
    }
    fn process_events(&self, timeout: Option<Duration>, token: InternalToken) -> Result<std::ops::ControlFlow<()>, PlatformError> {
        self.0.process_events(timeout, token)
    }
    fn bind_context(&self, context: i_slint_core::SlintContextWeak, token: InternalToken) {
        self.0.bind_context(context, token);
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn i_slint_core::platform::EventLoopProxy>> {
        self.0.new_event_loop_proxy()
    }
    fn duration_since_start(&self) -> Duration {
        self.0.duration_since_start()
    }
    fn click_interval(&self) -> Duration {
        self.0.click_interval()
    }
    fn cursor_flash_cycle(&self) -> Duration {
        self.0.cursor_flash_cycle()
    }
    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        self.0.set_clipboard_text(text, clipboard);
    }
    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        self.0.clipboard_text(clipboard)
    }
    fn debug_log(&self, arguments: std::fmt::Arguments) {
        self.0.debug_log(arguments);
    }
    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        self.0.open_url(url)
    }
}

/// As the X server wants it: blue, green, red and nothing.
#[derive(Clone, Copy, Default)]
struct Pixel([u8; 4]);

impl TargetPixel for Pixel {
    fn blend(&mut self, color: PremultipliedRgbaColor) {
        let left = 255 - u16::from(color.alpha);
        for (own, new) in self.0.iter_mut().zip([color.blue, color.green, color.red]) {
            *own = (u16::from(*own) * left / 255) as u8 + new;
        }
    }
    fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self([blue, green, red, 255])
    }
}

type X = Result<(), Box<dyn std::error::Error>>;

struct Floating {
    window: Window,
    renderer: SoftwareRenderer,
    connection: Arc<RustConnection>,
    atoms: Atoms,
    root: u32,
    depth: u8,
    /// While it is on the screen.
    id: Cell<Option<u32>>,
    gc: OnceCell<u32>,
    pixels: RefCell<Vec<Pixel>>,
    size: Cell<PhysicalSize>,
    place: Cell<PhysicalPosition>,
    is_above: Cell<bool>,
    is_drawing: Cell<bool>,
    /// Of the pointer in the screen, for the desktop to move the window.
    pointer: Cell<(i16, i16)>,
    /// What other programs can paste.
    copied: RefCell<String>,
}

fn is_little() -> bool {
    cfg!(target_endian = "little")
}

/// The desktop tells how large things are as the resolution of the letters.
pub fn scale_of(connection: &RustConnection) -> Option<f32> {
    let base = x11rb::resource_manager::new_from_resource_manager(connection).ok().flatten();
    let dots = base.and_then(|base| base.get_value::<f32>("Xft.dpi", "").ok().flatten());
    dots.map(|dots| (dots / 96.0).clamp(0.5, 4.0))
}

impl Floating {
    fn new() -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        let (connection, screen) = RustConnection::connect(None)?;
        let (root, depth) = (connection.setup().roots[screen].root, connection.setup().roots[screen].root_depth);
        if depth < 24 || !is_little() {
            return Err("unknown kind of screen".into());
        }
        let atoms = Atoms::new(&connection)?.reply()?;
        connection.prefetch_maximum_request_bytes();
        let scale = scale_of(&connection).unwrap_or(1.0);
        let floating = Rc::new_cyclic(|own: &Weak<Self>| Self {
            window: Window::new(own.clone()),
            renderer: SoftwareRenderer::new_with_repaint_buffer_type(RepaintBufferType::ReusedBuffer),
            connection: Arc::new(connection),
            atoms,
            root,
            depth,
            id: Cell::default(),
            gc: OnceCell::new(),
            pixels: RefCell::default(),
            size: Cell::default(),
            place: Cell::default(),
            is_above: Cell::default(),
            is_drawing: Cell::default(),
            pointer: Cell::default(),
            copied: RefCell::default(),
        });
        floating.window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        CURRENT.set(Rc::downgrade(&floating));
        Ok(floating)
    }

    fn open(&self) -> X {
        let (size, place, atoms, connection) = (self.size.get(), self.place.get(), &self.atoms, &*self.connection);
        let id = connection.generate_id()?;
        let events = EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW;
        let aux = CreateWindowAux::new().event_mask(events);
        connection.create_window(self.depth, id, self.root, place.x as i16, place.y as i16, size.width.max(1) as u16, size.height.max(1) as u16, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
        let set = |property, kind: AtomEnum, values: &[u32]| connection.change_property32(PropMode::REPLACE, id, property, kind, values).map(drop);
        connection.change_property8(PropMode::REPLACE, id, atoms._NET_WM_NAME, atoms.UTF8_STRING, "Tools: miniventana".as_bytes())?;
        connection.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, b"Tools: miniventana")?;
        connection.change_property8(PropMode::REPLACE, id, AtomEnum::WM_CLASS, AtomEnum::STRING, b"tools-slint\0tools-slint\0")?;
        set(atoms.WM_PROTOCOLS, AtomEnum::ATOM, &[atoms.WM_DELETE_WINDOW])?;
        set(atoms._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
        set(atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[atoms._NET_WM_WINDOW_TYPE_UTILITY])?;
        // On all the workspaces.
        set(atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[u32::MAX])?;
        let above = if self.is_above.get() { atoms._NET_WM_STATE_ABOVE } else { atoms._NET_WM_STATE_STICKY };
        set(atoms._NET_WM_STATE, AtomEnum::ATOM, &[atoms._NET_WM_STATE_STICKY, atoms._NET_WM_STATE_SKIP_TASKBAR, atoms._NET_WM_STATE_SKIP_PAGER, above])?;
        // Without the borders of the desktop.
        let motif = [2, 0, 0, 0, 0];
        connection.change_property32(PropMode::REPLACE, id, atoms._MOTIF_WM_HINTS, atoms._MOTIF_WM_HINTS, &motif)?;
        // It never takes the keyboard from what the user is doing.
        set(AtomEnum::WM_HINTS.into(), AtomEnum::WM_HINTS, &[1, 0, 0, 0, 0, 0, 0, 0, 0])?;
        self.id.set(Some(id));
        self.hint_size()?;
        if self.gc.get().is_none() {
            let gc = connection.generate_id()?;
            connection.create_gc(gc, id, &CreateGCAux::new())?;
            let _ = self.gc.set(gc);
        }
        connection.map_window(id)?;
        connection.flush()?;
        let connection = self.connection.clone();
        std::thread::Builder::new().name("floating".into()).spawn(move || listen(&connection, id))?;
        self.request_redraw();
        Ok(())
    }

    /// The place was chosen by the user, and the size is always the one of the content.
    fn hint_size(&self) -> X {
        let Some(id) = self.id.get() else { return Ok(()) };
        let (size, place) = (self.size.get(), self.place.get());
        let hints = x11rb::properties::WmSizeHints {
            position: Some((x11rb::properties::WmSizeHintsSpecification::UserSpecified, place.x, place.y)),
            min_size: Some((size.width as i32, size.height as i32)),
            max_size: Some((size.width as i32, size.height as i32)),
            ..Default::default()
        };
        hints.set_normal_hints(&*self.connection, id)?;
        Ok(())
    }

    fn configure(&self) -> X {
        let Some(id) = self.id.get() else { return Ok(()) };
        self.hint_size()?;
        let (size, place) = (self.size.get(), self.place.get());
        self.connection.configure_window(id, &ConfigureWindowAux::new().x(place.x).y(place.y).width(size.width.max(1)).height(size.height.max(1)))?;
        self.connection.flush()?;
        Ok(())
    }

    fn close(&self) {
        if let Some(id) = self.id.take() {
            // Its thread ends when it hears it.
            let _ = self.connection.destroy_window(id);
            let _ = self.connection.flush();
        }
    }

    fn draw(&self) -> X {
        self.is_drawing.set(false);
        if self.id.get().is_none() {
            return Ok(());
        }
        let size = self.size.get();
        let mut pixels = self.pixels.borrow_mut();
        if pixels.len() != (size.width * size.height) as usize {
            *pixels = vec![Pixel::default(); (size.width * size.height) as usize];
            self.renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
        }
        let changed = self.renderer.render(&mut pixels, size.width as usize);
        self.renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        drop(pixels);
        for (place, size) in changed.iter() {
            self.put(place, size)?;
        }
        self.connection.flush()?;
        Ok(())
    }

    /// Sends a part of the window to the screen.
    fn put(&self, place: PhysicalPosition, size: PhysicalSize) -> X {
        let (Some(id), Some(&gc)) = (self.id.get(), self.gc.get()) else { return Ok(()) };
        let whole = self.size.get();
        let (left, top) = (place.x.max(0) as u32, place.y.max(0) as u32);
        let (width, bottom) = (size.width.min(whole.width.saturating_sub(left)), (top + size.height).min(whole.height));
        let pixels = self.pixels.borrow();
        if width == 0 || pixels.len() != (whole.width * whole.height) as usize {
            return Ok(());
        }
        let rows = ((self.connection.maximum_request_bytes() - 64) / (width as usize * 4)).clamp(1, 128);
        let lines: Vec<u32> = (top..bottom).collect();
        for lines in lines.chunks(rows) {
            let part: Vec<u8> = lines.iter().flat_map(|line| &pixels[(line * whole.width + left) as usize..][..width as usize]).flat_map(|pixel| pixel.0).collect();
            self.connection.put_image(ImageFormat::Z_PIXMAP, id, gc, width as u16, lines.len() as u16, left as i16, lines[0] as i16, 0, self.depth, &part)?;
        }
        Ok(())
    }

    fn tell(&self, event: WindowEvent) {
        self.window.dispatch_event(event);
    }

    fn hear(&self, event: Event) -> X {
        let scale = self.window.scale_factor();
        let at = |x: i16, y: i16| LogicalPosition::new(f32::from(x) / scale, f32::from(y) / scale);
        match event {
            Event::Expose(area) => {
                self.put(PhysicalPosition::new(area.x.into(), area.y.into()), PhysicalSize::new(area.width.into(), area.height.into()))?;
                self.connection.flush()?;
            }
            Event::ConfigureNotify(_) => {
                // The coordinates of the event can be those inside a frame.
                if let Some(id) = self.id.get() {
                    let place = self.connection.translate_coordinates(id, self.root, 0, 0)?.reply()?;
                    self.place.set(PhysicalPosition::new(place.dst_x.into(), place.dst_y.into()));
                }
            }
            Event::ButtonPress(press) if press.detail == 1 => {
                self.pointer.set((press.root_x, press.root_y));
                self.tell(WindowEvent::PointerMoved { position: at(press.event_x, press.event_y) });
                self.tell(WindowEvent::PointerPressed { position: at(press.event_x, press.event_y), button: PointerEventButton::Left });
            }
            Event::ButtonRelease(release) if release.detail == 1 => {
                self.tell(WindowEvent::PointerReleased { position: at(release.event_x, release.event_y), button: PointerEventButton::Left });
                let PhysicalSize { width, height, .. } = self.size.get();
                if !(0..width as i32).contains(&release.event_x.into()) || !(0..height as i32).contains(&release.event_y.into()) {
                    self.tell(WindowEvent::PointerExited);
                }
            }
            Event::MotionNotify(motion) => {
                self.pointer.set((motion.root_x, motion.root_y));
                self.tell(WindowEvent::PointerMoved { position: at(motion.event_x, motion.event_y) });
            }
            Event::SelectionRequest(request) => self.give(request)?,
            Event::SelectionClear(_) => self.copied.borrow_mut().clear(),
            // While it drags, the pointer still belongs to the window.
            Event::LeaveNotify(leave) if !leave.state.contains(KeyButMask::BUTTON1) => self.tell(WindowEvent::PointerExited),
            Event::ClientMessage(message) if message.format == 32 && message.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW => self.tell(WindowEvent::CloseRequested),
            _ => {}
        }
        Ok(())
    }

    /// Wayland only takes a copy from the window with the keyboard, which this one never has.
    fn copy(&self, text: &str) -> X {
        let id = self.id.get().ok_or("closed")?;
        text.clone_into(&mut self.copied.borrow_mut());
        self.connection.set_selection_owner(id, self.atoms.CLIPBOARD, x11rb::CURRENT_TIME)?;
        self.connection.flush()?;
        Ok(())
    }

    /// Another program pastes.
    fn give(&self, request: SelectionRequestEvent) -> X {
        let (atoms, connection) = (&self.atoms, &*self.connection);
        let place = if request.property == x11rb::NONE { request.target } else { request.property };
        let copied = self.copied.borrow();
        let is_given = if request.target == atoms.TARGETS {
            connection.change_property32(PropMode::REPLACE, request.requestor, place, AtomEnum::ATOM, &[atoms.TARGETS, atoms.UTF8_STRING, AtomEnum::STRING.into()])?;
            true
        } else if (request.target == atoms.UTF8_STRING || request.target == u32::from(AtomEnum::STRING)) && !copied.is_empty() {
            connection.change_property8(PropMode::REPLACE, request.requestor, place, request.target, copied.as_bytes())?;
            true
        } else {
            false
        };
        let answer = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if is_given { place } else { x11rb::NONE },
        };
        connection.send_event(false, request.requestor, EventMask::NO_EVENT, answer)?;
        connection.flush()?;
        Ok(())
    }

    /// The desktop moves the window until the button is released, which only it hears.
    fn start_move(&self) -> X {
        const MOVE: u32 = 8;
        let Some(id) = self.id.get() else { return Ok(()) };
        let (x, y) = self.pointer.get();
        self.connection.ungrab_pointer(x11rb::CURRENT_TIME)?;
        let message = ClientMessageEvent::new(32, id, self.atoms._NET_WM_MOVERESIZE, [x as u32, y as u32, MOVE, 1, 1]);
        self.connection.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, message)?;
        self.connection.flush()?;
        Ok(())
    }

    fn set_above(&self, above: bool) -> X {
        if self.is_above.replace(above) == above {
            return Ok(());
        }
        if let Some(id) = self.id.get() {
            let message = ClientMessageEvent::new(32, id, self.atoms._NET_WM_STATE, [u32::from(above), self.atoms._NET_WM_STATE_ABOVE, 0, 1, 0]);
            self.connection.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, message)?;
            self.connection.flush()?;
        }
        Ok(())
    }

    /// Whether the desktop took note that it goes over the others. Sway and labwc do not.
    fn keeps_above(&self) -> Result<bool, Box<dyn std::error::Error>> {
        let Some(id) = self.id.get().filter(|_| self.is_above.get()) else { return Ok(true) };
        let states = self.connection.get_property(false, id, self.atoms._NET_WM_STATE, AtomEnum::ATOM, 0, 32)?.reply()?;
        Ok(states.value32().is_some_and(|mut states| states.any(|state| state == self.atoms._NET_WM_STATE_ABOVE)))
    }

    /// The parts of the screens that windows can use.
    fn areas(&self) -> Result<Vec<Area>, Box<dyn std::error::Error>> {
        let mut areas = monitors(&self.connection, self.root)?;
        // A single one for all the screens, so it only tells the edges of the desktop.
        if let Some(work) = work_area(&self.connection, self.root, &self.atoms)? {
            for area in &mut areas {
                *area = area.common(work).unwrap_or(*area);
            }
        }
        Ok(areas)
    }
}

/// The screens, the one of the user first.
pub fn monitors(connection: &RustConnection, root: u32) -> Result<Vec<Area>, Box<dyn std::error::Error>> {
    let mut monitors = connection.randr_get_monitors(root, true)?.reply()?.monitors;
    monitors.sort_by_key(|monitor| !monitor.primary);
    Ok(monitors.iter().map(|monitor| Area { x: monitor.x.into(), y: monitor.y.into(), width: monitor.width.into(), height: monitor.height.into() }).collect())
}

/// The part of the whole desktop without its bars, if it tells.
pub fn work_area(connection: &RustConnection, root: u32, atoms: &Atoms) -> Result<Option<Area>, Box<dyn std::error::Error>> {
    let numbers = |property, count| -> Result<Vec<u32>, Box<dyn std::error::Error>> {
        let answer = connection.get_property(false, root, property, AtomEnum::CARDINAL, 0, count)?.reply()?;
        Ok(answer.value32().map(Iterator::collect).unwrap_or_default())
    };
    let &[x, y, width, height] = &*numbers(atoms._NET_WORKAREA, 4)? else { return Ok(None) };
    // KDE tells both without the scale that its X programs have to apply.
    let whole = connection.get_geometry(root)?.reply()?.width;
    let scale = numbers(atoms._NET_DESKTOP_GEOMETRY, 2)?.first().map_or(1.0, |&told| (f64::from(whole) / f64::from(told.max(1))).max(1.0));
    let [x, y, width, height] = [x, y, width, height].map(|length| (f64::from(length) * scale) as i32);
    Ok(Some(Area { x, y, width, height }))
}

/// Tells, but does not end the program: the window can be opened again.
fn report(result: X) {
    if let Err(error) = result {
        eprintln!("tools-slint: floating window: {error}");
    }
}

/// Passes on the events until the window is gone.
fn listen(connection: &RustConnection, id: u32) {
    loop {
        match connection.wait_for_event() {
            Ok(Event::DestroyNotify(gone)) if gone.window == id => return,
            Ok(event) => {
                let told = slint::invoke_from_event_loop(move || {
                    // Not borrowed while Slint works, which can close the window.
                    let window = CURRENT.with_borrow(Weak::upgrade);
                    if let Some(window) = window.filter(|window| window.id.get() == Some(id)) {
                        report(window.hear(event));
                    }
                });
                if told.is_err() {
                    return;
                }
            }
            Err(_) => return signal::send(Signal::MiniLost),
        }
    }
}

/// None when the window is a normal one.
fn current() -> Option<Rc<Floating>> {
    CURRENT.with_borrow(Weak::upgrade)
}

pub fn is_free() -> bool {
    current().is_some()
}

/// It is ready since it was made, and has the same scale on all the screens.
pub fn prepare_window(_window: &Window, _size: impl Fn() -> Option<(f32, f32)> + 'static) {}

/// False when it has to be copied in the usual way.
pub fn copy(text: &str) -> bool {
    current().is_some_and(|window| window.copy(text).is_ok())
}

pub fn keeps_above() -> bool {
    current().is_none_or(|window| window.keeps_above().unwrap_or(true))
}

pub fn screens() -> Vec<Area> {
    current().and_then(|window| window.areas().ok()).unwrap_or_default()
}

/// The user can change the size of everything.
pub fn follow_scale() {
    if let Some(window) = current() {
        let scale = scale_of(&window.connection).unwrap_or(1.0);
        if (scale - window.window.scale_factor()).abs() > 0.01 {
            window.tell(WindowEvent::ScaleFactorChanged { scale_factor: scale });
            i_slint_core::window::WindowInner::from_pub(&window.window).update_window_properties();
        }
    }
}

impl Drop for Floating {
    fn drop(&mut self) {
        self.close();
    }
}

impl WindowAdapter for Floating {
    fn window(&self) -> &Window {
        &self.window
    }

    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }

    fn size(&self) -> PhysicalSize {
        self.size.get()
    }

    fn set_size(&self, size: WindowSize) {
        let size = size.to_physical(self.window.scale_factor());
        if self.size.replace(size) != size {
            report(self.configure());
            self.tell(WindowEvent::Resized { size: size.to_logical(self.window.scale_factor()) });
        }
    }

    fn position(&self) -> Option<PhysicalPosition> {
        Some(self.place.get())
    }

    fn set_position(&self, position: WindowPosition) {
        let place = position.to_physical(self.window.scale_factor());
        if self.place.replace(place) != place {
            report(self.configure());
        }
    }

    fn set_visible(&self, visible: bool) -> Result<(), PlatformError> {
        if !visible {
            self.close();
        } else if self.id.get().is_none() {
            self.open().map_err(|error| PlatformError::Other(error.to_string()))?;
        }
        Ok(())
    }

    fn request_redraw(&self) {
        if !self.is_drawing.replace(true) {
            // A little later, so that several changes are drawn at once.
            Timer::single_shot(Duration::from_millis(10), || {
                if let Some(window) = current() {
                    report(window.draw());
                }
            });
        }
    }

    /// The window is as large as its content.
    fn update_window_properties(&self, properties: WindowProperties<'_>) {
        let scale = self.window.scale_factor();
        let LogicalSize { width, height, .. } = properties.layout_constraints().preferred;
        self.set_size(PhysicalSize::new((width * scale).ceil() as u32, (height * scale).ceil() as u32).into());
        if let Some(window) = i_slint_core::window::WindowInner::from_pub(&self.window).window_item() {
            report(self.set_above(window.as_pin_ref().always_on_top()));
        }
    }

    fn internal(&self, _: InternalToken) -> Option<&dyn WindowAdapterInternal> {
        Some(self)
    }
}

impl WindowAdapterInternal for Floating {
    fn start_window_move(&self) {
        report(self.start_move());
        // The release of the button goes to the desktop.
        Timer::single_shot(Duration::ZERO, || {
            if let Some(window) = current() {
                window.tell(WindowEvent::PointerReleased { position: LogicalPosition::new(-1.0, -1.0), button: PointerEventButton::Left });
                window.tell(WindowEvent::PointerExited);
            }
        });
    }
}
