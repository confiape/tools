//! Starting with the system, hidden, with what each one has for a single user.
//! Whether it is on is asked to the system and not kept apart.

/// Argument that starts the application in the tray.
pub const HIDDEN: &str = "--hidden";

pub use imp::{is_ignored, is_on, set};

/// `~/.config/autostart`, of the XDG specification.
#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};

    use super::HIDDEN;

    fn file() -> Option<PathBuf> {
        Some(super::super::folder("XDG_CONFIG_HOME", ".config")?.join("autostart").join("tools-slint.desktop"))
    }

    pub fn is_on() -> bool {
        // Desktops turn an entry off with one of these lines.
        let text = file().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
        !text.is_empty() && !text.lines().any(|line| matches!(line.trim(), "Hidden=true" | "X-GNOME-Autostart-enabled=false"))
    }

    pub fn set(on: bool) -> io::Result<()> {
        let file = file().ok_or(io::ErrorKind::NotFound)?;
        let folder = file.parent().unwrap_or(Path::new("/"));
        if on {
            let program = std::env::current_exe()?;
            let entry = entry(program.to_str().ok_or(io::ErrorKind::InvalidFilename)?);
            std::fs::create_dir_all(folder)?;
            return std::fs::write(file, entry);
        }
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        // Only goes away if nothing else is there.
        let _ = std::fs::remove_dir(folder);
        Ok(())
    }

    /// Whether the desktop leaves this to the user, as Sway and others made with its library.
    pub fn is_ignored() -> bool {
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|names| names.split(':').any(|name| matches!(name, "sway" | "wlroots")))
    }

    fn entry(program: &str) -> String {
        let escaped = |text: &str| text.replace('\\', "\\\\");
        // First the rules of a quoted argument, and then the ones of any value.
        let quoted: String = program.chars().flat_map(|c| if matches!(c, '"' | '`' | '$' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
        let quoted = escaped(&quoted).replace('%', "%%");
        format!(
            "[Desktop Entry]\nType=Application\nName=Tools Slint\nIcon=tools-slint\nExec=\"{quoted}\" {HIDDEN}\nTryExec={}\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
            escaped(program)
        )
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn quotes_the_program() {
            assert!(super::entry("/usr/bin/tools-slint").contains("\nExec=\"/usr/bin/tools-slint\" --hidden\nTryExec=/usr/bin/tools-slint\n"));
            assert!(super::entry("/a b/50%$x\\y").contains("\nExec=\"/a b/50%%\\\\$x\\\\\\\\y\" --hidden\n"));
        }
    }
}

/// The Run key of the user. The installer removes the same values.
#[cfg(windows)]
mod imp {
    use std::io;

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};

    use super::HIDDEN;
    use super::super::wide;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where the Task Manager writes that the user turned an entry off.
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "Tools Slint";

    pub fn is_on() -> bool {
        let (run, approved, name) = (wide(RUN), wide(APPROVED), wide(NAME));
        // SAFETY: the texts end in zero, and the buffer is as long as its size says.
        unsafe {
            if RegGetValueW(HKEY_CURRENT_USER, run.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != ERROR_SUCCESS {
                return false;
            }
            let mut state = [0u8; 64];
            let mut size = state.len() as u32;
            let known = RegGetValueW(HKEY_CURRENT_USER, approved.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), state.as_mut_ptr().cast(), &mut size) == ERROR_SUCCESS;
            // An odd number is that it is turned off.
            !(known && size > 0 && state[0] % 2 == 1)
        }
    }

    pub fn is_ignored() -> bool {
        false
    }

    pub fn set(on: bool) -> io::Result<()> {
        delete(APPROVED)?;
        if !on {
            return delete(RUN);
        }
        let program = std::env::current_exe()?;
        let command = wide(&format!("\"{}\" {HIDDEN}", program.to_str().ok_or(io::ErrorKind::InvalidFilename)?));
        let (run, name) = (wide(RUN), wide(NAME));
        // SAFETY: the texts end in zero, and the size is the one of the value in bytes.
        check(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, run.as_ptr(), name.as_ptr(), REG_SZ, command.as_ptr().cast(), size_of_val(&command[..]) as u32) })
    }

    fn delete(key: &str) -> io::Result<()> {
        let (key, name) = (wide(key), wide(NAME));
        // SAFETY: the texts end in zero.
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            code => check(code),
        }
    }

    fn check(code: u32) -> io::Result<()> {
        if code == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
    }
}
