//! Programs of others that the user downloads when they are needed.

use std::io::{Cursor, ErrorKind};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// How long to wait for a program that was just written and that the system still sees as open.
const BUSY_TIME: Duration = Duration::from_secs(2);

/// Takes a program out of a ZIP or of a .tar.gz.
pub fn extract(package: &[u8], program: &str, to: &mut std::fs::File) -> std::io::Result<()> {
    if package.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(Cursor::new(package))?;
        for at in 0..zip.len() {
            let mut entry = zip.by_index(at)?;
            if entry.name()?.rsplit(['/', '\\']).next() == Some(program) {
                return std::io::copy(&mut entry, to).map(drop);
            }
        }
    } else {
        for entry in tar::Archive::new(flate2::read::GzDecoder::new(package)).entries()? {
            let mut entry = entry?;
            if entry.header().entry_type().is_file() && entry.path()?.file_name().is_some_and(|name| name == program) {
                return std::io::copy(&mut entry, to).map(drop);
            }
        }
    }
    Err(ErrorKind::NotFound.into())
}

/// Starts it without a window, and so that it ends with this process if the system can do that.
pub fn start(command: &mut Command) -> std::io::Result<Child> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: it is a system call that does not touch the memory. On Windows, the job of the worker does it.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000); // CREATE_NO_WINDOW
    let start = Instant::now();
    loop {
        match command.spawn() {
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy && start.elapsed() < BUSY_TIME => std::thread::sleep(Duration::from_millis(20)),
            result => return result,
        }
    }
}
