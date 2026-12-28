//! `rustcry decision`.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::ExitCode,
    record::{Channel, DecisionState},
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{AboutState, Decision, Decisions, Engine, NewDecision};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

/// What was asked of `decision`.
#[derive(clap::Args)]
pub struct Args {
    /// The project folder.
    path: PathBuf,
    /// What was decided. Without it, the decisions are listed.
    #[arg(conflicts_with_all = ["approve", "reject", "id"])]
    text: Option<String>,
    /// The reason for it, or for rejecting with --reject.
    #[arg(long)]
    why: Option<String>,
    /// Something else that was considered. May be repeated.
    #[arg(long = "instead-of", value_name = "OTHER", requires = "text")]
    alternatives: Vec<String>,
    /// Something that follows from it. May be repeated.
    #[arg(long = "so", value_name = "WHAT", requires = "text")]
    consequences: Vec<String>,
    /// Who decided. Written down as given.
    #[arg(long, requires = "text")]
    by: Option<String>,
    /// A file or folder of the project it is about. May be repeated.
    #[arg(long, value_name = "PATH", requires = "text")]
    about: Vec<PathBuf>,
    /// The id of the decision this one is to take the place of.
    #[arg(long, value_name = "ID", requires = "text")]
    replaces: Option<String>,
    /// It is approved already, not only proposed.
    #[arg(long, requires = "text")]
    approved: bool,
    /// Approve the decision with this id, or say it still holds.
    #[arg(long, value_name = "ID", conflicts_with = "reject")]
    approve: Option<String>,
    /// Reject the decision with this id.
    #[arg(long, value_name = "ID")]
    reject: Option<String>,
    /// Show one decision with its history.
    #[arg(long, value_name = "ID", conflicts_with_all = ["approve", "reject"])]
    id: Option<String>,
    /// List rejected and replaced ones too.
    #[arg(long)]
    all: bool,
}

pub fn run(engine: &Engine, args: &Args, json: bool) -> Result<ExitCode, Failure> {
    let path: &Path = &args.path;
    let channel = crate::channel();
    let one = if let Some(text) = &args.text {
        let new = NewDecision {
            text,
            why: args.why.as_deref(),
            alternatives: &args.alternatives,
            consequences: &args.consequences,
            by: args.by.as_deref(),
            about: &args.about,
            replaces: args.replaces.as_deref(),
            approved: args.approved,
            channel,
        };
        Some(engine.record_decision(path, &new)?)
    } else if let Some(id) = &args.approve {
        Some(engine.rule_decision(path, id, true, args.why.as_deref(), channel)?)
    } else if let Some(id) = &args.reject {
        Some(engine.rule_decision(path, id, false, args.why.as_deref(), channel)?)
    } else {
        None
    };
    if let Some(decision) = one {
        emit(json, "decision", decision, |d| {
            let mut out = String::new();
            full(&mut out, d);
            out
        })?;
        return Ok(ExitCode::Ok);
    }
    let mut list = engine.decisions(path)?;
    match &args.id {
        Some(id) => {
            list.decisions.retain(|d| d.note.id == *id);
            if list.decisions.is_empty() {
                return Err(rustcry_engine::EngineError::UnknownDecision(id.clone()).into());
            }
        }
        None => list.decisions.retain(|d| args.all || !d.state.is_over()),
    }
    let detailed = args.id.is_some();
    emit(json, "decision", list, |list| text(list, detailed))?;
    Ok(ExitCode::Ok)
}

fn by_program(channel: Channel) -> &'static str {
    match channel {
        Channel::Terminal => "",
        Channel::Program => " through a program",
        Channel::Ai => " by the AI",
    }
}

/// One line, with what a reader has to watch for under it.
pub fn line(out: &mut String, d: &Decision) {
    // Writing to a String cannot fail.
    let approved = d
        .history
        .iter()
        .rev()
        .find(|s| s.state == DecisionState::Approved);
    let how = match (d.state, approved) {
        (DecisionState::Approved, Some(step)) => {
            format!("approved{}", by_program(step.channel))
        }
        (state, _) => state.as_str().to_owned(),
    };
    let replaced = d
        .replaced_by
        .as_ref()
        .map(|id| format!(" by {}", sanitize(id)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "  [{}] {}  ({how}{replaced})",
        d.note.id,
        sanitize_short(&d.note.text, 300)
    );
    if !d.note.to_review {
        return;
    }
    for about in &d.note.about {
        let what = match &about.state {
            AboutState::Same => continue,
            AboutState::Changed => "changed since".to_owned(),
            AboutState::Gone => "is gone".to_owned(),
            AboutState::Unknown => "could not be checked".to_owned(),
            AboutState::Moved { to } => format!("seems to be {} now", to.display()),
        };
        let _ = writeln!(out, "      to review: {} {what}", about.path.display());
    }
}

// Writing to a String cannot fail.
fn full(out: &mut String, d: &Decision) {
    line(out, d);
    if let Some(why) = &d.why {
        let _ = writeln!(out, "      why: {}", sanitize(why));
    }
    for other in &d.alternatives {
        let _ = writeln!(out, "      instead of: {}", sanitize(other));
    }
    for effect in &d.consequences {
        let _ = writeln!(out, "      so: {}", sanitize(effect));
    }
    if let Some(by) = &d.by {
        let _ = writeln!(out, "      decided by: {} (as written)", sanitize(by));
    }
    for about in &d.note.about {
        let _ = writeln!(out, "      about: {}", about.path.display());
    }
    if let Some(old) = &d.replaces {
        let _ = writeln!(out, "      takes the place of: {}", sanitize(old));
    }
    for step in &d.history {
        let reason = step
            .reason
            .as_ref()
            .map(|r| format!(": {}", sanitize(r)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "      - {}{}{reason}",
            step.state.as_str(),
            by_program(step.channel)
        );
    }
}

// Writing to a String cannot fail.
fn text(list: &Decisions, detailed: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Decisions about {}", sanitize(&list.root));
    if list.decisions.is_empty() {
        let _ = writeln!(
            out,
            "\nNone. rustcry decision <folder> \"...\" --why \"...\""
        );
    }
    for d in &list.decisions {
        if detailed {
            full(&mut out, d);
        } else {
            line(&mut out, d);
        }
    }
    out
}
