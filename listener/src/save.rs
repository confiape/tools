//! Guarda cada frase al momento en un archivo de texto por sesión.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

pub struct Saver {
    folder: PathBuf,
    /// Existe cuando el guardado está desactivado, para recordarlo entre sesiones.
    off_mark: PathBuf,
    file: Option<(File, PathBuf)>,
}

impl Saver {
    pub fn new() -> Result<Self> {
        let home = std::env::home_dir().context("no encuentro la carpeta personal")?;
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let dirs = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        let folder = documents(&dirs, &home).join("Traductor");
        Ok(Self::at(folder, config.join("traductor/no-guardar")))
    }

    pub fn at(folder: PathBuf, off_mark: PathBuf) -> Self {
        Self { folder, off_mark, file: None }
    }

    /// Nombre actual del archivo, sin extensión, si se está guardando y ya hay algo escrito.
    pub fn current_name(&self) -> Option<String> {
        let (_, path) = self.file.as_ref().filter(|_| self.enabled())?;
        Some(path.file_stem()?.to_string_lossy().into_owned())
    }

    /// Termina el archivo; la próxima frase empezará otro. Con `name`, le cambia el nombre.
    pub fn finish(&mut self, name: Option<&str>) -> Result<()> {
        if let (Some(name), Some((_, path))) = (name.and_then(file_name), &self.file) {
            let target = (1..)
                .map(|n| match n {
                    1 => self.folder.join(format!("{name}.txt")),
                    n => self.folder.join(format!("{name} ({n}).txt")),
                })
                .find(|t| t == path || !t.exists())
                .context("sin nombres libres")?;
            fs::rename(path, target)?;
        }
        self.file = None;
        Ok(())
    }

    /// Borra el archivo de esta sesión; la próxima frase empezará otro.
    pub fn discard(&mut self) -> Result<()> {
        if let Some((_, path)) = &self.file {
            match fs::remove_file(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        self.file = None;
        Ok(())
    }

    pub fn enabled(&self) -> bool {
        !self.off_mark.exists()
    }

    pub fn set_enabled(&mut self, on: bool) -> Result<()> {
        if on {
            match fs::remove_file(&self.off_mark) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        } else {
            fs::create_dir_all(self.off_mark.parent().context("ruta sin carpeta")?)?;
            File::create(&self.off_mark)?;
        }
        Ok(())
    }

    /// `date` y `time` son los del momento de la frase. El archivo se crea con la primera.
    pub fn add(&mut self, date: &str, time: &str, es: &str, en: &str) -> Result<()> {
        if es.is_empty() || !self.enabled() {
            return Ok(());
        }
        if self.file.is_none() {
            fs::create_dir_all(&self.folder)?;
            let name = format!("{date} {}.txt", time.replace(':', "-"));
            let path = self.folder.join(name);
            // Solo lo puede leer su dueño: puede contener conversaciones.
            let file = OpenOptions::new().create(true).append(true).mode(0o600).open(&path)?;
            self.file = Some((file, path));
        }
        if let Some((file, _)) = &mut self.file {
            file.write_all(format!("[{time}] {es}\n           {en}\n\n").as_bytes())?;
        }
        Ok(())
    }

    /// Abre la carpeta en el explorador de archivos. `wayland` es la pantalla que se le quitó a esta app.
    pub fn open_folder(&self, wayland: Option<&OsString>) -> Result<()> {
        fs::create_dir_all(&self.folder)?;
        let mut command = Command::new("xdg-open");
        command.arg(&self.folder);
        if let Some(display) = wayland {
            command.env("WAYLAND_DISPLAY", display);
        }
        let mut child = command.spawn().context("xdg-open")?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

/// Lo escrito por el usuario, sin lo que no puede ir en un nombre de archivo.
fn file_name(text: &str) -> Option<String> {
    let clean: String = text.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim();
    let clean = clean.strip_suffix(".txt").unwrap_or(clean).trim_start_matches('.').trim();
    // El sistema admite 255 bytes; se deja sitio para " (2).txt".
    let short = &clean[..clean.floor_char_boundary(230)];
    (!short.is_empty()).then(|| short.to_string())
}

/// La carpeta de documentos según `user-dirs.dirs`, que cambia con el idioma del sistema.
fn documents(user_dirs: &str, home: &Path) -> PathBuf {
    user_dirs
        .lines()
        .find_map(|l| l.trim().strip_prefix("XDG_DOCUMENTS_DIR="))
        .map(|v| v.trim_matches('"'))
        .and_then(|v| match v.strip_prefix("$HOME") {
            Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
            None => Some(PathBuf::from(v)).filter(|p| p.is_absolute()),
        })
        .unwrap_or_else(|| home.join("Documents"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_documents() {
        let home = Path::new("/home/ana");
        assert_eq!(documents("XDG_DOCUMENTS_DIR=\"$HOME/Documentos\"\n", home), home.join("Documentos"));
        assert_eq!(documents("XDG_DOCUMENTS_DIR=\"/datos/docs\"", home), Path::new("/datos/docs"));
        assert_eq!(documents("", home), home.join("Documents"));
    }

    #[test]
    fn cleans_names() {
        assert_eq!(file_name(" 2026-12-28 Ventas 1/2.txt ").unwrap(), "2026-12-28 Ventas 1-2");
        assert_eq!(file_name("../../x").unwrap(), "-..-x");
        assert_eq!(file_name("ñ".repeat(200).as_str()).unwrap().len(), 230);
        assert!(file_name(" .. ").is_none());
    }

    #[test]
    fn finishing_never_overwrites() {
        let folder = std::env::temp_dir().join(format!("traductor-nombres-{}", std::process::id()));
        let mut saver = Saver::at(folder.clone(), folder.join("no-guardar"));
        assert!(saver.current_name().is_none());
        for (n, name) in ["Clase", "Clase", ""].into_iter().enumerate() {
            saver.add("2026-12-28", &format!("10:00:0{n}"), &format!("Frase {n}"), "x").unwrap();
            assert_eq!(saver.current_name().unwrap(), format!("2026-12-28 10-00-0{n}"));
            saver.finish(Some(name)).unwrap();
        }
        for (n, file) in ["Clase.txt", "Clase (2).txt", "2026-12-28 10-00-02.txt"].iter().enumerate() {
            assert!(fs::read_to_string(folder.join(file)).unwrap().contains(&format!("Frase {n}")));
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn saves_only_while_enabled() {
        let base = std::env::temp_dir().join(format!("traductor-test-{}", std::process::id()));
        let folder = base.join("docs");
        let mut saver = Saver::at(folder.clone(), base.join("conf/no-guardar"));
        assert!(saver.enabled());
        saver.set_enabled(false).unwrap();
        saver.add("2026-12-28", "10:00:00", "No", "No").unwrap();
        assert!(!folder.exists());
        saver.set_enabled(true).unwrap();
        saver.add("2026-12-28", "10:00:01", "Hola", "Hello").unwrap();
        saver.set_enabled(false).unwrap();
        saver.add("2026-12-28", "10:00:02", "Secreto", "Secret").unwrap();
        saver.set_enabled(true).unwrap();
        saver.add("2026-12-28", "10:00:03", "Adiós", "Bye").unwrap();
        let text = fs::read_to_string(folder.join("2026-12-28 10-00-01.txt")).unwrap();
        assert_eq!(text, "[10:00:01] Hola\n           Hello\n\n[10:00:03] Adiós\n           Bye\n\n");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(base).unwrap();
    }
}
