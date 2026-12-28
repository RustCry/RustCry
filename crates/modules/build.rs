//! Embeds every `modules/*/module.toml` of the repository.

use std::{env, fmt::Write as _, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let modules = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("../../modules");
    println!("cargo::rerun-if-changed={}", modules.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(&modules)? {
        let file = entry?.path().join("module.toml");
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
        PathBuf::from(env::var("OUT_DIR")?).join("builtin_modules.rs"),
        code,
    )?;
    Ok(())
}
