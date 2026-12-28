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

/// How the AI is reached by one command, over what was chosen in the console.
#[derive(clap::Args)]
pub struct AiArgs {
    /// Agree to send the question and filtered extracts of this project to the
    /// company of the AI. Not needed when the console already has your yes.
    #[arg(long)]
    allow_send: bool,
    /// Let the AI run the tools over the project.
    #[arg(long)]
    allow_check: bool,
    /// The program of the AI, such as codex2 or claude.
    #[arg(long, value_name = "PROGRAM")]
    account: Option<String>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    effort: Option<String>,
}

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
    /// What the console was told: the tools of RustCry need no yes.
    may_check: bool,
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
        if self.may_check && !request.own {
            return true;
        }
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

fn refused(why: &str) -> Failure {
    Failure::new("needs_authorisation", anyhow::anyhow!("{why}"))
}

pub fn run(
    engine: &Engine,
    path: &Path,
    question: &str,
    args: &AiArgs,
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
    let chosen = console::chosen();
    // Naming a program in the environment is choosing it too.
    let program = args
        .account
        .clone()
        .or_else(|| Some(chosen.ai_program.clone()).filter(|p| !p.is_empty()))
        .or_else(|| {
            let named = |a: &&rustcry_agent::Adapter| std::env::var_os(a.variable).is_some();
            rustcry_agent::ADAPTERS
                .iter()
                .find(named)
                .map(|a| a.program.to_owned())
        })
        .ok_or_else(|| refused("no AI is chosen: run rustcry and choose one, or pass --account"))?;
    // What runs is what the variable names, so the yes has to be for that.
    let variable = rustcry_agent::adapter(&program).variable;
    let program = match std::env::var(variable).ok().filter(|v| !v.is_empty()) {
        Some(named) if args.account.as_ref().is_some_and(|a| *a != named) => {
            return Err(refused(&format!(
                "nothing was sent: {variable} names another program than --account"
            )));
        }
        Some(named) => named,
        None => program,
    };
    let folder = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    if !args.allow_send && !chosen.may_send(&folder, &program) {
        let (name, company) = console::who(&program);
        return Err(refused(&format!(
            "nothing was sent: the question and filtered extracts of this project would go to {name} ({company}) with your account. Say yes with --allow-send, or in the console"
        )));
    }
    let mut ai = rustcry_agent::provider(
        path,
        engine.data_dir(),
        console::answer_language(),
        &program,
        console::bridge_command(),
    )
    .map_err(|error| failed(error.into()))?;
    let own = |given: &Option<String>, kept: &str| {
        let kept = Some(kept.to_owned()).filter(|k| !k.is_empty() && program == chosen.ai_program);
        given.clone().or(kept)
    };
    ai.prefer(
        own(&args.model, &chosen.ai_model),
        own(&args.effort, &chosen.ai_effort),
    );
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
        allow_check: args.allow_check,
        may_check: chosen.ai_may_check,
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
