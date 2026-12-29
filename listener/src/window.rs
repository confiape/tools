//! La ventana con el historial, pegada al borde derecho y a toda la altura.

use std::ffi::OsString;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::dpi::PhysicalPosition;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::{ComponentHandle, Model, SharedString, VecModel};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};

use crate::engine::{self, Event};
use crate::save::Saver;
use crate::{Options, print};

slint::include_modules!();

pub fn run(options: Options) -> Result<()> {
    let window = MainWindow::new()?;
    window.set_entries(Rc::new(VecModel::<Entry>::default()).into());
    let saver = Arc::new(Mutex::new(Saver::new()?));
    connect(&window, &saver, options.wayland.clone());
    window.show()?;

    // La ventana del sistema existe un instante después de mostrarla.
    let weak = window.as_weak();
    slint::Timer::single_shot(Duration::from_millis(150), move || {
        if let Some(window) = weak.upgrade()
            && let Err(e) = dock_right(&window)
        {
            eprintln!("No pude colocar la ventana: {e:#}");
        }
    });

    let weak = window.as_weak();
    let verbose = options.verbose;
    std::thread::spawn(move || {
        engine::run(options, move |event| {
            if verbose {
                print(&event);
            }
            let saver = saver.clone();
            let _ = weak.upgrade_in_event_loop(move |window| {
                let (date, time) = now();
                if let Event::Final { es, en, .. } = &event {
                    report(&window, "guardar", saver.lock().unwrap().add(&date, &time, es, en));
                }
                apply(&window, event, &time);
            });
        })
    });
    window.run()?;
    Ok(())
}

/// Une los botones de guardar y limpiar con el archivo.
fn connect(window: &MainWindow, saver: &Arc<Mutex<Saver>>, wayland: Option<OsString>) {
    window.set_saving(saver.lock().unwrap().enabled());
    window.on_save_toggled({
        let (saver, weak) = (saver.clone(), window.as_weak());
        move |on| {
            let mut saver = saver.lock().unwrap();
            let result = saver.set_enabled(on);
            if let Some(window) = weak.upgrade() {
                // El interruptor muestra siempre lo que de verdad está pasando.
                window.set_saving(saver.enabled());
                report(&window, "cambiar el guardado", result);
            }
        }
    });
    window.on_open_folder({
        let (saver, weak) = (saver.clone(), window.as_weak());
        move || {
            let result = saver.lock().unwrap().open_folder(wayland.as_ref());
            if let Some(window) = weak.upgrade() {
                report(&window, "abrir la carpeta", result);
            }
        }
    });
    window.on_clear({
        let (saver, weak) = (saver.clone(), window.as_weak());
        move || {
            let Some(window) = weak.upgrade() else { return };
            let mut saver = saver.lock().unwrap();
            if let Some(name) = saver.current_name() {
                window.set_file_name(name.into());
                window.set_naming(true);
            } else {
                report(&window, "limpiar", saver.finish(None));
                clear(&window);
            }
        }
    });
    window.on_name_accepted({
        let (saver, weak) = (saver.clone(), window.as_weak());
        move |name| {
            let Some(window) = weak.upgrade() else { return };
            let result = saver.lock().unwrap().finish(Some(&name));
            window.set_naming(false);
            // Si no se pudo guardar con ese nombre, no se borra nada.
            if result.is_ok() {
                clear(&window);
            }
            report(&window, "guardar con ese nombre", result);
        }
    });
    window.on_discarded({
        let (saver, weak) = (saver.clone(), window.as_weak());
        move || {
            let Some(window) = weak.upgrade() else { return };
            let result = saver.lock().unwrap().discard();
            window.set_naming(false);
            if result.is_ok() {
                clear(&window);
            }
            report(&window, "descartar", result);
        }
    });
}

fn clear(window: &MainWindow) {
    if let Some(entries) = window.get_entries().as_any().downcast_ref::<VecModel<Entry>>() {
        entries.set_vec(Vec::new());
    }
    window.invoke_go_to_end();
}

fn report(window: &MainWindow, action: &str, result: Result<()>) {
    if let Err(e) = result {
        window.set_status(format!("No se pudo {action}: {e:#}").into());
    }
}

fn apply(window: &MainWindow, event: Event, time: &str) {
    match event {
        Event::Status(text) => window.set_status(text.into()),
        Event::Progress(value) => window.set_progress(value.unwrap_or(-1.0)),
        Event::Partial { es } => window.set_partial(es.into()),
        Event::Final { es, en, .. } => {
            window.set_partial(SharedString::new());
            if es.is_empty() {
                return;
            }
            let entries = window.get_entries();
            if let Some(entries) = entries.as_any().downcast_ref::<VecModel<Entry>>() {
                entries.push(Entry { time: time.into(), es: es.into(), en: en.into() });
            }
        }
    }
}

/// Fecha y hora locales.
fn now() -> (String, String) {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        (
            format!("{}-{:02}-{:02}", t.tm_year + 1900, t.tm_mon + 1, t.tm_mday),
            format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec),
        )
    }
}

fn dock_right(window: &MainWindow) -> Result<()> {
    let id = window.window().with_winit_window(|w| {
        if let Some(monitor) = w.primary_monitor().or_else(|| w.current_monitor()) {
            let right = monitor.position().x + monitor.size().width as i32;
            let x = right - w.outer_size().width as i32;
            w.set_outer_position(PhysicalPosition::new(x, monitor.position().y));
        }
        match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(h) => Some(h.window as u32),
            RawWindowHandle::Xcb(h) => Some(h.window.get()),
            _ => None,
        }
    });
    let Some(Some(id)) = id else { return Ok(()) };

    // Maximizar solo en vertical: el escritorio descuenta sus barras.
    let (conn, screen) = x11rb::connect(None)?;
    let atom = |name: &str| -> Result<u32> { Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let data = [1, atom("_NET_WM_STATE_MAXIMIZED_VERT")?, AtomEnum::NONE.into(), 1, 0];
    let message = ClientMessageEvent::new(32, id, atom("_NET_WM_STATE")?, data);
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    conn.send_event(false, conn.setup().roots[screen].root, mask, message)?.check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
    use slint::{LogicalPosition, PhysicalSize, Rgb8Pixel, SharedPixelBuffer};

    use super::*;

    const SIZE: PhysicalSize = PhysicalSize { width: 440, height: 1000 };

    struct Memory(Rc<MinimalSoftwareWindow>, Instant);

    impl Platform for Memory {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
        fn duration_since_start(&self) -> Duration {
            self.1.elapsed()
        }
    }

    /// Deja pasar el tiempo dibujando, y devuelve lo que se ve.
    fn draw(window: &MinimalSoftwareWindow, ms: u64) -> SharedPixelBuffer<Rgb8Pixel> {
        let mut pixels = SharedPixelBuffer::new(SIZE.width, SIZE.height);
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            slint::platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(pixels.make_mut_slice(), SIZE.width as usize);
            });
            std::thread::sleep(Duration::from_millis(10));
        }
        pixels
    }

    /// Solo el texto: la barra de desplazamiento se encoge con cada frase.
    fn text(pixels: &SharedPixelBuffer<Rgb8Pixel>) -> Vec<Rgb8Pixel> {
        pixels.as_slice().chunks(SIZE.width as usize).flat_map(|row| &row[..415]).copied().collect()
    }

    fn save(name: &str, pixels: &SharedPixelBuffer<Rgb8Pixel>) {
        if let Ok(dir) = std::env::var("GUARDAR_CAPTURAS") {
            let mut ppm = format!("P6 {} {} 255\n", SIZE.width, SIZE.height).into_bytes();
            ppm.extend_from_slice(pixels.as_bytes());
            std::fs::write(format!("{dir}/{name}.ppm"), ppm).unwrap();
        }
    }

    fn say(ui: &MainWindow, n: usize) {
        let es = format!("Frase número {n}. {}", "Un texto de largo variable. ".repeat(n % 7));
        apply(ui, Event::Final { es, en: format!("Sentence {n}"), delay: Duration::ZERO }, "10:20:30");
    }

    /// Necesita las fuentes del sistema.
    #[test]
    fn history_follows_the_end_until_scrolled_up() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Memory(window.clone(), Instant::now()))).unwrap();
        let ui = MainWindow::new().unwrap();
        ui.set_entries(Rc::new(VecModel::<Entry>::default()).into());
        ui.show().unwrap();
        window.set_size(SIZE);

        for n in 0..600 {
            say(&ui, n);
            if n % 100 == 0 {
                draw(&window, 30);
            }
        }
        let end = draw(&window, 600);
        assert!(ui.get_follow());
        assert!(text(&end) == text(&draw(&window, 200)), "se queda quieta al final");
        say(&ui, 600);
        let newer = draw(&window, 600);
        save("final", &newer);
        assert!(text(&end) != text(&newer), "sigue a la frase nueva");

        let position = LogicalPosition::new(200.0, 400.0);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: 900.0 });
        let above = draw(&window, 600);
        assert!(!ui.get_follow());
        say(&ui, 601);
        let still = draw(&window, 600);
        save("arriba", &above);
        save("quieta", &still);
        assert!(text(&above) == text(&still), "no salta mientras se lee lo anterior");

        // "Ir a lo último".
        let position = LogicalPosition::new(220.0, 895.0);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
            WindowEvent::PointerReleased { position, button: PointerEventButton::Left },
        ] {
            window.dispatch_event(event);
        }
        let back = draw(&window, 600);
        save("vuelta", &back);
        assert!(ui.get_follow(), "el botón vuelve al final");

        let base = std::env::temp_dir().join(format!("traductor-ventana-{}", std::process::id()));
        let saver = Arc::new(Mutex::new(Saver::at(base.join("docs"), base.join("no-guardar"))));
        connect(&ui, &saver, None);
        let click = |x: f32, y: f32| {
            let position = LogicalPosition::new(x, y);
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
                WindowEvent::PointerReleased { position, button: PointerEventButton::Left },
            ] {
                window.dispatch_event(event);
            }
            draw(&window, 100)
        };
        let key = |text: SharedString| {
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text });
        };
        const CLEAR: f32 = 285.0;
        const ROW: f32 = 64.0;

        click(25.0, ROW);
        assert!(!saver.lock().unwrap().enabled());
        click(25.0, ROW);
        assert!(saver.lock().unwrap().enabled());

        // Guardando: pide el nombre, con la fecha ya puesta.
        saver.lock().unwrap().add("2026-12-28", "10:20:30", "Hola", "Hello").unwrap();
        save("nombre", &click(CLEAR, ROW));
        assert!(ui.get_naming());
        key(slint::platform::Key::Escape.into());
        draw(&window, 100);
        assert!(!ui.get_naming() && ui.get_entries().row_count() == 602, "Esc no borra nada");
        click(CLEAR, ROW);
        " clase".chars().for_each(|c| key(c.into()));
        save("escrito", &draw(&window, 100));
        key(slint::platform::Key::Return.into());
        save("limpia", &draw(&window, 100));
        assert!(!ui.get_naming());
        assert_eq!(ui.get_entries().row_count(), 0);
        assert!(base.join("docs/2026-12-28 10-20-30 clase.txt").exists());

        // Descartar borra solo el archivo de esta sesión.
        say(&ui, 1);
        saver.lock().unwrap().add("2026-12-28", "10:30:00", "Hola", "Hello").unwrap();
        click(CLEAR, ROW);
        assert!(ui.get_naming());
        save("descartada", &click(80.0, 536.0));
        assert!(!ui.get_naming());
        assert_eq!(ui.get_entries().row_count(), 0);
        let left: Vec<_> =
            std::fs::read_dir(base.join("docs")).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left, ["2026-12-28 10-20-30 clase.txt"]);

        // Sin nada guardado: limpia sin preguntar.
        say(&ui, 1);
        click(CLEAR, ROW);
        assert!(!ui.get_naming());
        assert_eq!(ui.get_entries().row_count(), 0);
        std::fs::remove_dir_all(base).unwrap();
    }
}
