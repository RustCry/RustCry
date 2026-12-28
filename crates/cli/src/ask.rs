//! `rustcry ask`: one question to the AI about a folder.

use crate::{Failure, console, emit};
use rustcry_agent::{AgentError, Cancel, CheckRequest, Conversation, Person, Step};
use rustcry_core::{
    envelope::ExitCode,
    finding::RunStatus,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Engine, Progress};
use serde::Serialize;
use std::{fmt::Write as _, path::Path};

#[derive(Serialize)]
struct Asked {
    /// The name the conversation is kept under.
    conversation: String,
    provider: String,
    model: String,
    /// What the AI did, in order.
    steps: Vec<String>,
    answer: String,
}

fn text(asked: &Asked) -> String {
    let mut out = format!(
        "AI ({}, {}) answered:\n\n",
        sanitize(&asked.provider),
        sanitize(&asked.model)
    );
    // Set apart, so that nothing the AI wrote passes for a line of RustCry.
    for line in asked.answer.lines() {
        // Writing to a String cannot fail.
        let row = format!("  {}", sanitize(line));
        let _ = writeln!(out, "{}", row.trim_end());
    }
    out
}

/// The person, who answered beforehand and reads what happens as it happens.
struct Told {
    allow_check: bool,
    steps: Vec<String>,
}

impl Told {
    fn say(&mut self, line: String) {
        eprintln!("{line}");
        self.steps.push(line);
    }
}

impl Person for Told {
    fn approve(&mut self, request: &CheckRequest) -> bool {
        self.say(format!(
            "the AI asks to run the security tools over this project; its reason, not verified: {}",
            sanitize(&request.why)
        ));
        self.say(
            if self.allow_check {
                "allowed by --allow-check"
            } else {
                "not allowed: give --allow-check to let it"
            }
            .to_owned(),
        );
        self.allow_check
    }

    fn saw(&mut self, step: &Step) {
        match step {
            Step::Checking(Progress::Reading) => self.say("reading the folder".to_owned()),
            Step::Checking(Progress::Started { module, number, of }) => {
                self.say(format!("{} ({number} of {of})", sanitize(module)));
            }
            Step::Checking(Progress::Ended { module, status }) => {
                let how = match status {
                    RunStatus::Complete => "done",
                    RunStatus::Partial => "done, not covering everything",
                    RunStatus::Failed => "no result",
                };
                self.say(format!("{}: {how}", sanitize(module)));
            }
            Step::CheckFailed { why } => {
                self.say(format!("the check could not run: {}", sanitize(why)));
                self.say("rustcry doctor says what this computer is missing".to_owned());
            }
            other => {
                if let Some(words) = console::step_in_english(other) {
                    self.say(words);
                }
                if let Step::Noted { text } | Step::Drafted { text } = other {
                    self.say(format!("  {}", sanitize(text)));
                }
            }
        }
    }
}

fn failed(error: AgentError) -> Failure {
    match error {
        AgentError::Engine(error) => error.into(),
        AgentError::EmptyQuestion | AgentError::TooLong => Failure::new("usage", error),
        AgentError::Provider(error) => Failure::new("ai", error),
    }
}

pub fn run(
    engine: &Engine,
    path: &Path,
    question: &str,
    allow_check: bool,
    go_on: bool,
    json: bool,
) -> Result<ExitCode, Failure> {
    if question.trim().is_empty() {
        return Err(failed(AgentError::EmptyQuestion));
    }
    let last = go_on.then(|| engine.last_conversation(path)).transpose()?;
    let mut conversation = match &last {
        Some(last) => Conversation::resume(engine.clone(), path, &last.id),
        None => Conversation::new(engine.clone(), path),
    }
    .map_err(failed)?;
    let program = console::ai_program();
    let mut ai = rustcry_agent::provider(
        path,
        engine.data_dir(),
        console::answer_language(),
        &program,
        console::bridge_command(),
    )
    .map_err(|error| failed(error.into()))?;
    let (name, company) = console::who(&program);
    eprintln!(
        "The question, and filtered extracts of this project, go to {name} ({company}) with your account."
    );
    // Which one is said: the person did not pick it by name.
    if let Some(last) = &last {
        let first = last.question.as_deref().unwrap_or_default();
        eprintln!(
            "Going on with conversation {}: {}",
            last.number,
            sanitize_short(&first.replace('\n', " "), 80)
        );
        eprintln!("Its last questions and answers are sent again, filtered again.");
    }
    let mut person = Told {
        allow_check,
        steps: Vec::new(),
    };
    let answer = conversation
        .ask(question, ai.as_mut(), &mut person, &Cancel::default())
        .map_err(failed)?;
    let asked = Asked {
        conversation: conversation.id().unwrap_or_default().to_owned(),
        provider: ai.name(),
        model: ai.model(),
        steps: person.steps,
        answer: answer.text,
    };
    emit(json, "ask", asked, text)?;
    Ok(ExitCode::Ok)
}
