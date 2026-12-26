//! The real program: what goes to each output, and how it ends.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(arguments: &[&str], input: &[u8]) -> Output {
    // Nothing of a desktop, on any system.
    let mut program = Command::new(env!("CARGO_BIN_EXE_tools"));
    program.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env_remove("XDG_RUNTIME_DIR").env_remove("DBUS_SESSION_BUS_ADDRESS");
    let mut child = program.args(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // It ends without reading when the command line is wrong.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn check(arguments: &[&str], input: &[u8], code: i32, output: &str, error: &str) {
    let found = run(arguments, input);
    let (out, err) = (String::from_utf8(found.stdout).unwrap(), String::from_utf8(found.stderr).unwrap());
    assert_eq!((found.status.code(), out.as_str()), (Some(code), output), "{arguments:?}: {err}");
    assert!(if error.is_empty() { err.is_empty() } else { err.contains(error) }, "{arguments:?}: {err}");
}

#[test]
fn results_and_errors_go_apart() {
    check(&["json-pretty", "--mode", "minificar"], "{\"año\": 1}".as_bytes(), 0, "{\"año\":1}\n", "");
    check(&["json-pretty"], b"{", 1, "", "tools: Línea 1, columna 2: ");
    check(&["data-convert", "--to", "toml"], b"{\"a\": null}", 0, "", "tools: aviso: ");
    check(&["json-pretty", "--otra"], b"{}", 2, "", "tools: no existe la opción «--otra»\nPrueba «tools json-pretty --help».");
    check(&["json-pretty", "no-existe.json"], b"", 1, "", "tools: no se pudo leer «no-existe.json»: ");
    check(&["ping"], b"", 2, "", "solo en la ventana");
    check(&[], b"", 2, "", "Uso: tools HERRAMIENTA");
}

#[test]
fn reads_a_file() {
    let file = std::env::temp_dir().join(format!("tools-cli-{} ñ.csv", std::process::id()));
    std::fs::write(&file, "a\r\n1\r\n").unwrap();
    let found = run(&["csv-json", file.to_str().unwrap()], b"");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(String::from_utf8(found.stdout).unwrap(), "[\n  {\n    \"a\": 1\n  }\n]\n");
}

#[test]
fn bytes_are_not_changed() {
    let bytes: Vec<u8> = (0..=255).collect();
    let encoded = run(&["base64", "--mode", "archivo"], &bytes).stdout;
    assert_eq!(run(&["base64", "--mode", "decodificar"], &encoded).stdout, bytes);
}

#[test]
fn lists_the_tools_and_their_options() {
    let list = String::from_utf8(run(&["list"], b"").stdout).unwrap();
    for line in list.lines() {
        let help = run(&[line.split(' ').next().unwrap(), "--help"], b"");
        assert!(help.status.success() && help.stderr.is_empty() && String::from_utf8(help.stdout).unwrap().contains("Opciones:"), "{line}");
    }
    assert!(list.lines().count() > 10 && list.contains("json-pretty") && !list.contains("ping"));
}
