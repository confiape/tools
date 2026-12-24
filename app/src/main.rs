// No console window on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    if std::env::args_os().nth(1).is_some_and(|argument| argument == tools_core::files::worker::ARGUMENT) {
        tools_core::files::worker::main();
    }
    if let Err(error) = tools_slint::run() {
        eprintln!("tools-slint: {error}");
        std::process::exit(1);
    }
}
