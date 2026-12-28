//! `rustcry note`, and where the work was left.

use crate::{Failure, emit};
use clap::ValueEnum;
use rustcry_core::{
    envelope::ExitCode,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{AboutState, Channel, DecisionState, Engine, Kind, NewNote, Note, Resume};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Paths named for each way a file differs.
const SHOWN: usize = 15;

/// The kinds of record, as typed on the command line.
#[derive(Clone, Copy, ValueEnum)]
pub enum KindArg {
    Goal,
    Note,
    Todo,
    Question,
    Explanation,
    /// What the project is: who uses it and what is sensitive.
    Profile,
}

impl From<KindArg> for Kind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Goal => Self::Goal,
            KindArg::Note => Self::Note,
            KindArg::Todo => Self::Todo,
            KindArg::Question => Self::Question,
            KindArg::Explanation => Self::Explanation,
            KindArg::Profile => Self::Profile,
        }
    }
}

pub fn write(
    engine: &Engine,
    path: &Path,
    text: &str,
    kind: KindArg,
    about: &[PathBuf],
    json: bool,
) -> Result<ExitCode, Failure> {
    let new = NewNote {
        kind: kind.into(),
        text,
        about,
        channel: crate::channel(),
    };
    let note = engine.note(path, &new)?;
    emit(json, "note", note, |note| {
        let mut out = String::new();
        // Writing to a String cannot fail.
        let _ = writeln!(out, "Kept as {} [{}].", note.kind.as_str(), note.id);
        out
    })?;
    Ok(ExitCode::Ok)
}

pub fn close(engine: &Engine, path: &Path, id: &str, json: bool) -> Result<ExitCode, Failure> {
    let note = engine.close_note(path, id, crate::channel())?;
    emit(json, "note", note, |note| {
        let mut out = String::new();
        // Writing to a String cannot fail.
        let _ = writeln!(
            out,
            "Closed [{}]. It is kept, and no longer listed.",
            note.id
        );
        out
    })?;
    Ok(ExitCode::Ok)
}

pub(crate) fn ago(at: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    match now.saturating_sub(at).max(0) / 86_400 {
        0 => "today".to_owned(),
        1 => "1 day ago".to_owned(),
        days => format!("{days} days ago"),
    }
}

// Writing to a String cannot fail.
fn write_note(out: &mut String, note: &Note) {
    let by = match note.channel {
        Channel::Terminal => "",
        Channel::Program => ", through a program",
        Channel::Ai => ", by the AI",
    };
    let _ = writeln!(
        out,
        "  [{}] {}  ({}{by})",
        note.id,
        sanitize_short(&note.text, 300),
        ago(note.at)
    );
    for about in &note.about {
        let what = match &about.state {
            AboutState::Same => continue,
            AboutState::Changed => "changed since this was written".to_owned(),
            AboutState::Gone => "is gone".to_owned(),
            AboutState::Unknown => "could not be checked".to_owned(),
            AboutState::Moved { to } => format!("seems to be {} now", to.display()),
        };
        let _ = writeln!(out, "      to review: {} {what}", about.path.display());
    }
}

pub(crate) fn text(output: &Resume) -> String {
    let mut out = String::new();
    let narrowed = output
        .about
        .as_ref()
        .map(|p| format!(", about {}", p.display()))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "Where the work was left in {}{narrowed}",
        sanitize(&output.root)
    );
    if let Some(profile) = &output.profile {
        let _ = writeln!(out, "\nThe project:");
        write_note(&mut out, profile);
    }
    if let Some(draft) = &output.profile_draft {
        let _ = writeln!(out, "\nDraft of the AI, not confirmed:");
        write_note(&mut out, draft);
    }

    match &output.goal {
        Some(goal) => {
            let _ = writeln!(out, "\nGoal:");
            write_note(&mut out, goal);
        }
        None => {
            let _ = writeln!(
                out,
                "\nNo goal written. rustcry note <folder> \"...\" --as goal"
            );
        }
    }

    let since = &output.since;
    let when = since.at.map(ago).unwrap_or_default();
    match since.compared_with {
        "latest_note" => {
            let _ = writeln!(out, "\nSince the latest note ({when}):");
        }
        "latest_reading" => {
            let _ = writeln!(out, "\nSince the folder was last read ({when}):");
        }
        _ => {
            let _ = writeln!(out, "\nFirst time here: nothing to compare with yet.");
        }
    }
    let lists = [
        ("changed", &since.changed),
        ("new", &since.added),
        ("gone", &since.removed),
    ];
    if since.compared_with != "nothing" && lists.iter().all(|(_, l)| l.is_empty()) {
        let _ = writeln!(out, "  no difference seen in the files");
    }
    for (what, paths) in lists {
        for path in paths.iter().take(SHOWN) {
            let _ = writeln!(out, "  {what:<8} {}", path.display());
        }
        if paths.len() > SHOWN {
            let _ = writeln!(out, "  … and {} more {what}", paths.len() - SHOWN);
        }
    }

    if since.not_seen > 0 {
        let _ = writeln!(
            out,
            "  {} known before could not be looked for",
            since.not_seen
        );
    }
    if since.not_compared > 0 {
        let _ = writeln!(
            out,
            "  {} not read, of the same size: whether they changed is not known",
            since.not_compared
        );
    }

    for (title, state) in [
        ("Decisions in force", DecisionState::Approved),
        ("Proposed, not approved", DecisionState::Proposed),
    ] {
        let found: Vec<_> = output
            .decisions
            .iter()
            .filter(|d| d.state == state)
            .collect();
        if !found.is_empty() {
            let _ = writeln!(out, "\n{title}:");
            for decision in found {
                crate::decision::line(&mut out, decision);
            }
        }
    }

    for (title, notes) in [
        ("To do", &output.todo),
        ("Open questions", &output.questions),
        ("Notes", &output.notes),
    ] {
        if !notes.is_empty() {
            let _ = writeln!(out, "\n{title}:");
            for note in notes {
                write_note(&mut out, note);
            }
        }
    }

    let results = &output.results;
    let _ = writeln!(
        out,
        "\nTool results kept: {} to look at, {} to confirm, {} rejected, {} for information",
        results.open, results.to_confirm, results.rejected, results.information
    );
    for run in &output.runs {
        let _ = writeln!(
            out,
            "  {} last ran {} ({})",
            sanitize(&run.module),
            ago(run.at),
            run.ended
        );
    }
    if !output.not_covered.is_empty() {
        let names: Vec<&str> = output
            .not_covered
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        let _ = writeln!(
            out,
            "Not looked at, or only in part: {}",
            sanitize(&names.join("; "))
        );
    }
    out
}
