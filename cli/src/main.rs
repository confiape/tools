//! `tools`: the tools of text, data and encoding for the terminal. See `tools_core::terminal`.

use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

use tools_core::terminal::{self, Command};

/// The tool did not give a result.
const FAILED: u8 = 1;
/// The command line is wrong.
const MISUSED: u8 = 2;

const USAGE: &str = "\
Uso: tools HERRAMIENTA [opciones] [ARCHIVO]
     tools list                  las herramientas que hay
     tools HERRAMIENTA --help    sus opciones y sus valores

El resultado sale por la salida estándar, y los errores y avisos por la de errores.
Termina con 0 si todo va bien, 1 si la herramienta falla y 2 si la orden está mal escrita.
";

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let Some(name) = arguments.next() else {
        say(USAGE.trim_end());
        return ExitCode::from(MISUSED);
    };
    match name.to_string_lossy().as_ref() {
        "list" => alone(arguments.next(), &list()),
        "help" | "--help" | "-h" => alone(arguments.next(), USAGE),
        "--version" | "-V" => alone(arguments.next(), concat!("tools ", env!("CARGO_PKG_VERSION"), "\n")),
        id => run(id, arguments),
    }
}

fn list() -> String {
    let width = terminal::TOOLS.iter().map(|known| known.tool.id.len()).max().unwrap_or(0);
    terminal::TOOLS.iter().map(|known| format!("{:<width$}  {}\n", known.tool.id, known.tool.description)).collect()
}

/// For the orders that take nothing more.
fn alone(extra: Option<OsString>, text: &str) -> ExitCode {
    match extra {
        Some(extra) => misused(&format!("sobra «{}»", extra.display()), "tools --help"),
        None => print(text.as_bytes()),
    }
}

fn run(id: &str, arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let Some(tool) = terminal::find(id) else {
        return misused(&if id.starts_with('-') { format!("no existe la opción «{id}»") } else { terminal::missing(id) }, "tools --help");
    };
    let session = match tool.parse(arguments) {
        Ok(Command::Help) => return print(tool.help().as_bytes()),
        Ok(Command::Run(request)) => tool.prepare(request),
        Err(error) => Err(error),
    };
    let session = match session {
        Ok(session) => session,
        Err(error) => return misused(&error, &format!("tools {id} --help")),
    };
    let mut contents = Vec::new();
    for file in session.files() {
        match read(file) {
            Ok(bytes) => contents.push(bytes),
            Err(error) => {
                say(&format!("tools: no se pudo leer «{}»: {error}", file.display()));
                return ExitCode::from(FAILED);
            }
        }
    }
    let outcome = session.finish(contents);
    outcome.messages.iter().for_each(|message| say(&format!("tools: {message}")));
    match outcome.output {
        Some(output) => print(&output),
        None => ExitCode::from(FAILED),
    }
}

fn read(file: &OsStr) -> io::Result<Vec<u8>> {
    if file != "-" {
        return std::fs::read(file);
    }
    let mut input = io::stdin().lock();
    if input.is_terminal() {
        say(if cfg!(windows) { "Escribe la entrada y termina con Ctrl+Z e Intro." } else { "Escribe la entrada y termina con Ctrl+D." });
    }
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn print(output: &[u8]) -> ExitCode {
    let mut out = io::stdout().lock();
    match out.write_all(output).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever was reading had enough, as in `tools list | head -1`.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::from(FAILED),
        Err(error) => {
            say(&format!("tools: no se pudo escribir el resultado: {error}"));
            ExitCode::from(FAILED)
        }
    }
}

/// `eprintln!` would stop the program if nobody can read it.
fn say(text: &str) {
    let _ = writeln!(io::stderr(), "{text}");
}

fn misused(error: &str, help: &str) -> ExitCode {
    say(&format!("tools: {error}\nPrueba «{help}»."));
    ExitCode::from(MISUSED)
}
