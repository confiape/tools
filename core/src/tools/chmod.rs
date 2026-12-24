use std::sync::LazyLock;

use regex::Regex;

use crate::ui::{Cell, Ui};
use crate::{Error, Result, js};

const SETUID: u32 = 0o4000;
const SETGID: u32 = 0o2000;
const STICKY: u32 = 0o1000;

/// Shift, special bit and its letter, in the order used by ls: owner, group, others.
const CLASSES: [(&str, u32, u32, char); 3] = [("Propietario", 6, SETUID, 's'), ("Grupo", 3, SETGID, 's'), ("Otros", 0, STICKY, 't')];
const PERMISSIONS: [(&str, u32); 3] = [("Leer", 4), ("Escribir", 2), ("Ejecutar", 1)];

pub fn to_octal(mode: u32) -> String {
    format!("{mode:03o}")
}

pub fn parse_octal(input: &str) -> Result<u32> {
    let text = js::trim(input);
    let text = text.strip_prefix("0o").or(text.strip_prefix("0O")).unwrap_or(text);
    let valid = matches!(text.len(), 3 | 4) && text.bytes().all(|b| matches!(b, b'0'..=b'7'));
    let mode = if valid { u32::from_str_radix(text, 8).ok() } else { None };
    mode.ok_or_else(|| Error::new("Usa 3 o 4 dígitos del 0 al 7, por ejemplo 755 o 4755"))
}

pub fn to_symbolic(mode: u32) -> String {
    let mut out = String::new();
    for (_, shift, special, letter) in CLASSES {
        let bits = mode >> shift;
        let execute = bits & 1 > 0;
        out.push(if bits & 4 > 0 { 'r' } else { '-' });
        out.push(if bits & 2 > 0 { 'w' } else { '-' });
        out.push(match (mode & special > 0, execute) {
            (true, true) => letter,
            (true, false) => letter.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    out
}

/// Accepts "rwxr-xr-x" and the 10-character form of ls, "-rwxr-xr-x".
pub fn parse_symbolic(input: &str) -> Result<u32> {
    static SYMBOLIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-dlbcps]?((?:[r-][w-][xsS-]){2}[r-][w-][xtT-])[.+@]?$").unwrap());
    let found = SYMBOLIC.captures(js::trim(input));
    let found = found.ok_or_else(|| Error::new("Usa 9 caracteres como rwxr-xr-x (s o S para setuid y setgid, t o T para sticky)"))?;
    let chars = found[1].as_bytes();
    Ok(CLASSES.into_iter().enumerate().fold(0, |mode, (i, (_, shift, special, _))| {
        let last = chars[i * 3 + 2];
        let bits = u32::from(chars[i * 3] == b'r') * 4 + u32::from(chars[i * 3 + 1] == b'w') * 2 + u32::from(b"xst".contains(&last));
        mode | bits << shift | if b"sStT".contains(&last) { special } else { 0 }
    }))
}

struct State {
    mode: u32,
    /// Field being typed, kept as written until another control changes the mode.
    draft: Option<(&'static str, Option<Error>)>,
}

pub fn show(ui: &mut Ui) {
    let mut state = ui.state::<Option<State>>().unwrap_or(State { mode: 0o755, draft: None });
    if let Some(bit) = ui.clicked_with("bit:").and_then(|bit| bit.parse::<u32>().ok()) {
        state = State { mode: state.mode ^ bit, draft: None };
    }
    for (name, bit) in [("setuid", SETUID), ("setgid", SETGID), ("sticky", STICKY)] {
        if ui.changed(name) {
            state = State { mode: if ui.is_checked(name) { state.mode | bit } else { state.mode & !bit }, draft: None };
        }
    }
    for (id, parse) in [("octal", parse_octal as fn(&str) -> Result<u32>), ("symbolic", parse_symbolic)] {
        if let Some(text) = ui.typed(id) {
            let parsed = parse(text);
            if let Ok(mode) = parsed {
                state.mode = mode;
            }
            state.draft = Some((id, parsed.err()));
        }
    }

    let header = ["", PERMISSIONS[0].0, PERMISSIONS[1].0, PERMISSIONS[2].0];
    let rows = CLASSES.into_iter().map(|(class, shift, ..)| {
        let checks = PERMISSIONS.into_iter().map(|(name, bit)| Cell::check(format!("bit:{}", bit << shift), format!("{class}: {name}"), state.mode & bit << shift > 0));
        std::iter::once(Cell::bold(class)).chain(checks).collect::<Vec<_>>().into()
    });
    let rows = rows.collect();
    ui.table("permissions", &header, &[110.0, 80.0, 80.0, 80.0], rows);
    ui.flow(|ui| {
        for (name, bit) in [("setuid", SETUID), ("setgid", SETGID), ("sticky", STICKY)] {
            ui.set_check(name, state.mode & bit > 0);
            ui.check(name, name, false);
        }
    });
    for (id, label, text) in [("octal", "Octal", to_octal(state.mode)), ("symbolic", "Simbólico", to_symbolic(state.mode))] {
        let typing = state.draft.as_ref().filter(|(field, _)| *field == id);
        if typing.is_none() && *ui.text(id) != *text {
            ui.set_text(id, &text);
        }
        ui.field(id, label, typing.and_then(|(_, error)| error.as_ref()));
    }
    let command = format!("chmod {} archivo", to_octal(state.mode));
    if *ui.text("command") != *command {
        ui.set_text("command", &command);
    }
    ui.field("command", "Comando", None).readonly = true;
    ui.keep(Some(state));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    #[test]
    fn converts_modes() {
        for (mode, octal, symbolic) in [
            (0o755, "755", "rwxr-xr-x"),
            (0o644, "644", "rw-r--r--"),
            (0o000, "000", "---------"),
            (0o007, "007", "------rwx"),
            (SETUID | 0o755, "4755", "rwsr-xr-x"),
            (SETUID | 0o644, "4644", "rwSr--r--"),
            (SETGID | 0o775, "2775", "rwxrwsr-x"),
            (SETGID | 0o745, "2745", "rwxr-Sr-x"),
            (STICKY | 0o777, "1777", "rwxrwxrwt"),
            (STICKY | 0o776, "1776", "rwxrwxrwT"),
            (0o7777, "7777", "rwsrwsrwt"),
        ] {
            assert_eq!(to_octal(mode), octal);
            assert_eq!(to_symbolic(mode), symbolic);
        }
    }

    #[test]
    fn round_trips_every_mode() {
        for mode in 0..=0o7777 {
            assert_eq!(parse_octal(&to_octal(mode)).unwrap(), mode);
            assert_eq!(parse_symbolic(&to_symbolic(mode)).unwrap(), mode);
        }
    }

    #[test]
    fn accepts_ls_output_and_leading_zeros() {
        assert_eq!(parse_symbolic("drwxr-xr-x").unwrap(), 0o755);
        assert_eq!(parse_symbolic("-rw-r--r--+").unwrap(), 0o644);
        assert_eq!(parse_octal("0644").unwrap(), 0o644);
        assert_eq!(parse_octal("0o644").unwrap(), 0o644);
    }

    #[test]
    fn rejects_invalid_input() {
        for input in ["", "75", "789", "77777", "abc"] {
            assert!(parse_octal(input).unwrap_err().message.contains("dígitos"), "{input}");
        }
        for input in ["", "rwx", "rwxrwxrws", "rwtr-xr-x", "xwrr-xr-x"] {
            assert!(parse_symbolic(input).unwrap_err().message.contains("9 caracteres"), "{input}");
        }
    }

    #[test]
    fn every_control_changes_the_others() {
        let mut tool = Driver::new(show);
        let text = |tool: &Driver, id: &str| tool.view.find(id).unwrap().text.to_string();
        tool.click("bit:16").check("setuid", true);
        assert_eq!(text(&tool, "octal"), "4775");
        assert_eq!(text(&tool, "command"), "chmod 4775 archivo");
        tool.type_in("symbolic", "rw-r--r--");
        assert_eq!(text(&tool, "octal"), "644");
        assert!(!tool.view.find("setuid").unwrap().checked);
        tool.type_in("octal", "9");
        assert!(tool.view.find("octal").unwrap().invalid);
        assert_eq!(text(&tool, "symbolic"), "rw-r--r--");
    }
}
