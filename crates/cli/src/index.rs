//! What reading the structure of a project found, in words.

use rustcry_core::text::{sanitize, sanitize_short};
use rustcry_engine::Indexed;
use std::fmt::Write as _;

/// Differences printed for people.
const SHOWN: usize = 30;

// Writing to a String cannot fail.
pub(crate) fn text(output: &Indexed) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Structure of {} (nothing in it was executed)",
        sanitize(&output.root)
    );
    for reader in &output.readers {
        let _ = writeln!(
            out,
            "\n{}: {} file(s) read now, {} unchanged",
            sanitize(&reader.module),
            reader.read,
            reader.kept
        );
        let count = |kind| reader.known.get(kind).copied().unwrap_or(0);
        let _ = writeln!(
            out,
            "  known: {} functions, {} classes, {} types, {} imports",
            count("function"),
            count("class"),
            count("type"),
            count("import")
        );
        if reader.out_of_date > 0 {
            let _ = writeln!(
                out,
                "  {} file(s) changed and could not be read again",
                reader.out_of_date
            );
        }
        if reader.partly > 0 {
            let _ = writeln!(out, "  {} file(s) could not be read whole", reader.partly);
        }
        for why in &reader.incomplete {
            let _ = writeln!(out, "  {}", sanitize(why));
        }
        if let Some(why) = &reader.failed {
            let _ = writeln!(out, "  did not run: {}", sanitize(why));
        }
    }
    if output.without_rules > 0 {
        let _ = writeln!(
            out,
            "\n{} file(s) are of a kind no module reads the structure of",
            output.without_rules
        );
    }
    if !output.changes.is_empty() {
        let _ = writeln!(out, "\nSince these files were last read:");
        for change in output.changes.iter().take(SHOWN) {
            let _ = writeln!(
                out,
                "  {:<8} {} {}  ({})",
                change.what,
                change.kind.as_str(),
                sanitize_short(&change.name, 80),
                change.path.display()
            );
        }
        if output.changes.len() > SHOWN {
            let _ = writeln!(out, "  … and {} more", output.changes.len() - SHOWN);
        }
    }
    out
}
