//! The conversation with the AI, on a thread of its own: it lives from the first
//! question until the conversation ends, so that the screen never freezes and
//! the AI remembers what was said.

use super::{
    app::App,
    settings::Lang,
    words,
    worker::{self, Job, Message, Outcome},
};
use rustcry_agent::{
    AgentError, Cancel, CheckRequest, Conversation, Language, Person, Provider, ProviderError, Step,
};
use rustcry_engine::{Engine, EngineError, Reading, Report};
use std::{
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// How long leaving waits for the program of the AI to end.
const GRACE: Duration = Duration::from_secs(3);

/// Makes the AI of one conversation about a folder.
pub type Maker =
    Arc<dyn Fn(&Path, Lang, &str) -> Result<Box<dyn Provider>, ProviderError> + Send + Sync>;

/// The language the AI is asked to answer in.
pub fn language(lang: Lang) -> Language {
    match lang {
        Lang::En => Language::English,
        Lang::Pt => Language::Portuguese,
    }
}

/// The program of the AI that was chosen, as the person installed it, working
/// in an empty folder of `data`.
pub fn installed(data: PathBuf) -> Maker {
    Arc::new(move |folder, lang, program| {
        let bridge = super::bridge_command();
        rustcry_agent::provider(folder, &data, language(lang), program, bridge)
    })
}

struct Asked {
    question: String,
    /// The stored conversation to go on with, when this one begins.
    resume: Option<String>,
    stop: Arc<AtomicBool>,
}

/// What the AI of a conversation began with.
#[derive(Clone, PartialEq, Eq)]
struct Chosen {
    lang: Lang,
    program: String,
    model: Option<String>,
    effort: Option<String>,
    memory: u32,
}

/// The conversation now open.
struct Live {
    /// Which of the console's conversations it is.
    number: u64,
    chosen: Chosen,
    asks: mpsc::Sender<Asked>,
    /// The flag of the last question.
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
}

/// Starts the work of the console: jobs of the engine and questions to the AI.
pub struct Talks {
    engine: Engine,
    send: mpsc::Sender<Message>,
    maker: Maker,
    live: Option<Live>,
    /// Conversations that are ending.
    ended: Vec<thread::JoinHandle<()>>,
}

impl Talks {
    pub fn new(engine: Engine, send: mpsc::Sender<Message>, maker: Maker) -> Self {
        Self {
            engine,
            send,
            maker,
            live: None,
            ended: Vec::new(),
        }
    }

    /// Starts what the console asked for.
    pub fn start(&mut self, app: &App, job: Job, stop: Arc<AtomicBool>) {
        let lang = app.settings.language;
        match job {
            Job::Ask(question) => {
                let asked = Asked {
                    question,
                    resume: app.continuing.clone(),
                    stop,
                };
                let set = |value: &str| (!value.is_empty()).then(|| value.to_owned());
                let chosen = Chosen {
                    lang,
                    program: app.ai_program(),
                    model: set(&app.settings.ai_model),
                    effort: set(&app.settings.ai_effort),
                    memory: app.settings.tool_memory_mib,
                };
                self.ask(app.conversation, &app.folder, chosen, asked);
            }
            job => {
                let done = if app.is_aside(&stop) {
                    Message::Read
                } else {
                    Message::Done
                };
                worker::start(
                    self.engine
                        .clone()
                        .with_tool_memory(app.settings.tool_memory_mib),
                    app.folder.clone(),
                    job,
                    lang,
                    stop,
                    self.send.clone(),
                    done,
                );
            }
        }
    }

    /// Ends the conversation the console is done with, and with it the program
    /// of the AI.
    pub fn follow(&mut self, number: u64) {
        if self.live.as_ref().is_some_and(|l| l.number != number) {
            self.retire();
        }
    }

    fn retire(&mut self) {
        // Without anyone to ask it, the thread ends and takes the AI with it.
        if let Some(live) = self.live.take() {
            self.ended.push(live.thread);
        }
        self.ended.retain(|thread| !thread.is_finished());
    }

    fn ask(&mut self, number: u64, folder: &Path, chosen: Chosen, asked: Asked) {
        let lang = chosen.lang;
        self.follow(number);
        // The AI was told which language to answer in when it began, and it
        // runs with the account, the model and the effort it began with.
        let other = self.live.as_ref().is_some_and(|l| l.chosen != chosen);
        if other {
            self.retire();
        }
        let live = self.live.get_or_insert_with(|| {
            let (asks, received) = mpsc::channel();
            let talk = Talk {
                engine: self.engine.clone().with_tool_memory(chosen.memory),
                folder: folder.to_owned(),
                chosen: chosen.clone(),
                maker: Arc::clone(&self.maker),
                send: self.send.clone(),
                open: None,
                spoke: other,
            };
            Live {
                number,
                chosen,
                asks,
                stop: Arc::clone(&asked.stop),
                thread: thread::spawn(move || talk.run(&received)),
            }
        });
        live.stop = Arc::clone(&asked.stop);
        if live.asks.send(asked).is_err() {
            self.retire();
            let gone = Outcome {
                error: Some(fault(lang)),
                ..Outcome::default()
            };
            // Nobody listens any more only when the console is leaving.
            let _ = self.send.send(Message::Done(Box::new(gone)));
        }
    }

    /// Stops what runs and waits a little for every conversation to end. A
    /// question to the person that is still open has to be dropped before.
    pub fn close(mut self) {
        if let Some(live) = &self.live {
            live.stop.store(true, Ordering::SeqCst);
        }
        self.retire();
        let until = Instant::now() + GRACE;
        for thread in self.ended.drain(..) {
            while !thread.is_finished() && Instant::now() < until {
                thread::sleep(Duration::from_millis(10));
            }
            if thread.is_finished() {
                // A fault in it was already caught and said.
                let _ = thread.join();
            }
        }
    }
}

fn fault(lang: Lang) -> String {
    lang.pick(
        "Something broke inside RustCry while asking the AI. It is a fault.",
        "Algo falhou dentro do RustCry ao perguntar à IA. É um defeito.",
    )
    .to_owned()
}

/// What the thread of a conversation holds.
struct Talk {
    engine: Engine,
    folder: PathBuf,
    chosen: Chosen,
    maker: Maker,
    send: mpsc::Sender<Message>,
    open: Option<(Conversation, Box<dyn Provider>)>,
    /// Something was said that the person may think the AI remembers.
    spoke: bool,
}

impl Talk {
    fn run(mut self, asks: &mpsc::Receiver<Asked>) {
        for asked in asks {
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| self.one(asked)));
            // A conversation that was deleted, or whose AI was stopped for
            // safety, is not taken up again.
            let over = matches!(
                &outcome,
                Ok(Err(AgentError::Provider(ProviderError::Unsafe(_))
                    | AgentError::Engine(EngineError::UnknownConversation(_))))
            );
            let mut outcome = match outcome {
                Ok(Ok((answer, report))) => Outcome {
                    answer: Some(answer),
                    report,
                    ..Outcome::default()
                },
                Ok(Err(AgentError::Provider(ProviderError::Cancelled))) => Outcome {
                    stopped: true,
                    ..Outcome::default()
                },
                Ok(Err(error)) => Outcome {
                    error: Some(why(&error, self.chosen.lang)),
                    ..Outcome::default()
                },
                Err(_) => {
                    self.open = None;
                    Outcome {
                        error: Some(fault(self.chosen.lang)),
                        ..Outcome::default()
                    }
                }
            };
            if outcome.answer.is_some() {
                outcome.used = self.open.as_ref().map(|(_, ai)| (ai.model(), ai.usage()));
            }
            let open = self.open.as_ref().map(|(conversation, _)| conversation);
            outcome.talking = open.and_then(|c| c.id()).map(str::to_owned);
            outcome.taken_up = over || open.is_some_and(|c| !c.brings_history(true));
            // Nobody listens any more only when the console is leaving.
            let _ = self.send.send(Message::Done(Box::new(outcome)));
        }
    }

    /// The answer, with the findings when a check ran to give it.
    fn one(&mut self, asked: Asked) -> Result<(String, Option<Report>), AgentError> {
        let forgot = self.spoke && self.open.as_ref().is_none_or(|(_, ai)| !ai.remembers());
        let (conversation, ai) = match &mut self.open {
            Some(open) => open,
            empty => {
                let engine = self.engine.clone();
                let conversation = match &asked.resume {
                    Some(id) => Conversation::resume(engine, &self.folder, id)?,
                    None => Conversation::new(engine, &self.folder)?,
                };
                let chosen = &self.chosen;
                let mut ai = (self.maker)(&self.folder, chosen.lang, &chosen.program)?;
                ai.prefer(chosen.model.clone(), chosen.effort.clone());
                empty.insert((conversation, ai))
            }
        };
        // Not said when what was said goes with this question.
        if forgot && !conversation.brings_history(ai.remembers()) {
            self.spoke = false;
            let _ = self.send.send(Message::Forgot);
        }
        let cancel = Cancel::from(asked.stop);
        let mut person = Relay {
            send: &self.send,
            checked: false,
        };
        let answered = conversation.ask(&asked.question, ai.as_mut(), &mut person, &cancel);
        // The answer can name what that check found, so the console is told
        // of it first and can number it. Without it the ids stay.
        let report = person
            .checked
            .then(|| self.engine.findings(&self.folder).ok())
            .flatten();
        self.spoke |= conversation.id().is_some();
        // An AI that was stopped for safety is not asked again, and a memory
        // that could not keep the conversation may have been forgotten.
        if matches!(
            answered,
            Err(AgentError::Provider(ProviderError::Unsafe(_)) | AgentError::Engine(_))
        ) {
            self.open = None;
        }
        Ok((answered?.text, report))
    }
}

/// The person, reached through the console.
struct Relay<'a> {
    send: &'a mpsc::Sender<Message>,
    /// A check ran.
    checked: bool,
}

impl Person for Relay<'_> {
    fn approve(&mut self, request: &CheckRequest) -> bool {
        let (reply, answer) = mpsc::channel();
        let asked = Message::Approve {
            why: request.why.clone(),
            own: request.own,
            reply,
        };
        // A console that is gone, or drops the question, has not said yes.
        self.send.send(asked).is_ok() && answer.recv().unwrap_or(false)
    }

    fn saw(&mut self, step: &Step) {
        self.checked |= matches!(step, Step::Checking(_));
        let _ = self.send.send(Message::Ai(step.clone()));
    }
}

/// What the AI did, in words. Nothing for the steps of a check, which are shown
/// as those of any check.
pub fn step(step: &Step, lang: Lang, number: &dyn Fn(&str) -> usize) -> Option<String> {
    let t = |en, pt| lang.pick(en, pt);
    Some(match step {
        Step::SentAgain { messages } => format!(
            "{} ({messages})",
            t(
                "the earlier questions and answers were sent to the AI again, filtered",
                "as perguntas e respostas anteriores voltaram a ser enviadas à IA, filtradas"
            )
        ),
        Step::Rewritten { text } => format!(
            "{}: {text}",
            t(
                "sent with what looked like a secret or personal data replaced",
                "enviado com o que parecia segredo ou dado pessoal substituído"
            )
        ),
        Step::CheckFailed { why } => {
            let why = match lang {
                Lang::En => why.clone(),
                Lang::Pt => words::reason(why),
            };
            format!(
                "{}: {why}",
                t("the check could not run", "a verificação não pôde correr")
            )
        }
        Step::Brief => t(
            "the AI read the summary of the project",
            "a IA leu o resumo do projeto",
        )
        .to_owned(),
        Step::Searched { term } => {
            format!("{} \"{term}\"", t("the AI looked for", "a IA procurou"))
        }
        Step::Read { file, line } => {
            let read = format!("{} {file}", t("the AI read", "a IA leu"));
            match line {
                Some(line) => format!("{read} ({} {line})", t("around line", "perto da linha")),
                None => read,
            }
        }
        Step::ReadFinding { id } => match number(id) {
            0 => format!(
                "{} [{id}]",
                t("the AI read the finding", "a IA leu a falha")
            ),
            n => format!(
                "{} {n}",
                t("the AI read finding number", "a IA leu a falha número")
            ),
        },
        Step::Noted { .. } => t(
            "the AI kept a note, marked as its own:",
            "a IA guardou uma nota, marcada como dela:",
        )
        .to_owned(),
        Step::Checking(_) => return None,
        // Shown as it is written, not as something the AI did.
        Step::AnswerLine { .. } | Step::AnswerDraft { .. } => return None,
        Step::Running { why } => format!(
            "{}: {why}",
            t(
                "the AI runs the security tools; its reason, not verified",
                "a IA corre as ferramentas de segurança; a razão dela, por confirmar"
            )
        ),
        Step::Retrying { attempt } => format!(
            "{} ({attempt})",
            t(
                "the service of the AI did not answer; trying again",
                "o serviço da IA não respondeu; a tentar outra vez"
            )
        ),
        Step::Assessed { id, reading } => {
            let word = reading_words(*reading, false, lang);
            let which = match number(id) {
                0 => format!("[{id}]"),
                n => n.to_string(),
            };
            format!(
                "{} {which}: {word}",
                t("the AI read finding", "a IA leu a falha")
            )
        }
        Step::Modules => t(
            "the AI looked at which tools there are",
            "a IA viu que ferramentas há",
        )
        .to_owned(),
        Step::Suspected {
            file, line, title, ..
        } => format!(
            "{}: {title} ({file}:{line})",
            t(
                "the AI kept a suspicion, not proven",
                "a IA guardou uma suspeita, por provar"
            )
        ),
        Step::Drafted { .. } => t(
            "the AI drafted what the project is; /profile ok confirms it:",
            "a IA fez um rascunho do que é o projeto; /profile ok confirma-o:",
        )
        .to_owned(),
        Step::Refused { tool } | Step::ToolFailed { tool, .. } => {
            let action = match *tool {
                Some("request_check") => t("no check was run", "não se correu nenhuma verificação"),
                Some("read") => t(
                    "the AI asked to read something that was not given to it",
                    "a IA pediu para ler uma coisa que não lhe foi dada",
                ),
                Some("search") => t(
                    "a search of the AI was not served",
                    "uma procura da IA não foi feita",
                ),
                Some("suspect") => t(
                    "a suspicion of the AI was not kept",
                    "uma suspeita da IA não foi guardada",
                ),
                Some("profile") => t(
                    "a draft of the AI was not kept",
                    "um rascunho da IA não foi guardado",
                ),
                Some("note") => t(
                    "a note of the AI was not kept",
                    "uma nota da IA não foi guardada",
                ),
                Some("brief") => t(
                    "the summary was not given to the AI",
                    "o resumo não foi dado à IA",
                ),
                Some("assess") => t(
                    "the AI's assessment was not kept",
                    "a avaliação da IA não foi guardada",
                ),
                Some("modules") => t(
                    "the list of tools was not given to the AI",
                    "a lista de ferramentas não foi dada à IA",
                ),
                _ if matches!(step, Step::ToolFailed { .. }) => t(
                    "the AI's tool call failed",
                    "a chamada da IA à ferramenta falhou",
                ),
                _ => t(
                    "the AI asked for an unknown tool",
                    "a IA pediu uma ferramenta desconhecida",
                ),
            };
            if let Step::ToolFailed { why, .. } = step {
                let why = t(why, words::portuguese(why).unwrap_or(why));
                format!("{action}: {why}")
            } else {
                action.to_owned()
            }
        }
    })
}

/// The AI's reading of a finding, in words.
pub fn reading_words(reading: Reading, again: bool, lang: Lang) -> &'static str {
    match reading {
        Reading::Holds if again => lang.pick("still there", "continua lá"),
        Reading::DoesNotHold if again => lang.pick("no longer there", "já não está lá"),
        Reading::Holds => lang.pick("looks real", "parece real"),
        Reading::DoesNotHold => lang.pick("looks like a false alarm", "parece falso alarme"),
        Reading::Unsure => lang.pick("not sure", "não sabe dizer"),
    }
}

/// Why there is no answer, as the person is told.
fn why(error: &AgentError, lang: Lang) -> String {
    let t = |en, pt| lang.pick(en, pt);
    // Sentences the engine and the provider wrote in English.
    let known = |text: &str| match lang {
        Lang::En => text.to_owned(),
        Lang::Pt => words::reason(text),
    };
    if let AgentError::Engine(EngineError::UnknownConversation(_)) = error {
        return t(
            "That conversation is no longer kept. The next question starts a new one.",
            "Essa conversa já não está guardada. A próxima pergunta começa outra.",
        )
        .to_owned();
    }
    let AgentError::Provider(provider) = error else {
        return match error {
            AgentError::TooLong => t(
                "The question is too long: at most 4000 characters.",
                "A pergunta é longa demais: no máximo 4000 caracteres.",
            )
            .to_owned(),
            other => known(&other.to_string()),
        };
    };
    match provider {
        ProviderError::Unavailable(said) => format!(
            "{}: {}",
            t("The AI cannot be used", "Não é possível usar a IA"),
            known(said)
        ),
        ProviderError::NotLoggedIn => t(
            "The AI is not logged in. In another terminal log in with its own program: codex login, or claude and then /login.",
            "A IA não tem a sessão iniciada. Noutro terminal inicia-a no programa dela: codex login, ou claude e depois /login.",
        )
        .to_owned(),
        ProviderError::UsageLimit(said) => format!(
            "{}: {said}",
            t(
                "The usage limit of the AI account was reached",
                "Chegou-se ao limite de uso da conta da IA"
            )
        ),
        ProviderError::ContextFull => t(
            "The conversation no longer fits in the AI. The next question starts a new one.",
            "A conversa já não cabe na IA. A próxima pergunta começa outra.",
        )
        .to_owned(),
        ProviderError::Refused(said) => format!(
            "{}: {said}",
            t("The AI refused to answer", "A IA recusou responder")
        ),
        ProviderError::Failed(said) => {
            format!("{}: {}", t("The AI failed", "A IA falhou"), known(said))
        }
        ProviderError::Unsafe(said) => format!(
            "{}: {}. {}",
            t(
                "The AI was stopped for safety",
                "A IA foi parada por segurança"
            ),
            known(said),
            t(
                "The next question starts a new conversation.",
                "A próxima pergunta começa uma conversa nova."
            )
        ),
        ProviderError::Rerouted { from, to } => format!(
            "{} {from} {} {to}, {}",
            t(
                "The AI service moved the question from",
                "O serviço da IA passou a pergunta do modelo"
            ),
            t("to", "para o"),
            t("so it was stopped.", "por isso foi parada.")
        ),
        ProviderError::Silent => t(
            "The AI said nothing for too long, so it was stopped.",
            "A IA ficou calada demasiado tempo, por isso foi parada.",
        )
        .to_owned(),
        ProviderError::Cancelled => t("Stopped.", "Parado.").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_assessment_is_distinct_from_an_unknown_tool() {
        let why = "Give a reason or text to keep.";
        for lang in [Lang::En, Lang::Pt] {
            let render = |tool| step(&Step::Refused { tool }, lang, &|_| 0);
            assert_ne!(render(Some("assess")), render(None));
            let failed = Step::ToolFailed {
                tool: Some("assess"),
                why,
            };
            let shown = step(&failed, lang, &|_| 0).unwrap_or_default();
            let expected = lang.pick(why, words::portuguese(why).unwrap_or(why));
            assert!(shown.contains(expected), "{shown}");
            assert_eq!(shown.contains(why), matches!(lang, Lang::En));
            let action = render(Some("assess")).unwrap_or_default();
            assert!(!action.is_empty() && shown.starts_with(&action), "{shown}");
        }
    }

    #[test]
    fn what_stops_the_ai_is_said_in_portuguese() {
        for (error, expected) in [
            (
                ProviderError::Failed("its program ended".to_owned()),
                "A IA falhou: o programa dela terminou",
            ),
            (
                ProviderError::Unavailable(
                    "the codex program could not be started: not found".to_owned(),
                ),
                "Não é possível usar a IA: não se pôde arrancar o programa codex: not found",
            ),
            (
                ProviderError::Unsafe(
                    "the AI did something outside its tools (commandExecution)".to_owned(),
                ),
                "A IA foi parada por segurança: a IA fez uma coisa fora das suas ferramentas \
                 (commandExecution). A próxima pergunta começa uma conversa nova.",
            ),
            (
                ProviderError::Unavailable(
                    "the folder the AI works in (ai-room, in the data folder of RustCry) is a \
                     link or not a folder; remove it and try again (/data/rustcry/ai-room)"
                        .to_owned(),
                ),
                "Não é possível usar a IA: a pasta onde a IA trabalha (ai-room, na pasta de dados \
                 do RustCry) é uma ligação ou não é uma pasta; remove-a e tenta outra vez \
                 (/data/rustcry/ai-room)",
            ),
        ] {
            assert_eq!(why(&error.into(), Lang::Pt), expected);
        }
    }
}
