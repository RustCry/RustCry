//! Embeds every `packs/*/pack.toml` of the repository, so the source code never
//! has to name a technology.

use std::{env, fmt::Write as _, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let packs = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../../packs");
    println!("cargo::rerun-if-changed={}", packs.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(&packs)? {
        let file = entry?.path().join("pack.toml");
        if file.is_file() {
            println!("cargo::rerun-if-changed={}", file.display());
            files.push(file.canonicalize()?);
        }
    }
    files.sort();
    let mut code = String::from("&[\n");
    for file in files {
        writeln!(code, "    include_str!({:?}),", file.display().to_string())?;
    }
    code.push(']');
    fs::write(
        PathBuf::from(env::var("OUT_DIR")?).join("builtin_packs.rs"),
        code,
    )?;
    Ok(())
}
