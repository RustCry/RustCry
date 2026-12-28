//! `rustcry open`.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::{Envelope, ExitCode},
    history::Changes,
    inventory::Status,
    report::{AutoRun, Trigger},
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Engine, Moving, OpenView};
use std::{collections::BTreeMap, fmt::Write as _, path::Path};

pub fn run(engine: &Engine, path: &Path, keep: bool, json: bool) -> Result<ExitCode, Failure> {
    emit(json, "open", engine.open(path, keep)?, text)?;
    Ok(ExitCode::Ok)
}

/// Gives the memory of a folder that is gone to this one, when confirmed, and
/// then opens it.
pub fn moved(
    engine: &Engine,
    path: &Path,
    old: &Path,
    yes: bool,
    json: bool,
) -> Result<ExitCode, Failure> {
    let moving = engine.move_memory(old, path, yes)?;
    if yes {
        let view = engine.open(path, true)?;
        emit(json, "open", view, |view| {
            format!("{}\n{}", moving_text(&moving), text(view))
        })?;
        return Ok(ExitCode::Ok);
    }
    if json {
        let envelope = Envelope::partial(
            "open",
            moving,
            "needs_confirmation",
            "nothing was changed; run again with --yes",
        );
        let out = serde_json::to_string_pretty(&envelope)
            .map(rustcry_core::text::json_safe)
            .map_err(|e| Failure::new("output", e))?;
        crate::print(&format!("{out}\n"))?;
    } else {
        crate::print(&moving_text(&moving))?;
    }
    Ok(ExitCode::NeedsAuthorization)
}

fn moving_text(moving: &Moving) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(
        out,
        "{} the memory of {} to {}: {} reading(s), {} tool run(s), {} record(s), {} conversation(s).",
        if moving.done {
            "Moved"
        } else {
            "This would move"
        },
        sanitize(&moving.from),
        sanitize(&moving.to),
        moving.readings,
        moving.runs,
        moving.records,
        moving.conversations
    );
    if moving.replaced_readings > 0 {
        let _ = writeln!(
            out,
            "It takes the place of {} reading(s) made of the new folder, which hold nothing else.",
            moving.replaced_readings
        );
    }
    if !moving.done {
        let _ = writeln!(out, "Nothing was changed. Run again with --yes to do it.");
    }
    out
}

pub(crate) fn text(output: &OpenView) -> String {
    let report = &output.report;
    let t = &report.totals;
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(
        out,
        "Opened {} (nothing in it was executed)",
        sanitize(&output.root)
    );
    let _ = writeln!(
        out,
        "  {} files, {} folders, {} links, {} special, {}",
        t.files,
        t.directories,
        t.symlinks,
        t.special,
        human_bytes(t.bytes)
    );

    if !report.languages.is_empty() {
        let mut languages: Vec<_> = report.languages.iter().collect();
        languages.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let shown: Vec<String> = languages
            .iter()
            .take(8)
            .map(|(name, n)| format!("{} {n}", sanitize(name)))
            .collect();
        let _ = writeln!(out, "  Languages by file name: {}", shown.join(", "));
    }

    if let Some(memory) = &output.memory {
        write_changes(&mut out, &memory.since_last);
        for old in &memory.looks_like {
            let how = if old.same_folder {
                "the same folder, under another path".to_owned()
            } else {
                format!("{} of its files are here", old.same_files)
            };
            let _ = writeln!(
                out,
                "  This looks like {}, which is no longer there ({how}).\n  \
                 {} reading(s) are remembered of it. That memory is kept apart: nothing was joined.\n  \
                 To take it over: rustcry open \"{}\" --moved-from \"{}\"",
                sanitize(&old.root),
                old.readings,
                sanitize(&output.root),
                sanitize(&old.root)
            );
        }
    }
    write_autorun(&mut out, &report.autorun);

    let skipped: Vec<String> = t
        .by_status
        .iter()
        .filter_map(|(status, n)| {
            let why = match status {
                Status::Read | Status::Listed => return None,
                Status::TooLarge => "too large",
                Status::Unreadable => "unreadable",
                Status::NotOpened => "links or special files, not opened",
                Status::NotEntered => "folders not entered",
            };
            Some(format!("{n} {why}"))
        })
        .collect();
    if !report.zones.is_empty() || !skipped.is_empty() || !report.limits.is_empty() {
        let _ = writeln!(out, "\nNot analysed:");
        for (zone, n) in &report.zones {
            let _ = writeln!(
                out,
                "  {n} entries in {}",
                sanitize(&zone.replace('_', " "))
            );
        }
        for line in skipped {
            let _ = writeln!(out, "  {line}");
        }
        for limit in &report.limits {
            let _ = writeln!(out, "  limit reached: {}", sanitize(&limit.detail));
        }
    }
    out
}

/// Most files named per kind of auto-start setting.
const FILES_PER_GROUP: usize = 5;

/// Groups the settings by what sets them off and what they do, the ones that
/// need the least action from a person first.
fn write_autorun(out: &mut String, items: &[AutoRun]) {
    if items.is_empty() {
        let _ = writeln!(out, "\nNo known auto-start setting found.");
        return;
    }
    let mut groups: BTreeMap<(Trigger, &str, &str), Vec<&AutoRun>> = BTreeMap::new();
    for item in items {
        groups
            .entry((item.trigger, &item.title, &item.rule))
            .or_default()
            .push(item);
    }
    let _ = writeln!(
        out,
        "\n{} thing(s) here can start a program by themselves:",
        items.len()
    );
    for ((trigger, title, _), found) in groups {
        let count = if found.len() > 1 {
            format!(", {} found", found.len())
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  ! {} ({}{count})",
            sanitize(title),
            trigger.describe()
        );
        for item in found.iter().take(FILES_PER_GROUP) {
            write_item(out, item);
        }
        if found.len() > FILES_PER_GROUP {
            let _ = writeln!(
                out,
                "      … and {} more (use --json to see all)",
                found.len() - FILES_PER_GROUP
            );
        }
    }
}

fn write_item(out: &mut String, item: &AutoRun) {
    let note = if item.unparsed {
        "  (not fully readable: check by hand)"
    } else {
        ""
    };
    let _ = writeln!(out, "      {}{note}", item.path.display());
    if let Some(command) = &item.command {
        let _ = writeln!(out, "        runs: {}", sanitize_short(command, 160));
    }
}

fn write_changes(out: &mut String, changes: &Changes) {
    if changes.superseded {
        let _ = writeln!(
            out,
            "\nAnother session read this folder after this one began. What it saw was kept."
        );
        return;
    }
    if changes.first_time {
        let _ = writeln!(out, "\nFirst time here: remembered for next time.");
        return;
    }
    let _ = writeln!(
        out,
        "\nSince last time: {} new, {} changed, {} removed",
        changes.added.len(),
        changes.changed.len(),
        changes.removed.len()
    );
    if changes.rules_changed {
        let _ = writeln!(
            out,
            "  the rules that read the folder changed, so some differences may be theirs"
        );
    }
    if changes.not_compared > 0 {
        let _ = writeln!(
            out,
            "  {} file(s) not read, of the same size: whether they changed is not known",
            changes.not_compared
        );
    }
    if changes.not_seen > 0 {
        let _ = writeln!(
            out,
            "  {} known entries could not be checked this time",
            changes.not_seen
        );
    }
    for (label, items) in [
        ("New or different auto-start", &changes.new_autorun),
        ("Auto-start file changed", &changes.changed_autorun),
    ] {
        for item in items.iter().take(FILES_PER_GROUP) {
            let _ = writeln!(out, "  !! {label}: {}", sanitize(&item.title));
            write_item(out, item);
        }
        if items.len() > FILES_PER_GROUP {
            let _ = writeln!(out, "  … and {} more", items.len() - FILES_PER_GROUP);
        }
    }
}

fn human_bytes(bytes: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes;
    let mut rest = 0;
    let mut unit = 0;
    while value >= 1024 && unit + 1 < units.len() {
        rest = value % 1024;
        value /= 1024;
        unit += 1;
    }
    let name = units.get(unit).unwrap_or(&"B");
    if unit == 0 {
        format!("{value} {name}")
    } else {
        format!("{value}.{} {name}", rest * 10 / 1024)
    }
}
