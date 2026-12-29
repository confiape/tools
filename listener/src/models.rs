//! Los modelos: qué archivos son y cómo descargarlos si faltan.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

pub struct Model {
    pub file: &'static str,
    url: &'static str,
    size: u64,
    sha256: &'static str,
}

include!("models_list.rs");

pub fn dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|h| h.join(".local/share")))
        .context("no encuentro la carpeta personal")?;
    Ok(base.join("traductor/modelos"))
}

/// Descarga lo que falte. `progress` recibe los bytes hechos y el total.
pub fn ensure(dir: &Path, models: &[&Model], mut progress: impl FnMut(u64, u64)) -> Result<()> {
    let missing: Vec<_> = models
        .iter()
        .filter(|m| fs::metadata(dir.join(m.file)).map_or(true, |f| f.len() != m.size))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let total = missing.iter().map(|m| m.size).sum();
    let mut done = 0;
    for model in missing {
        download(dir, model, |n| progress(done + n, total))
            .with_context(|| format!("no se pudo descargar {}", model.file))?;
        done += model.size;
    }
    Ok(())
}

fn download(dir: &Path, model: &Model, mut progress: impl FnMut(u64)) -> Result<()> {
    let part = dir.join(format!("{}.part", model.file));
    fs::create_dir_all(part.parent().context("ruta sin carpeta")?)?;
    let mut failures = 0;
    loop {
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        progress(have.min(model.size));
        if have >= model.size {
            break;
        }
        match fetch(&part, model, have, &mut progress) {
            Ok(()) => failures = 0,
            Err(e) => {
                // Lo ya bajado se conserva; solo cuenta como fallo si no avanzó nada.
                let now = fs::metadata(&part).map_or(0, |m| m.len());
                failures = if now > have { 0 } else { failures + 1 };
                if failures >= 8 {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_secs(1 << failures.min(4)));
            }
        }
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(&part)?, &mut hash)?;
    let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if hash != model.sha256 {
        fs::remove_file(&part)?;
        bail!("el archivo llegó dañado; vuelve a abrir la app para intentarlo otra vez");
    }
    fs::rename(&part, dir.join(model.file))?;
    Ok(())
}

/// Pide un trozo. Así una conexión que se queda colgada solo hace perder ese trozo.
fn fetch(part: &Path, model: &Model, from: u64, progress: &mut impl FnMut(u64)) -> Result<()> {
    const CHUNK: u64 = 32 << 20;
    let to = (from + CHUNK).min(model.size) - 1;
    let mut response = ureq::get(model.url)
        .config()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(90)))
        .build()
        .header("Range", format!("bytes={from}-{to}"))
        .call()?;
    if response.status() != 206 {
        bail!("respuesta inesperada del servidor: {}", response.status());
    }
    let mut out = OpenOptions::new().create(true).append(true).open(part)?;
    let mut body = response.body_mut().as_reader().take(to + 1 - from);
    let mut buf = vec![0; 128 << 10];
    let mut have = from;
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n])?;
        have += n as u64;
        progress(have);
    }
}
