//! What can be typed in the console.

use super::settings::Lang;

/// A command, with what the help says about it.
pub struct Spec {
    pub name: &'static str,
    pub takes: &'static str,
    english: &'static str,
    portuguese: &'static str,
}

impl Spec {
    /// Whether it cannot run without something after it.
    pub fn needs_more(&self) -> bool {
        self.takes.starts_with('<')
    }

    /// What follows it, as the help shows it.
    pub fn after(&self, lang: Lang) -> &'static str {
        if lang == Lang::En {
            return self.takes;
        }
        match self.takes {
            "[module]" => "[ferramenta]",
            "<module>" => "<ferramenta>",
            "<number>" => "<número>",
            "<number> <reason>" => "<número> <motivo>",
            "<text>" => "<texto>",
            "<path>" => "<pasta>",
            "<name>" => "<nome>",
            "[number]" => "[número]",
            "[text | ok]" => "[texto | ok]",
            "[file]" => "[ficheiro]",
            "[focus]" => "[foco]",
            "[name]" => "[nome]",
            "[level]" => "[nível]",
            "[delete <number>]" => "[delete <número>]",
            other => other,
        }
    }

    pub fn help(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::En => self.english,
            Lang::Pt => self.portuguese,
        }
    }
}

const fn spec(
    name: &'static str,
    takes: &'static str,
    english: &'static str,
    portuguese: &'static str,
) -> Spec {
    Spec {
        name,
        takes,
        english,
        portuguese,
    }
}

pub const COMMANDS: &[Spec] = &[
    spec(
        "open",
        "",
        "read the folder; nothing in it is run",
        "ler a pasta; nada dela é executado",
    ),
    spec(
        "audit",
        "[focus]",
        "the AI investigates, with a focus",
        "a IA investiga, com um foco",
    ),
    spec(
        "status",
        "",
        "where the work stands and what is next",
        "onde se está e o que vem a seguir",
    ),
    spec(
        "check",
        "[module]",
        "look for flaws, in closed rooms",
        "procurar falhas, em salas fechadas",
    ),
    spec(
        "findings",
        "",
        "open the Findings tab",
        "abrir a aba Falhas",
    ),
    spec(
        "why",
        "<number>",
        "explain one finding",
        "explicar uma falha",
    ),
    spec(
        "report",
        "",
        "everything about what was found and checked",
        "tudo o que foi visto, por extenso",
    ),
    spec(
        "reject",
        "<number> <reason>",
        "say a finding is not a problem",
        "dizer que uma falha não é problema",
    ),
    spec(
        "reopen",
        "<number>",
        "take a rejection back",
        "voltar atrás numa rejeição",
    ),
    spec("map", "", "open the Coverage tab", "abrir a aba Cobertura"),
    spec(
        "goal",
        "<text>",
        "say what the work is for",
        "dizer para que é o trabalho",
    ),
    spec("note", "<text>", "keep a note", "guardar uma nota"),
    spec(
        "profile",
        "[text | ok]",
        "what the project is; ok takes the AI draft",
        "o que é o projeto; ok aceita o rascunho",
    ),
    spec(
        "todo",
        "<text>",
        "keep something to do",
        "guardar algo por fazer",
    ),
    spec(
        "export",
        "[file]",
        "write the report to a file",
        "escrever o relatório num ficheiro",
    ),
    spec(
        "talks",
        "[delete <number>]",
        "list the AI chats, or delete one",
        "listar as conversas com a IA, ou apagar uma",
    ),
    spec(
        "continue",
        "[number]",
        "go on with an AI chat, or the last one",
        "continuar uma conversa, ou a última",
    ),
    spec(
        "folder",
        "<path>",
        "work on another folder",
        "trabalhar noutra pasta",
    ),
    spec(
        "tools",
        "",
        "open the Coverage tab",
        "abrir a aba Cobertura",
    ),
    spec(
        "install",
        "<name>",
        "download a tool",
        "descarregar uma ferramenta",
    ),
    spec(
        "doctor",
        "",
        "what this machine has",
        "o que este computador tem",
    ),
    spec(
        "clear",
        "",
        "clear the screen, end the AI chat",
        "limpar o ecrã, acabar a conversa com a IA",
    ),
    spec(
        "settings",
        "",
        "language, colours and use",
        "idioma, cores e forma de usar",
    ),
    spec(
        "setup",
        "",
        "set up again: language, AI, tools",
        "configurar: idioma, IA e ferramentas",
    ),
    spec(
        "account",
        "",
        "choose which AI and account",
        "escolher a IA e a conta",
    ),
    spec(
        "model",
        "[name]",
        "choose the model of the AI",
        "escolher o modelo da IA",
    ),
    spec(
        "effort",
        "[level]",
        "how long the AI thinks",
        "quanto tempo a IA pensa",
    ),
    spec("help", "", "commands and keys", "comandos e teclas"),
    spec("quit", "", "leave", "sair"),
];

/// What a line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// The first screens, from the start or from the choice of the AI.
    Setup,
    Account,
    Model(Option<String>),
    Effort(Option<String>),
    Open,
    Check(Option<String>),
    /// Have the AI investigate; without a focus, say which there are.
    Audit(Option<String>),
    Status,
    Findings,
    Report,
    Why(String),
    Reject {
        which: String,
        why: String,
    },
    Reopen(String),
    Map,
    Goal(String),
    Note(String),
    Todo(String),
    /// Show, say or confirm what the project is.
    Profile(Option<String>),
    /// Write the report, to this file or a new one.
    Export(Option<String>),
    Talks,
    /// Delete the conversation with this number.
    Forget(String),
    /// Go on with that conversation, or else the last one.
    Continue(Option<String>),
    Folder(String),
    Tools,
    Install(String),
    Doctor,
    Clear,
    Settings,
    Help,
    Quit,
    /// Anything written without `/`: a question to the AI.
    Ask(String),
}

/// Reads one line. The error says what to type instead.
pub fn parse(line: &str, lang: Lang) -> Result<Command, String> {
    let line = line.trim();
    let Some(line) = line.strip_prefix('/') else {
        // A command written without its slash is not sent to anyone.
        let word = line.to_lowercase();
        if COMMANDS.iter().any(|c| c.name == word) {
            return Err(format!(
                "{} /{word}. {}",
                lang.pick("To run it, type", "Para o correr, escreve"),
                lang.pick(
                    "To ask the AI, write a whole sentence.",
                    "Para perguntar à IA, escreve uma frase."
                )
            ));
        }
        return Ok(Command::Ask(line.to_owned()));
    };
    let (name, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(n, r)| (n, r.trim()));
    let name = name.to_lowercase();
    let Some(spec) = COMMANDS.iter().find(|c| c.name == name) else {
        return Err(match closest(&name) {
            Some(near) => format!(
                "{} /{name}. {} /{near}?",
                lang.pick("There is no", "Não existe"),
                lang.pick("Did you mean", "Querias dizer")
            ),
            None => format!(
                "{} /{name}. {}",
                lang.pick("There is no", "Não existe"),
                lang.pick(
                    "Type /help to see what there is.",
                    "Escreve /help para ver o que há."
                )
            ),
        });
    };
    let usage = || {
        format!(
            "{} /{} {}",
            lang.pick("Type:", "Escreve:"),
            spec.name,
            spec.after(lang)
        )
    };
    let needed = || {
        (!rest.is_empty())
            .then(|| rest.to_owned())
            .ok_or_else(usage)
    };
    // A command that takes nothing does not quietly ignore what follows it.
    if spec.takes.is_empty() && !rest.is_empty() {
        return Err(format!(
            "/{name} {}",
            lang.pick("takes nothing after it.", "não leva nada a seguir.")
        ));
    }
    let given = || (!rest.is_empty()).then(|| rest.to_owned());
    Ok(match spec.name {
        "open" => Command::Open,
        "audit" => Command::Audit((!rest.is_empty()).then(|| rest.to_owned())),
        "status" => Command::Status,
        "check" => Command::Check((!rest.is_empty()).then(|| rest.to_owned())),
        "findings" => Command::Findings,
        "why" => Command::Why(needed()?),
        "report" => Command::Report,
        "reject" => {
            let (which, why) = rest.split_once(char::is_whitespace).ok_or_else(usage)?;
            Command::Reject {
                which: which.to_owned(),
                why: why.trim().to_owned(),
            }
        }
        "reopen" => Command::Reopen(needed()?),
        "map" => Command::Map,
        "goal" => Command::Goal(needed()?),
        "note" => Command::Note(needed()?),
        "todo" => Command::Todo(needed()?),
        "profile" => Command::Profile((!rest.is_empty()).then(|| rest.to_owned())),
        "export" => Command::Export((!rest.is_empty()).then(|| rest.to_owned())),
        "talks" if rest.is_empty() => Command::Talks,
        "talks" => match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["delete", which] => Command::Forget((*which).to_owned()),
            _ => return Err(usage()),
        },
        "continue" => Command::Continue((!rest.is_empty()).then(|| rest.to_owned())),
        "folder" => Command::Folder(needed()?),
        "tools" => Command::Tools,
        "install" => Command::Install(needed()?),
        "doctor" => Command::Doctor,
        "clear" => Command::Clear,
        "settings" => Command::Settings,
        "setup" => Command::Setup,
        "account" => Command::Account,
        "model" => Command::Model(given()),
        "effort" => Command::Effort(given()),
        "quit" => Command::Quit,
        _ => Command::Help,
    })
}

/// The command a mistyped name was most likely meant to be.
fn closest(name: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .map(|c| (distance(name, c.name), c.name))
        .min_by_key(|(far, _)| *far)
        .filter(|(far, near)| *far <= 2 && *far < near.len())
        .map(|(_, near)| near)
}

/// How many letters have to change to turn one word into the other.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.chars().enumerate() {
        let mut before = i;
        let mut left = i + 1;
        for (cell, to) in row.iter_mut().skip(1).zip(&b) {
            let above = *cell;
            left = (before + usize::from(from != *to))
                .min(above + 1)
                .min(left + 1);
            before = above;
            *cell = left;
        }
        if let Some(first) = row.first_mut() {
            *first = i + 1;
        }
    }
    row.last().copied().unwrap_or(0)
}

/// The commands that begin like what is being typed, while it is still a name.
/// A name typed in full comes first.
pub fn matching(input: &str) -> Vec<&'static Spec> {
    match input.strip_prefix('/') {
        Some(start) if !start.contains(char::is_whitespace) => {
            let start = start.to_lowercase();
            let mut found: Vec<_> = COMMANDS
                .iter()
                .filter(|c| c.name.starts_with(&start))
                .collect();
            found.sort_by_key(|c| c.name != start);
            found
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_as_commands() {
        assert_eq!(parse(" /check ", Lang::En), Ok(Command::Check(None)));
        assert_eq!(parse("/CHECK", Lang::En), Ok(Command::Check(None)));
        assert_eq!(
            parse("/reject 2 only used in tests", Lang::En),
            Ok(Command::Reject {
                which: "2".into(),
                why: "only used in tests".into()
            })
        );
        assert_eq!(
            parse("/note first\nsecond", Lang::En),
            Ok(Command::Note("first\nsecond".into()))
        );
        assert!(
            parse("Check", Lang::En)
                .unwrap_err()
                .contains("type /check")
        );
        assert_eq!(
            parse(" check the login ", Lang::En),
            Ok(Command::Ask("check the login".into()))
        );
        assert!(
            parse("/chek", Lang::En)
                .unwrap_err()
                .contains("mean /check?")
        );
        assert!(parse("/zzzzzz", Lang::En).unwrap_err().contains("/help"));
        assert!(
            parse("/reject 2", Lang::En)
                .unwrap_err()
                .contains("<reason>")
        );
        assert!(
            parse("/open here", Lang::En)
                .unwrap_err()
                .contains("takes nothing")
        );
    }

    #[test]
    fn conversations_are_listed_gone_on_with_and_deleted() {
        for (line, command) in [
            ("/talks", Command::Talks),
            ("/talks delete 3", Command::Forget("3".into())),
            ("/continue", Command::Continue(None)),
            ("/continue 2", Command::Continue(Some("2".into()))),
        ] {
            assert_eq!(parse(line, Lang::En), Ok(command), "{line}");
        }
        for line in ["/talks delete", "/talks 3", "/talks delete 1 2"] {
            let said = parse(line, Lang::En).unwrap_err();
            assert!(said.contains("/talks [delete <number>]"), "{line}: {said}");
        }
    }

    #[test]
    fn a_started_name_is_offered_in_full() {
        let names: Vec<_> = matching("/re").iter().map(|c| c.name).collect();
        assert_eq!(names, ["report", "reject", "reopen"]);
        assert!(matching("/reject 2").is_empty());
        assert!(matching("hello").is_empty());
    }

    #[test]
    fn what_follows_a_command_is_named_in_the_chosen_language() {
        for spec in COMMANDS {
            let shown = spec.after(Lang::Pt);
            assert!(
                spec.takes.is_empty() || shown != spec.takes,
                "{}",
                spec.takes
            );
        }
    }
}
