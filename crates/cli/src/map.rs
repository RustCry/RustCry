//! `rustcry map`.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::ExitCode,
    map::{DeclaredKind, State},
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Engine, MapView};
use std::{collections::BTreeMap, fmt::Write as _, path::Path};

/// Most lines shown per section.
const SHOWN: usize = 12;

pub fn run(engine: &Engine, path: &Path, json: bool) -> Result<ExitCode, Failure> {
    emit(json, "map", engine.map(path)?, text)?;
    Ok(ExitCode::Ok)
}

fn top_languages(languages: &BTreeMap<String, u64>) -> String {
    let mut list: Vec<_> = languages.iter().collect();
    list.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let shown: Vec<String> = list
        .iter()
        .take(4)
        .map(|(name, n)| format!("{} {n}", sanitize(name)))
        .collect();
    shown.join(", ")
}

/// What the settings files declare, by kind.
fn declared(out: &mut String, map: &rustcry_core::map::Map) {
    for (kind, title) in [
        (DeclaredKind::Service, "Services declared"),
        (DeclaredKind::Entry, "Where it starts"),
        (DeclaredKind::Dependency, "Uses from outside"),
    ] {
        let found: Vec<_> = map.declared.iter().filter(|d| d.kind == kind).collect();
        if found.is_empty() {
            continue;
        }
        // Writing to a String cannot fail.
        let _ = writeln!(out, "\n{title}:");
        if kind == DeclaredKind::Dependency {
            let mut names: Vec<String> =
                found.iter().map(|d| sanitize_short(&d.name, 60)).collect();
            names.sort();
            names.dedup();
            let more = names.len().saturating_sub(SHOWN);
            names.truncate(SHOWN);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let _ = writeln!(out, "  {}{more}", names.join(", "));
            continue;
        }
        for item in found.iter().take(SHOWN) {
            let detail = item
                .detail
                .as_ref()
                .map(|d| format!(": {}", sanitize_short(d, 80)))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  {}{detail}  ({})",
                sanitize_short(&item.name, 80),
                item.path.display()
            );
        }
        if found.len() > SHOWN {
            let _ = writeln!(out, "  … and {} more", found.len() - SHOWN);
        }
    }
    for path in &map.undeclared {
        let _ = writeln!(
            out,
            "\nNot read whole for what it declares: {}",
            path.display()
        );
    }
}

pub(crate) fn text(output: &MapView) -> String {
    let map = &output.map;
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(out, "Map of {}", sanitize(&output.root));

    if !map.parts.is_empty() {
        let _ = writeln!(out, "\nWhat it is made of:");
        let mut parts: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for part in &map.parts {
            parts
                .entry(&part.label)
                .or_default()
                .push(part.path.display());
        }
        for (label, files) in parts {
            let more = files.len().saturating_sub(3);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            let shown: Vec<&str> = files.iter().take(3).map(String::as_str).collect();
            let _ = writeln!(out, "  {}: {}{more}", sanitize(label), shown.join(", "));
        }
    }

    declared(&mut out, map);

    if !map.areas.is_empty() {
        let _ = writeln!(out, "\nWhere the files are:");
        for area in map.areas.iter().take(SHOWN) {
            let name = if area.path.as_bytes().is_empty() {
                "(top)".to_owned()
            } else {
                format!("{}/", area.path.display())
            };
            let _ = writeln!(
                out,
                "  {name:<24} {:>6} files  {}",
                area.files,
                top_languages(&area.languages)
            );
        }
        if map.areas.len() > SHOWN {
            let _ = writeln!(out, "  … and {} more folders", map.areas.len() - SHOWN);
        }
    }

    if !map.unknown_types.is_empty() {
        let mut unknown: Vec<_> = map.unknown_types.iter().collect();
        unknown.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let shown: Vec<String> = unknown
            .iter()
            .take(SHOWN)
            .map(|(e, n)| format!("{} {n}", sanitize(e)))
            .collect();
        let _ = writeln!(out, "\nFile types I do not know: {}", shown.join(", "));
    }
    if map.binary_files > 0 {
        let _ = writeln!(out, "Files that are not text: {}", map.binary_files);
    }

    let _ = writeln!(out, "\nHow much was looked at:");
    for line in &map.coverage {
        let state = match line.state {
            State::Complete => "done",
            State::Partial => "partly",
            State::Unavailable => "can't",
            State::NotRun => "not yet",
        };
        let _ = writeln!(
            out,
            "  {state:<8} {}: {}",
            sanitize(&line.label),
            sanitize(&line.reason)
        );
    }
    out
}
