//! Traductor: escucha lo que suena en el PC (inglés) y lo muestra en español, todo en local.

mod audio;
mod engine;
mod models;
mod save;
mod segment;
mod vulkan;
mod window;

use engine::Event;

const HELP: &str = "\
Traductor: subtítulos en español del audio en inglés que suena en el PC

Uso: traductor [opciones]
  --ligero              modelo de voz pequeño: menos memoria y menos precisión
  --cpu                 no usar la tarjeta gráfica
  --consola             sin ventana, solo texto
  --dispositivo NOMBRE  otra fuente de audio
  -v, --verbose         escribe también el inglés y el retraso
  -h, --help            esta ayuda";

#[derive(Default)]
pub struct Options {
    light: bool,
    cpu: bool,
    console: bool,
    device: Option<String>,
    verbose: bool,
    /// La pantalla Wayland original, para los programas que se abran desde aquí.
    wayland: Option<std::ffi::OsString>,
}

fn parse() -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ligero" => options.light = true,
            "--cpu" => options.cpu = true,
            "--consola" => options.console = true,
            "--dispositivo" => options.device = Some(args.next().ok_or("falta el nombre del dispositivo")?),
            "-v" | "--verbose" => options.verbose = true,
            "-h" | "--help" => {
                println!("{HELP}");
                std::process::exit(0);
            }
            _ => return Err(format!("opción desconocida: {arg}\n\n{HELP}")),
        }
    }
    Ok(options)
}

pub fn print(event: &Event) {
    match event {
        Event::Status(text) => println!("[estado] {text}"),
        Event::Progress(_) => {}
        Event::Partial { es } => println!("[parcial] {es}"),
        Event::Final { es, en, delay } => {
            println!("[final {:.2}s] EN: {en}\n              ES: {es}", delay.as_secs_f32())
        }
    }
}

fn main() {
    let mut options = parse().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    // Con muchos hilos, glibc guarda mucha memoria libre por hilo.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2)
    };
    whisper_rs::install_logging_hooks(); // silencia los registros de whisper.cpp

    if options.console {
        engine::run(options, |event| print(&event));
        std::process::exit(1);
    }
    // En Wayland una ventana no puede elegir su sitio en la pantalla; con XWayland, sí.
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
        options.wayland = std::env::var_os("WAYLAND_DISPLAY");
        // Aún no hay otros hilos que puedan estar leyendo el entorno.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
    if let Err(e) = window::run(options) {
        eprintln!("No se pudo abrir la ventana: {e:#}");
        std::process::exit(1);
    }
    // Sin esperar a los hilos, que pueden estar a mitad de una frase.
    unsafe { libc::_exit(0) }
}
