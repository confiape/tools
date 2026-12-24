use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Moves a finished file into `folder` without replacing anything: a repeated
/// name becomes "name (1).ext".
pub fn save_into(folder: &Path, file: &Path, name: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let target = reserve(folder, name)?;
    // The rename fails when the folders are on different disks.
    let moved = fs::rename(file, &target).or_else(|_| fs::copy(file, &target).map(|_| ()));
    match moved {
        Ok(()) => {
            let _ = fs::remove_file(file);
            Ok(target)
        }
        Err(error) => {
            let _ = fs::remove_file(&target);
            Err(error)
        }
    }
}

/// Creates an empty file under the first free name, so two downloads that end
/// at once cannot choose the same one.
fn reserve(folder: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    for copy in 0..1000 {
        let candidate = match (copy, extension) {
            (0, _) => name.to_owned(),
            (_, "") => format!("{stem} ({copy})"),
            _ => format!("{stem} ({copy}).{extension}"),
        };
        let path = folder.join(candidate);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::super::session::tests::scratch;
    use super::*;

    #[test]
    fn numbers_repeated_names_and_keeps_the_old_files() {
        let folder = scratch("save");
        let downloads = folder.join("Descargas");
        for (content, expected) in [("a", "clip.mp4"), ("b", "clip (1).mp4"), ("c", "clip (2).mp4")] {
            let source = folder.join("media.mp4");
            fs::write(&source, content).unwrap();
            let saved = save_into(&downloads, &source, "clip.mp4").unwrap();
            assert_eq!(saved, downloads.join(expected));
            assert_eq!(fs::read_to_string(&saved).unwrap(), content);
            assert!(!source.exists());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn leaves_nothing_behind_when_it_fails() {
        let folder = scratch("save-missing");
        assert!(save_into(&folder, &folder.join("missing.mp4"), "clip.mp4").is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }
}
