//! `rustcry check` and `rustcry findings`.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::{Envelope, ExitCode},
    map::State,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Channel, Detail, Engine, EngineError, Listed, Report, Verdict};
use std::{collections::BTreeMap, fmt::Write as _, path::Path};

/// Most findings and suppressions printed for people.
const SHOWN: usize = 30;

fn exit_of(verdict: &Verdict) -> ExitCode {
    match verdict {
        Verdict::Quiet => ExitCode::Ok,
        Verdict::Findings => ExitCode::Findings,
        Verdict::Incomplete(_) => ExitCode::Error,
    }
}

pub fn run(
    engine: &Engine,
    path: &Path,
    only: Option<&str>,
    json: bool,
) -> Result<ExitCode, Failure> {
    let report = match engine.check(path, only) {
        // Downloading needs the network, which the person has to ask for.
        Err(error @ EngineError::NeedsInstall(_)) => {
            if json {
                let envelope = Envelope::<()>::failure("check", error.code(), error.to_string());
                let out = serde_json::to_string_pretty(&envelope)
                    .map(rustcry_core::text::json_safe)
                    .map_err(|e| Failure::new("output", e))?;
                crate::print(&format!("{out}\n"))?;
            } else {
                eprintln!("{error}");
            }
            return Ok(ExitCode::NeedsAuthorization);
        }
        other => other?,
    };
    answer("check", report, json)
}

/// Shows a report, as a failure when part of what it should hold is not there.
fn answer(command: &'static str, report: Report, json: bool) -> Result<ExitCode, Failure> {
    let verdict = report.verdict();
    match &verdict {
        Verdict::Incomplete(message) if json => {
            let envelope = Envelope::partial(command, report, "incomplete", message.clone());
            let out = serde_json::to_string_pretty(&envelope)
                .map(rustcry_core::text::json_safe)
                .map_err(|e| Failure::new("output", e))?;
            crate::print(&format!("{out}\n"))?;
        }
        Verdict::Incomplete(message) => {
            crate::print(&text(&report))?;
            eprintln!("error: {}", sanitize(message));
        }
        _ => emit(json, command, report, text)?,
    }
    Ok(exit_of(&verdict))
}

pub fn findings(engine: &Engine, path: &Path, json: bool) -> Result<ExitCode, Failure> {
    answer("findings", engine.findings(path)?, json)
}

pub fn finding(engine: &Engine, path: &Path, id: &str, json: bool) -> Result<ExitCode, Failure> {
    emit(json, "findings", engine.finding(path, id)?, detail_text)?;
    Ok(ExitCode::Ok)
}

pub fn decide(
    engine: &Engine,
    path: &Path,
    id: &str,
    reject: Option<&str>,
    json: bool,
) -> Result<ExitCode, Failure> {
    let detail = engine.decide(path, id, reject, crate::channel())?;
    let done = if reject.is_some() {
        "Rejected. It is kept, and no longer counts while the code it is about stays the same."
    } else {
        "Open again."
    };
    emit(json, "findings", detail, |d| {
        format!("{done}\n\n{}", detail_text(d))
    })?;
    Ok(ExitCode::Ok)
}

pub(crate) fn detail_text(detail: &Detail) -> String {
    let mut out = String::new();
    write_finding(&mut out, &detail.finding, detail.same_cause.len());
    // Writing to a String cannot fail.
    if let Some(said) = rustcry_engine::said(&detail.finding.finding) {
        for (part, text) in [
            ("What someone could do", said.impact),
            ("To confirm", said.confirm),
            ("What to change", said.change),
            ("Certainty of the AI", said.confidence),
        ] {
            let _ = writeln!(out, "\n{part}: {}", sanitize(text));
        }
    } else if let Some(message) = &detail.finding.finding.message {
        let _ = writeln!(out, "\nIn full: {}", sanitize(message));
    }
    if let Some(e) = &detail.explanation {
        let _ = writeln!(out, "\nFrom the module:");
        for (part, text) in [
            ("What it is", &e.what),
            ("Why it matters", &e.why),
            ("How to fix it", &e.fix),
            ("How to confirm", &e.confirm),
        ] {
            let _ = writeln!(out, "  {part}: {}", sanitize(text));
        }
    }
    if !detail.same_cause.is_empty() {
        let _ = writeln!(out, "\nSame cause:");
        for item in &detail.same_cause {
            let _ = writeln!(
                out,
                "  [{}] {}",
                item.id,
                sanitize_short(&item.finding.title, 160)
            );
        }
    }
    out
}

// Writing to a String cannot fail.
fn write_runs(out: &mut String, output: &Report) {
    for run in &output.ran {
        let name = sanitize(&run.module);
        if let Some(error) = &run.error {
            let _ = writeln!(out, "{name}: NO RESULT. {}", sanitize_short(error, 300));
            continue;
        }
        let _ = writeln!(
            out,
            "{name}: checked {} files, {} new, {} no longer reported, {} to confirm",
            run.files, run.new, run.no_longer_reported, run.to_confirm
        );
        if run.category.is_some() {
            let _ = writeln!(out, "  DID NOT FINISH as it should");
        }
        for reason in &run.reasons {
            let _ = writeln!(out, "  not everything: {}", sanitize_short(reason, 200));
        }
    }
    if !output.not_installed.is_empty() {
        let _ = writeln!(
            out,
            "not installed, so not run: {}",
            sanitize(&output.not_installed.join(", "))
        );
    }
}

fn write_finding(out: &mut String, item: &Listed, others: usize) {
    let f = &item.finding;
    let place = match f.line {
        Some(line) => format!("{}:{line}", f.path.display()),
        None => f.path.display(),
    };
    let severity = f.severity.as_str().to_uppercase();
    let _ = writeln!(out, "  {severity:<6} {place}  [{}]", item.id);
    let _ = writeln!(
        out,
        "         {} ({}: {})",
        sanitize_short(&f.title, 160),
        if f.module == rustcry_engine::AI_MODULE {
            "a suspicion of the AI, not proven".to_owned()
        } else {
            sanitize(&f.module)
        },
        sanitize(&f.rule)
    );
    let said = rustcry_engine::said(f).map(|said| said.impact);
    if let Some(message) = said.or(f.message.as_deref()) {
        let _ = writeln!(out, "         {}", sanitize_short(message, 160));
    }
    if let Some(opinion) = &item.opinion {
        let _ = writeln!(
            out,
            "         an AI read it ({}, not verified): {}",
            opinion.reading.as_str().replace('_', " "),
            sanitize_short(&opinion.why, 200)
        );
    }
    if let Some(why) = item.why {
        let _ = writeln!(out, "         to confirm: {why}");
    }
    if let Some(rejected) = &item.rejected {
        let why = sanitize_short(&rejected.reason, 160);
        let by = match rejected.channel {
            Channel::Terminal => "",
            Channel::Program => " (written through a program)",
            Channel::Ai => " (written by the AI)",
        };
        let _ = writeln!(out, "         rejected: {why}{by}");
    }
    if let Some(note) = &item.note {
        let _ = writeln!(out, "         note: {}", sanitize(note));
    }
    if others > 0 {
        let _ = writeln!(out, "         {others} more result(s) with the same cause");
    }
}

pub(crate) fn text(output: &Report) -> String {
    let mut out = String::new();
    write_runs(&mut out, output);

    // One entry for each cause, with its most severe result.
    let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
    for item in &output.findings {
        *sizes.entry(&item.cause).or_default() += 1;
    }
    let causes: Vec<(&Listed, usize)> = output
        .findings
        .iter()
        .filter(|f| f.id == f.cause)
        .map(|first| {
            let all = sizes.get(first.cause.as_str()).copied().unwrap_or(1);
            (first, all.saturating_sub(1))
        })
        .collect();
    // Listed last, so that what is open comes first.
    let rejected = causes.iter().filter(|(f, _)| f.rejected.is_some()).count();
    let current = causes
        .iter()
        .filter(|(f, _)| !f.stale && f.rejected.is_none())
        .count();
    let older = causes.len() - current - rejected;
    if current == 0 {
        let _ = writeln!(
            out,
            "\nNothing current is reported. This only covers what is listed below as done."
        );
    } else {
        let _ = writeln!(
            out,
            "\n{current} thing(s) to look at in {}:",
            sanitize(&output.root)
        );
    }
    for (number, (item, others)) in causes.iter().take(SHOWN).enumerate() {
        if number == current && older > 0 {
            let _ = writeln!(out, "\n{older} from before, to be confirmed:");
        }
        if number == current + older {
            let _ = writeln!(out, "\n{rejected} you rejected:");
        }
        write_finding(&mut out, item, *others);
    }
    if causes.len() > SHOWN {
        let _ = writeln!(
            out,
            "  … and {} more, {older} from before in all (use --json to see all)",
            causes.len() - SHOWN
        );
    }

    if !output.suppressions.is_empty() {
        let _ = writeln!(
            out,
            "\nThe project asks tools to look away here. It was not obeyed:"
        );
        for s in output.suppressions.iter().take(SHOWN) {
            let _ = writeln!(out, "  {}: {}", s.path.display(), sanitize(&s.what));
        }
        if output.suppressions.len() > SHOWN {
            let _ = writeln!(out, "  … and {} more", output.suppressions.len() - SHOWN);
        }
    }

    let _ = writeln!(out, "\nWhat was checked:");
    for line in &output.coverage {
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
