//! `rustcry modules`.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::{Envelope, ExitCode},
    text::sanitize,
};
use rustcry_engine::{Channel, Engine, EngineError, ModuleInfo, Source};
use std::fmt::Write as _;

pub(crate) fn text(modules: &Vec<ModuleInfo>) -> String {
    let mut out = String::new();
    for m in modules {
        let state = if m.unknown {
            "cannot tell"
        } else if m.installed {
            "installed"
        } else {
            "not installed"
        };
        // Writing to a String cannot fail.
        let _ = writeln!(
            out,
            "{:<12} {state:<14} {}",
            sanitize(&m.name),
            sanitize(&m.label)
        );
        match m.source {
            Source::BuiltIn => {}
            Source::Yours => out.push_str("             from your modules folder\n"),
            Source::ReplacesBuiltIn => out
                .push_str("             from your modules folder, IN PLACE OF the built-in one\n"),
        }
        if let Some(p) = &m.passport {
            let _ = writeln!(
                out,
                "             {} {}, {}; downloads from {}; no network while it runs",
                sanitize(&p.tool_version),
                sanitize(&p.license),
                sanitize(&p.publisher),
                sanitize(&p.downloads_from.join(", "))
            );
        }
    }
    out
}

pub fn list(engine: &Engine, json: bool) -> Result<ExitCode, Failure> {
    let modules = engine.modules()?;
    let rejected = engine.rejected_modules()?;
    if rejected.is_empty() {
        emit(json, "modules", modules, text)?;
        return Ok(ExitCode::Ok);
    }
    let message = rejected.join("; ");
    if json {
        let envelope = Envelope::partial("modules", modules, "modules", message);
        let out = serde_json::to_string_pretty(&envelope)
            .map(rustcry_core::text::json_safe)
            .map_err(|e| Failure::new("output", e))?;
        crate::print(&format!("{out}\n"))?;
    } else {
        crate::print(&text(&modules))?;
        eprintln!("error: {}", sanitize(&message));
    }
    Ok(ExitCode::Error)
}

/// Without a name, every module that is not installed.
pub fn install(engine: &Engine, name: Option<&str>, json: bool) -> Result<ExitCode, Failure> {
    let names = match name {
        Some(name) => vec![name.to_owned()],
        None => engine
            .modules()?
            .into_iter()
            .filter(|m| !m.installed)
            .map(|m| m.name)
            .collect(),
    };
    let mut done = Vec::new();
    for name in &names {
        done.push(engine.install(name, || {
            eprintln!(
                "Downloading {}: its image and data. No project is read.",
                sanitize(name)
            );
        })?);
    }
    if names.is_empty() {
        done = engine.modules()?;
    }
    emit(json, "modules", done, text)?;
    Ok(ExitCode::Ok)
}

/// Shows what a module of the person's would run, and asks them to type its
/// name. A module in place of a built-in one asks for one more word.
pub fn trust(
    engine: &Engine,
    name: &str,
    channel: Channel,
    json: bool,
) -> Result<ExitCode, Failure> {
    let request = engine.module_request(name)?;
    if json || channel != Channel::Terminal {
        return Err(EngineError::ByThePerson.into());
    }
    let list = |args: &[String]| sanitize(&args.join(" "));
    let mut shown = format!(
        "{}\n  image: {}\n  runs on a copy of the project, without network: {}\n  memory: up to {} MiB\n",
        sanitize(&request.name),
        sanitize(&request.image),
        list(&request.args),
        request.memory_mib
    );
    if let Some((image, args)) = &request.install {
        // Writing to a String cannot fail.
        let _ = writeln!(
            shown,
            "  downloads WITH network, without the project: {} {}",
            sanitize(image),
            list(args)
        );
    }
    let word = if request.replaces_built_in {
        shown.push_str("  It would be used IN PLACE OF the built-in module.\n");
        format!("replace {}", request.name)
    } else {
        request.name.clone()
    };
    let _ = writeln!(shown, "Type \"{}\" to approve it:", sanitize(&word));
    crate::print(&shown)?;
    let mut typed = String::new();
    std::io::stdin()
        .read_line(&mut typed)
        .map_err(|e| Failure::new("input", e))?;
    if typed.trim() != word {
        crate::print("Not approved.\n")?;
        return Ok(ExitCode::Ok);
    }
    engine.approve_module(&request.name, &request.digest, channel)?;
    crate::print("Approved. It is asked again if its file changes.\n")?;
    Ok(ExitCode::Ok)
}
