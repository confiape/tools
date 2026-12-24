//! Compresses the scripts of `data/js`, which only two tools use.

use std::io::Write;
use std::path::Path;

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=data/js");
    let out = std::env::var_os("OUT_DIR").expect("set by Cargo");
    for name in ["sql", "types"] {
        let script = std::fs::read(format!("data/js/{name}.js"))?;
        let file = std::fs::File::create(Path::new(&out).join(name))?;
        flate2::write::DeflateEncoder::new(file, flate2::Compression::best()).write_all(&script)?;
    }
    Ok(())
}
