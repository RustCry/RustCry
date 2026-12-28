//! `rustcry talks`: the conversations with the AI kept about a folder.

use crate::{Failure, emit, notes::ago};
use rustcry_core::{
    envelope::ExitCode,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::Engine;
use serde::Serialize;
use std::{fmt::Write as _, path::Path};

#[derive(Serialize)]
struct Kept {
    number: u64,
    /// The name it is kept under.
    conversation: String,
    /// When it started, in seconds since 1970.
    started: i64,
    messages: u64,
    first_question: Option<String>,
}

#[derive(Serialize)]
struct Listed {
    conversations: Vec<Kept>,
}

#[derive(Serialize)]
struct Deleted {
    number: u64,
    conversation: String,
}

fn text(listed: &Listed) -> String {
    if listed.conversations.is_empty() {
        return "No conversation is kept about this folder.\n".to_owned();
    }
    let mut out = String::new();
    for talk in &listed.conversations {
        let first = talk.first_question.as_deref().unwrap_or_default();
        // Writing to a String cannot fail.
        let _ = writeln!(
            out,
            "{:>3}  {}  {}",
            talk.number,
            ago(talk.started),
            sanitize_short(&first.replace('\n', " "), 80)
        );
    }
    let _ = writeln!(
        out,
        "Go on with the last one: rustcry ask <folder> \"...\" --continue. Delete one: --delete <number>."
    );
    out
}

pub fn list(engine: &Engine, path: &Path, json: bool) -> Result<ExitCode, Failure> {
    let conversations = engine
        .conversations(path)?
        .into_iter()
        .map(|talk| Kept {
            number: talk.number,
            conversation: talk.id,
            started: talk.at_ms / 1000,
            messages: talk.messages,
            first_question: talk.question,
        })
        .collect();
    emit(json, "talks", Listed { conversations }, text)?;
    Ok(ExitCode::Ok)
}

pub fn delete(engine: &Engine, path: &Path, which: &str, json: bool) -> Result<ExitCode, Failure> {
    let talk = engine.find_conversation(path, which)?;
    engine.delete_conversation(path, &talk.id)?;
    let deleted = Deleted {
        number: talk.number,
        conversation: talk.id,
    };
    emit(json, "talks", deleted, |deleted| {
        format!(
            "Deleted conversation {} ({}).\n",
            deleted.number,
            sanitize(&deleted.conversation)
        )
    })?;
    Ok(ExitCode::Ok)
}
