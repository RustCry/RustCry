//! `rustcry status` and `/status`: where the work stands, in words.

use crate::{Failure, console::Lang, emit};
use rustcry_core::envelope::ExitCode;
use rustcry_engine::{Described, Engine, NextStep, Resume, Status};
use serde::Serialize;
use std::{fmt::Write as _, path::Path};

/// The answer of `rustcry status`.
#[derive(Serialize)]
struct Answer {
    #[serde(flatten)]
    status: Status,
    left: Resume,
}

/// The state and the next step, for a person.
/// `console` says whether the next step is named as a command of the console
/// or of the shell.
pub(crate) fn words(status: &Status, lang: Lang, console: bool) -> String {
    let t = |en, pt| lang.pick(en, pt);
    let mut out = String::new();
    // Writing to a String cannot fail, here and below.
    let tools = if !status.checked {
        t("not run yet", "ainda não correram")
    } else if status.changed {
        t(
            "run, but files changed since",
            "correram, mas há ficheiros mudados desde então",
        )
    } else {
        t("run", "correram")
    };
    let _ = writeln!(out, "{}: {tools}", t("Tools", "Ferramentas"));
    let _ = writeln!(
        out,
        "{}: {} {}, {} {}, {} {}",
        t("Open", "Em aberto"),
        status.tools,
        t("from the tools", "das ferramentas"),
        status.suspicions,
        t("suspected by the AI", "suspeitas da IA"),
        status.rejected,
        t("rejected", "rejeitadas")
    );
    if status.high > 0 {
        let _ = writeln!(
            out,
            "{}: {}",
            t("Of high severity, from both", "De gravidade alta, ao todo"),
            status.high
        );
    }
    if status.to_confirm + status.gone > 0 {
        let _ = writeln!(
            out,
            "{}: {} {}, {} {}",
            t("Code changed", "Código mudado"),
            status.to_confirm,
            t("suspicions to look at again", "suspeitas para rever"),
            status.gone,
            t("seen to be gone", "já não estão lá")
        );
    }
    if status.assessed > 0 {
        let _ = writeln!(
            out,
            "{}: {} {}, {} {}",
            t("Read by the AI", "Lidas pela IA"),
            status.assessed,
            t("of the tools", "das ferramentas"),
            status.false_alarms,
            t("it takes for false alarms", "parecem-lhe falso alarme")
        );
    }
    if status.routes > 0 {
        let _ = writeln!(
            out,
            "{}: {} {} {}",
            t(
                "Files that answer requests, read by the AI",
                "Ficheiros que respondem a pedidos, lidos pela IA"
            ),
            status.routes - status.unread,
            t("of", "de"),
            status.routes
        );
    }
    let described = match status.described {
        Described::Yes => t("described by you", "descrito por ti"),
        Described::Draft => t("a draft of the AI waits", "há um rascunho da IA à espera"),
        Described::No => t("not described", "por descrever"),
    };
    let _ = writeln!(out, "{}: {described}", t("The project", "O projeto"));
    let next = if console {
        next_in_console(status.next, lang)
    } else {
        next_in_shell(status.next).to_owned()
    };
    let _ = write!(out, "{}: {next}", t("Next", "A seguir"));
    out
}

fn next_in_console(next: NextStep, lang: Lang) -> String {
    let t = |en, pt| lang.pick(en, pt);
    match next {
        NextStep::Check => t(
            "/audit to investigate with the AI, or /check for the tools alone",
            "/audit para investigar com a IA, ou /check só com as ferramentas",
        ),
        NextStep::CheckAgain => t("/check, the files changed", "/check, os ficheiros mudaram"),
        NextStep::Verify => t(
            "/audit again, to see what is still there after the changes",
            "/audit again, para ver o que continua lá depois das mudanças",
        ),
        NextStep::Audit => t(
            "/audit: no AI has read the code yet",
            "/audit: nenhuma IA leu ainda o código",
        ),
        NextStep::ReadTheRest => t(
            "ask the AI to go on: there are files it has not read",
            "pede à IA para continuar: há ficheiros que não leu",
        ),
        NextStep::Confirm => t(
            "/profile to see what the AI took the project to be, /profile ok to confirm",
            "/profile para ver o que a IA entendeu do projeto, /profile ok para confirmar",
        ),
        NextStep::Review => t(
            "/findings to review them, /reject <number> <reason> to reject one",
            "/findings para as rever, /reject <número> <motivo> para rejeitar uma",
        ),
        NextStep::Report => t("/export writes the report", "/export escreve o relatório"),
    }
    .to_owned()
}

/// The command line is in English only.
fn next_in_shell(next: NextStep) -> &'static str {
    match next {
        NextStep::Check => {
            "`rustcry audit` to investigate with the AI, or `rustcry check` for the tools alone"
        }
        NextStep::CheckAgain => "`rustcry check`, the files changed",
        NextStep::Verify => {
            "`rustcry audit --focus again`, to see what is still there after the changes"
        }
        NextStep::Audit => "`rustcry audit`: no AI has read the code yet",
        NextStep::ReadTheRest => {
            "`rustcry ask . --continue \"go on with what you have not read\"`: there are files it has not read"
        }
        NextStep::Confirm => {
            "`rustcry status` to see what the AI took the project to be, \
             `rustcry note <folder> \"<description>\" --as profile` to say it in your words"
        }
        NextStep::Review => {
            "`rustcry findings` to go through them, \
             `rustcry findings --id <id> --reject \"<why>\"` to reject one"
        }
        NextStep::Report => "`rustcry report` writes the report",
    }
}

/// `rustcry status`: where the work was left and what would come next.
pub fn run(
    engine: &Engine,
    path: &Path,
    about: Option<&Path>,
    json: bool,
) -> Result<ExitCode, Failure> {
    let answer = Answer {
        status: engine.status(path)?,
        left: engine.resume(path, about)?,
    };
    emit(json, "status", answer, |answer| {
        format!(
            "{}\n{}\n",
            crate::notes::text(&answer.left),
            words(&answer.status, Lang::En, false)
        )
    })?;
    Ok(ExitCode::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn status_shell_hints_parse_as_complete_commands() {
        for next in [
            NextStep::Check,
            NextStep::CheckAgain,
            NextStep::Verify,
            NextStep::Audit,
            NextStep::ReadTheRest,
            NextStep::Confirm,
            NextStep::Review,
            NextStep::Report,
        ] {
            let hint = next_in_shell(next);
            for command in hint.split('`').skip(1).step_by(2) {
                let command = command
                    .replace("\"go on with what you have not read\"", "continue")
                    .replace("\"<description>\"", "example.com")
                    .replace("\"<why>\"", "example.com");
                let parsed = crate::Cli::try_parse_from(command.split_whitespace());
                assert!(parsed.is_ok(), "{hint}: {:?}", parsed.err());
            }
        }
    }
}
