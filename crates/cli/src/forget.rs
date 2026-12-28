//! `rustcry forget`.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::{Envelope, ExitCode},
    text::sanitize,
};
use rustcry_engine::{Engine, Forgetting};
use std::{fmt::Write as _, path::Path};

fn text(output: &Forgetting) -> String {
    let mut out = String::new();
    let verb = if output.forgotten {
        "Deleted"
    } else {
        "This would delete"
    };
    // Writing to a String cannot fail.
    let _ = writeln!(
        out,
        "{verb} what is remembered of {}: {} reading(s), {} tool run(s), {} record(s) and {} conversation(s).",
        sanitize(&output.root),
        output.readings,
        output.runs,
        output.records,
        output.conversations
    );
    if !output.readable {
        let _ = writeln!(
            out,
            "The memory could not be read: it may hold notes and results not counted here."
        );
    }
    let _ = writeln!(out, "The folder itself is not touched.");
    if !output.forgotten {
        let _ = writeln!(
            out,
            "Nothing was deleted. Run again with --yes to delete it."
        );
    }
    out
}

pub fn run(engine: &Engine, path: &Path, yes: bool, json: bool) -> Result<ExitCode, Failure> {
    let folder = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let output = engine.forget(path, yes)?;
    if yes && let Err(error) = crate::console::forget_sending(&folder) {
        eprintln!("The yes to send this folder to an AI could not be removed: {error}");
    }
    if yes {
        emit(json, "forget", output, text)?;
        return Ok(ExitCode::Ok);
    }
    if json {
        let envelope = Envelope::partial(
            "forget",
            output,
            "needs_confirmation",
            "nothing was deleted; run again with --yes".to_owned(),
        );
        let out = serde_json::to_string_pretty(&envelope)
            .map(rustcry_core::text::json_safe)
            .map_err(|e| Failure::new("output", e))?;
        crate::print(&format!("{out}\n"))?;
    } else {
        crate::print(&text(&output))?;
    }
    Ok(ExitCode::NeedsAuthorization)
}
