//! The engine work, on its own thread, so that the screen never freezes.

use super::pages::setup::Found;
use super::words;
use super::{pages::coverage::ago_in, settings::Lang};
use rustcry_agent::Step;
use rustcry_core::{path::RelPath, text::sanitize_short};
use rustcry_engine::{
    Channel, Engine, EngineError, Excerpt, Explain, Impact, Kind, LastRun, Machine, MapView,
    ModuleInfo, NewNote, Progress, Report, Resume, Status, Talk, Verdict, Watch,
};
use std::{
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc},
    thread,
};

/// Lines shown on each side of the line of a finding.
const AROUND: u32 = 3;

/// Something to ask the engine.
#[derive(Debug)]
pub enum Job {
    /// What is remembered about the findings, when anything is.
    Findings,
    Map,
    Tools,
    Notebook,
    /// How much of the project an AI read.
    Seen,
    /// What a page of one finding needs.
    Detail {
        id: String,
        module: String,
        file: RelPath,
        line: Option<u32>,
    },
    /// Which files use this one.
    Impact(RelPath),
    Open,
    Check(Option<String>),
    /// The findings with all that the engine says about them.
    Report,
    Reject {
        id: String,
        why: Option<String>,
    },
    Index,
    Note {
        kind: Kind,
        text: String,
    },
    /// Marks a record as dealt with.
    Close(String),
    /// Shows, keeps or confirms what the project is.
    Profile(Option<String>),
    /// Writes the report.
    Export(Option<String>),
    /// Says where the work stands.
    Status,
    /// Approves or rejects a decision.
    Rule {
        id: String,
        approve: bool,
        why: Option<String>,
    },
    /// Says what would be downloaded, to ask before doing it.
    Offer(String),
    Install(String),
    Doctor,
    /// A question to the AI, served by the thread of the conversation.
    Ask(String),
    /// The conversations kept about the folder.
    Talks,
    /// Finds the conversation to go on with: that one, or else the last.
    Continue(Option<String>),
    /// Finds a conversation, to ask before deleting it.
    OfferForget(String),
    /// Deletes the conversation of this name.
    Forget(String),
    /// What the first screens show: the programs of AI, the models of the
    /// chosen one and, when asked, whether the rooms of the tools work.
    Look {
        program: String,
        rooms: bool,
    },
}

impl Job {
    /// Whether it can be stopped half way.
    pub fn stops(&self) -> bool {
        matches!(self, Self::Check(_) | Self::Ask(_))
    }

    /// Whether the console may close while it runs: nothing is left running,
    /// half downloaded or not yet kept.
    pub fn may_be_left(&self) -> bool {
        !matches!(
            self,
            Self::Check(_)
                | Self::Ask(_)
                | Self::Install(_)
                | Self::Index
                | Self::Reject { .. }
                | Self::Note { .. }
                | Self::Close(_)
                | Self::Rule { .. }
                | Self::Forget(_)
                | Self::Profile(_)
                | Self::Export(_)
                | Self::Status
        )
    }

    /// Whether it keeps something the person wrote.
    pub fn writes(&self) -> bool {
        matches!(
            self,
            Self::Reject { .. }
                | Self::Note { .. }
                | Self::Close(_)
                | Self::Rule { .. }
                | Self::Forget(_)
                | Self::Profile(Some(_))
        )
    }

    /// Whether it only reads what a page shows, so that a command typed
    /// meanwhile waits for it and then runs.
    pub fn quiet(&self) -> bool {
        matches!(
            self,
            Self::Findings
                | Self::Seen
                | Self::Map
                | Self::Tools
                | Self::Notebook
                | Self::Detail { .. }
                | Self::Impact(_)
                | Self::Look { .. }
        )
    }
}

/// What comes back.
#[derive(Debug)]
pub enum Message {
    Progress(Progress),
    /// A page read while the AI works is over.
    Read(Box<Outcome>),
    /// Something the AI did.
    Ai(Step),
    /// The AI asks for a check: the answer goes back through `reply`, and a
    /// reply that is dropped means no.
    Approve {
        why: String,
        /// A module the person added would run too: that is always asked.
        own: bool,
        reply: mpsc::Sender<bool>,
    },
    /// The AI starts again, without what was said before.
    Forgot,
    /// The last message of a job.
    Done(Box<Outcome>),
}

/// What the page of one finding shows besides the finding.
#[derive(Debug, Default)]
pub struct Detail {
    pub id: String,
    pub explanation: Option<Explain>,
    pub excerpt: Option<Excerpt>,
}

/// What the Tools page shows.
#[derive(Debug)]
pub struct Tools {
    pub modules: Vec<ModuleInfo>,
    pub machine: Machine,
    pub runs: Vec<LastRun>,
}

/// What a job ended with. Only what the job looked at is filled.
#[derive(Debug, Default)]
pub struct Outcome {
    /// To be written in the session.
    pub text: String,
    pub error: Option<String>,
    /// Every finding as it is now.
    pub report: Option<Report>,
    /// A check just ran, over everything or one module: list it in the session.
    pub checked: Option<Report>,
    /// Nothing was ever checked in this folder.
    pub nothing: bool,
    pub detail: Option<Detail>,
    pub impact: Option<(RelPath, Impact)>,
    pub map: Option<MapView>,
    pub tools: Option<Tools>,
    pub notebook: Option<Resume>,
    pub status: Option<Status>,
    pub found: Option<Found>,
    /// The model that answered, and what the answer used when it is known.
    pub used: Option<(String, Option<rustcry_agent::Usage>)>,
    /// A download to ask about.
    pub offer: Option<String>,
    /// What the AI answered.
    pub answer: Option<String>,
    /// The person stopped the AI before it answered.
    pub stopped: bool,
    /// The conversation the AI is now holding, by name.
    pub talking: Option<String>,
    /// There is nothing left of the conversation to go on with: it was taken
    /// up, or cannot be.
    pub taken_up: bool,
    /// The conversation the next question goes on with.
    pub go_on: Option<Talk>,
    /// A conversation to ask about before deleting it.
    pub offer_forget: Option<Talk>,
    /// The name of the conversation that was deleted.
    pub forgotten: Option<String>,
}

fn said(text: String) -> Outcome {
    Outcome {
        text,
        ..Outcome::default()
    }
}

/// One conversation on one line: its number, when and what was first asked.
fn talk_line(talk: &Talk, lang: Lang) -> String {
    let first = talk.question.as_deref().unwrap_or_default();
    format!(
        "{:>3}  {}  {}",
        talk.number,
        ago_in(talk.at_ms / 1000, lang),
        sanitize_short(&first.replace('\n', " "), 80)
    )
}

fn listed(talks: &[Talk], lang: Lang) -> String {
    if talks.is_empty() {
        return lang
            .pick(
                "No conversation is kept about this folder.",
                "Não há conversas guardadas sobre esta pasta.",
            )
            .to_owned();
    }
    let mut lines = vec![
        lang.pick(
            "Conversations with the AI about this folder:",
            "Conversas com a IA sobre esta pasta:",
        )
        .to_owned(),
    ];
    lines.extend(talks.iter().map(|talk| talk_line(talk, lang)));
    lines.push(
        lang.pick(
            "/continue <number> goes on with one; /talks delete <number> deletes it.",
            "/continue <número> continua uma; /talks delete <número> apaga-a.",
        )
        .to_owned(),
    );
    lines.join("\n")
}

/// The conversation the person means, or what to tell them when there is none.
fn meant(
    engine: &Engine,
    folder: &Path,
    which: Option<&str>,
    lang: Lang,
) -> Result<Result<Talk, Outcome>, EngineError> {
    let found = match which {
        Some(which) => engine.find_conversation(folder, which),
        None => engine.last_conversation(folder),
    };
    let missing = |error: String| {
        Ok(Err(Outcome {
            error: Some(error),
            ..Outcome::default()
        }))
    };
    match found {
        Ok(talk) => Ok(Ok(talk)),
        Err(EngineError::UnknownConversation(which)) => missing(format!(
            "{} {}. {}",
            lang.pick("There is no conversation", "Não há nenhuma conversa"),
            sanitize_short(&which, 40),
            lang.pick("/talks lists them.", "/talks mostra-as.")
        )),
        Err(EngineError::NoConversation) => missing(listed(&[], lang)),
        Err(error) => Err(error),
    }
}

/// The findings as memory has them, without creating a memory to say none.
fn remembered(engine: &Engine, folder: &Path) -> Result<Outcome, EngineError> {
    Ok(if engine.remembers(folder)? {
        Outcome {
            report: Some(engine.findings(folder)?),
            ..Outcome::default()
        }
    } else {
        Outcome {
            nothing: true,
            ..Outcome::default()
        }
    })
}

fn run(
    engine: &Engine,
    folder: &Path,
    job: Job,
    lang: Lang,
    watch: &Watch<'_>,
) -> Result<Outcome, EngineError> {
    Ok(match job {
        Job::Findings => remembered(engine, folder)?,
        Job::Seen => Outcome {
            status: Some(engine.status(folder)?),
            ..Outcome::default()
        },
        Job::Map => Outcome {
            map: Some(engine.map(folder)?),
            ..Outcome::default()
        },
        Job::Tools => {
            let runs = if engine.remembers(folder)? {
                engine.resume(folder, None)?.runs
            } else {
                Vec::new()
            };
            Outcome {
                tools: Some(Tools {
                    modules: engine.modules()?,
                    machine: engine.doctor(),
                    runs,
                }),
                ..Outcome::default()
            }
        }
        Job::Notebook => Outcome {
            notebook: Some(engine.resume_whole(folder)?),
            ..Outcome::default()
        },
        Job::Detail {
            id,
            module,
            file,
            line,
        } => Outcome {
            detail: Some(Detail {
                id,
                explanation: engine.explanation(&module)?,
                // A file that is gone or is not text has no lines to show.
                excerpt: line.and_then(|line| engine.excerpt(folder, &file, line, AROUND).ok()),
            }),
            ..Outcome::default()
        },
        Job::Impact(file) => {
            let impact = engine.impact(folder, &file.display().to_string())?;
            Outcome {
                impact: Some((file, impact)),
                ..Outcome::default()
            }
        }
        Job::Open => {
            let text = crate::open::text(&engine.open(folder, true)?);
            Outcome {
                text,
                ..remembered(engine, folder)?
            }
        }
        Job::Check(only) => {
            let checked = engine.check_watched(folder, only.as_deref(), watch)?;
            let error = match checked.verdict() {
                Verdict::Incomplete(message) => Some(message),
                Verdict::Quiet | Verdict::Findings => None,
            };
            // One module's answer must not hide what the others found before.
            let all = engine.findings(folder)?;
            Outcome {
                error,
                checked: Some(checked),
                report: Some(all),
                ..Outcome::default()
            }
        }
        Job::Report => {
            let report = engine.findings(folder)?;
            let text = crate::check::text(&report);
            Outcome {
                report: Some(report),
                ..said(text)
            }
        }
        Job::Reject { id, why } => {
            engine.decide(folder, &id, why.as_deref(), Channel::Terminal)?;
            let done = if why.is_some() {
                lang.pick(
                    "Rejected. It is kept, and no longer counts while the code stays the same.",
                    "Rejeitada. Fica guardada e deixa de contar enquanto o código for o mesmo.",
                )
            } else {
                lang.pick("Open again.", "Aberta outra vez.")
            };
            Outcome {
                report: Some(engine.findings(folder)?),
                ..said(done.to_owned())
            }
        }
        Job::Index => {
            let indexed = engine.index(folder)?;
            let missing = indexed.readers.iter().any(|r| r.not_installed);
            Outcome {
                error: missing.then(|| {
                    lang.pick(
                        "The tool that reads the structure is not installed: /install structure",
                        "A ferramenta que lê a estrutura não está instalada: /install structure",
                    )
                    .to_owned()
                }),
                ..said(crate::index::text(&indexed))
            }
        }
        Job::Note { kind, text } => {
            let note = engine.note(
                folder,
                &NewNote {
                    kind,
                    text: &text,
                    about: &[],
                    channel: Channel::Terminal,
                },
            )?;
            said(format!(
                "{} {} [{}].",
                lang.pick("Kept as", "Guardado como"),
                note.kind.as_str(),
                note.id
            ))
        }
        Job::Profile(asked) => said(profile(engine, folder, asked.as_deref(), lang)?),
        Job::Status => said(crate::status::words(&engine.status(folder)?, lang, true)),
        Job::Export(named) => {
            let pick: crate::report::Pick = match lang {
                Lang::En => |en, _| en,
                Lang::Pt => |_, pt| pt,
            };
            let named = named.as_deref().map(std::path::Path::new);
            match crate::report::save(engine, folder, named, pick) {
                Ok(file) => said(format!(
                    "{} {}",
                    lang.pick("The report is in", "O relatório está em"),
                    file.display()
                )),
                Err(why) => said(format!(
                    "{}: {why}",
                    lang.pick("The report was not written", "O relatório não foi escrito")
                )),
            }
        }
        Job::Close(id) => {
            let note = engine.close_note(folder, &id, Channel::Terminal)?;
            said(format!("{} [{}].", lang.pick("Closed", "Fechado"), note.id))
        }
        Job::Rule { id, approve, why } => {
            let decision =
                engine.rule_decision(folder, &id, approve, why.as_deref(), Channel::Terminal)?;
            said(format!(
                "{} [{}]: {}.",
                lang.pick("The decision", "A decisão"),
                decision.note.id,
                decision.state.as_str()
            ))
        }
        Job::Offer(name) => {
            let modules = engine.modules()?;
            let module = modules
                .into_iter()
                .find(|m| m.name == name)
                .ok_or_else(|| EngineError::UnknownModule(name.clone()))?;
            if module.installed {
                said(format!(
                    "{name} {}",
                    lang.pick("is already installed.", "já está instalada.")
                ))
            } else {
                Outcome {
                    offer: Some(name),
                    ..said(offered(&module, lang))
                }
            }
        }
        Job::Install(name) => {
            let module = engine.install(&name, || ())?;
            let name = rustcry_core::text::sanitize(&module.name);
            said(match lang {
                Lang::En => format!("{name} is installed. /check runs it."),
                Lang::Pt => format!("{name} está instalado. /check já o usa."),
            })
        }
        Job::Doctor => said(crate::doctor::text(&engine.doctor())),
        Job::Look { program, rooms } => {
            let (project, data) = (folder, engine.data_dir());
            let accounts = crate::console::settings::ai_programs(std::env::var_os("PATH"))
                .into_iter()
                .map(|name| {
                    let logged = rustcry_agent::logged_in(&name, project, data);
                    (name, logged)
                })
                .collect();
            let models = if program.is_empty() {
                Vec::new()
            } else {
                rustcry_agent::models(&program, project, data)
            };
            Outcome {
                found: Some(Found {
                    accounts,
                    models,
                    of: program,
                    rooms: rooms.then(|| engine.rooms_ready()),
                }),
                ..Outcome::default()
            }
        }
        // The conversation thread serves this one.
        Job::Ask(_) => Outcome::default(),
        Job::Talks => said(listed(&engine.conversations(folder)?, lang)),
        Job::Continue(which) => match meant(engine, folder, which.as_deref(), lang)? {
            Ok(talk) => {
                let text = format!(
                    "{}\n{}\n{}",
                    lang.pick("Going on with:", "A continuar:"),
                    talk_line(&talk, lang),
                    lang.pick(
                        "With your next question, its last questions and answers are sent to the AI again, filtered again.",
                        "Com a próxima pergunta, as últimas perguntas e respostas dela voltam a ser enviadas à IA, filtradas outra vez.",
                    )
                );
                Outcome {
                    go_on: Some(talk),
                    ..said(text)
                }
            }
            Err(missing) => missing,
        },
        Job::OfferForget(which) => match meant(engine, folder, Some(&which), lang)? {
            Ok(talk) => Outcome {
                offer_forget: Some(talk),
                ..Outcome::default()
            },
            Err(missing) => missing,
        },
        Job::Forget(id) => {
            engine.delete_conversation(folder, &id)?;
            let done = lang.pick("The conversation was deleted.", "A conversa foi apagada.");
            Outcome {
                forgotten: Some(id),
                ..said(done.to_owned())
            }
        }
    })
}

/// What is said of a tool before the person decides to download it.
fn offered(module: &ModuleInfo, lang: Lang) -> String {
    use rustcry_core::text::sanitize;
    let label = match lang {
        Lang::En => module.label.as_str(),
        Lang::Pt => words::portuguese(&module.label).unwrap_or(&module.label),
    };
    let mut text = format!("{}: {}.", sanitize(&module.name), sanitize(label));
    if let Some(p) = &module.passport {
        let from = sanitize(&p.downloads_from.join(", "));
        let (version, license) = (sanitize(&p.tool_version), sanitize(&p.license));
        let publisher = sanitize(&p.publisher);
        text.push_str(&match lang {
            Lang::En => format!(
                "\nVersion {version}, {license}, {publisher}\nDownloads from {from}; no network while it runs."
            ),
            Lang::Pt => format!(
                "\nVersão {version}, {license}, {publisher}\nDescarrega de {from}; a correr não tem rede."
            ),
        });
    }
    text
}

/// Runs one job and sends back what happens, ending with [`Message::Done`].
pub fn start(
    engine: Engine,
    folder: PathBuf,
    job: Job,
    lang: Lang,
    stop: Arc<AtomicBool>,
    send: mpsc::Sender<Message>,
    done: fn(Box<Outcome>) -> Message,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let progress = send.clone();
        let watch = Watch::new(stop, move |step| {
            // Nobody listens any more only when the console is leaving.
            let _ = progress.send(Message::Progress(step));
        });
        let failed = |error: String| Outcome {
            error: Some(error),
            ..Outcome::default()
        };
        // Whatever happens, the console hears that the job is over.
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
            run(&engine, &folder, job, lang, &watch).unwrap_or_else(|e| failed(e.to_string()))
        }))
        .unwrap_or_else(|_| {
            failed("Something broke inside RustCry while doing this. It is a fault.".to_owned())
        });
        let _ = send.send(done(Box::new(outcome)));
    })
}

/// `/profile`: shows what the project is, keeps what the person says it is, or
/// makes the AI's draft theirs.
fn profile(
    engine: &Engine,
    folder: &std::path::Path,
    asked: Option<&str>,
    lang: Lang,
) -> Result<String, EngineError> {
    let resume = engine.resume_whole(folder)?;
    let t = |en, pt| lang.pick(en, pt);
    let text = match asked {
        None => {
            let mut out = Vec::new();
            if let Some(note) = &resume.profile {
                out.push(format!(
                    "{}: {}",
                    t("The project", "O projeto"),
                    rustcry_core::text::sanitize(&note.text)
                ));
            }
            if let Some(note) = &resume.profile_draft {
                out.push(format!(
                    "{}: {}",
                    t(
                        "Draft of the AI (/profile ok confirms it)",
                        "Rascunho da IA (/profile ok confirma)"
                    ),
                    rustcry_core::text::sanitize(&note.text)
                ));
            }
            if out.is_empty() {
                out.push(
                    t(
                        "Not described yet. /profile <text> says what it is, or ask the AI.",
                        "Ainda não descrito. /profile <texto> diz o que é, ou pede à IA.",
                    )
                    .to_owned(),
                );
            }
            return Ok(out.join("\n"));
        }
        Some("ok") => match &resume.profile_draft {
            Some(draft) => draft.text.clone(),
            None => {
                return Ok(t(
                    "There is no draft to confirm.",
                    "Não há rascunho para confirmar.",
                )
                .to_owned());
            }
        },
        Some(text) => text.to_owned(),
    };
    engine.note(
        folder,
        &NewNote {
            kind: Kind::Profile,
            text: &text,
            about: &[],
            channel: Channel::Terminal,
        },
    )?;
    Ok(t(
        "Kept as your description of the project.",
        "Guardado como a tua descrição do projeto.",
    )
    .to_owned())
}
