//! The closed list of tools, and what each gives back.

use crate::{
    Cancel, CheckRequest, Person, Piece, Step, ToolResult, Tools,
    filter::{Filter, Out},
};
use rustcry_core::{path::RelPath, record::Role, text::sanitize_short};
use rustcry_engine::{
    AI_MODULE, AiFile, Channel, Confidence, Coverage, DecisionState, Engine, EngineError, HIDDEN,
    HIDDEN_CHANGED, Kind, Listed, NewMessage, NewNote, Note, Reading, Report, Resume, Severity,
    Source, State, Suspicion, Verdict, View, Watch, Withheld,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// Most tools used to answer one question.
const MOST_CALLS: usize = 100;
/// Calls that keep something are counted on their own, so that much reading
/// never leaves a finding without room to be written down.
const MOST_KEEPING: usize = 40;
/// Most suspicions, and most checks, of one question.
const MOST_SUSPICIONS: usize = 20;
const MOST_CHECKS: usize = 3;
/// Longest description of the project, and most records of each sort told at
/// first.
const PROFILE_CHARS: usize = 2000;
const MOST_TOLD: usize = 10;
const MOST_CHANGED: usize = 30;
/// Most characters of one record told at first.
const TOLD_CHARS: usize = 300;
/// Most unread files named at once: the next call names the ones after.
const MOST_UNREAD: usize = 60;
/// Lines shown on each side of a line that was asked for, and from the start
/// of a file when none was.
const AROUND_LINE: u32 = 40;
const AROUND_START: u32 = 100;
/// Lines shown on each side of the line of a finding.
const AROUND_FINDING: u32 = 8;
/// Longest term, note and reason.
const TERM_CHARS: usize = 100;
const NOTE_CHARS: usize = 1000;
const WHY_CHARS: usize = 300;
/// Longest text shown to the person on one line.
const SHOWN_CHARS: usize = 200;
/// Longest reason a check could not run, which names each tool that is missing.
const ERROR_CHARS: usize = 600;

/// A tool, as it is described to an AI.
#[derive(Clone, Debug)]
pub struct ToolSpec {
    /// Its name.
    pub name: &'static str,
    /// What it does.
    pub description: &'static str,
    /// The JSON schema of its arguments.
    pub arguments: Value,
}

const BRIEF: &str = "brief";
const SEARCH: &str = "search";
const READ: &str = "read";
const NOTE: &str = "note";
const REQUEST_CHECK: &str = "request_check";
const MODULES: &str = "modules";
const SUSPECT: &str = "suspect";
const PROFILE: &str = "profile";
const ASSESS: &str = "assess";
/// Every name there is.
const NAMES: [&str; 9] = [
    BRIEF,
    SEARCH,
    READ,
    NOTE,
    REQUEST_CHECK,
    MODULES,
    SUSPECT,
    ASSESS,
    PROFILE,
];
/// The name under which a request for a tool there is not is kept.
const UNKNOWN: &str = "unknown";
const UNKNOWN_TOOL: &str = "There is no such tool. The tools are: brief, search, read, note, \
                            request_check, modules, suspect, profile, assess.";

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

/// Every tool there is. There is none that runs a command, changes a file,
/// approves, rejects or closes anything.
pub fn tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: BRIEF,
            description: "Where the work on this project stands: what the person said it is, \
                          what was decided and left to do, what changed, the languages, files \
                          and findings, and what was not looked at. Start here.",
            arguments: object(json!({}), &[]),
        },
        ToolSpec {
            name: SEARCH,
            description: "Look for a text in file names, in names defined in the code and in the \
                          filtered text of the files.",
            arguments: object(json!({"term": {"type": "string"}}), &["term"]),
        },
        ToolSpec {
            name: READ,
            description: "Read a file (file, optionally line) or one finding (finding). Secrets \
                          and personal data are replaced.",
            arguments: object(
                json!({
                    "file": {"type": "string"},
                    "line": {"type": "integer", "minimum": 1},
                    "finding": {"type": "string"},
                }),
                &[],
            ),
        },
        ToolSpec {
            name: NOTE,
            description: "Keep a short note about the project, marked as written by the AI. \
                          Optionally about one finding.",
            arguments: object(
                json!({"text": {"type": "string"}, "finding": {"type": "string"}}),
                &["text"],
            ),
        },
        ToolSpec {
            name: REQUEST_CHECK,
            description: "Have the engine run its security tools over the project, all of them \
                          or one module. They only read, in closed rooms. A module of the \
                          person's own runs only if they say yes.",
            arguments: object(
                json!({"why": {"type": "string"}, "module": {"type": "string"}}),
                &["why"],
            ),
        },
        ToolSpec {
            name: MODULES,
            description: "The security tools there are: what each looks for, what it does not \
                          cover and whether it is installed.",
            arguments: object(json!({}), &[]),
        },
        ToolSpec {
            name: SUSPECT,
            description: "Keep a flaw you suspect after reading the code, so that it is listed \
                          for the person and put in the report. Only about a line you have read. \
                          cwe is the number of the kind of flaw; severity and certainty are \
                          high, medium or low.",
            arguments: object(
                json!({
                    "file": {"type": "string"},
                    "line": {"type": "integer", "minimum": 1},
                    "cwe": {"type": "integer", "minimum": 1},
                    "title": {"type": "string"},
                    "impact": {"type": "string"},
                    "confirm": {"type": "string"},
                    "change": {"type": "string"},
                    "severity": {"type": "string", "enum": ["high", "medium", "low"]},
                    "certainty": {"type": "string", "enum": ["high", "medium", "low"]},
                }),
                &[
                    "file",
                    "line",
                    "cwe",
                    "title",
                    "impact",
                    "confirm",
                    "change",
                    "severity",
                    "certainty",
                ],
            ),
        },
        ToolSpec {
            name: ASSESS,
            description: "After reading the line a tool's finding points at, say whether it holds \
                          in this project: holds, does_not_hold or unsure, and why. For \
                          does_not_hold, give the file and line you read that shows why the flaw \
                          cannot happen. It is shown beside the finding and removes nothing.",
            arguments: object(
                json!({
                    "finding": {"type": "string"},
                    "verdict": {"type": "string", "enum": ["holds", "does_not_hold", "unsure"]},
                    "why": {"type": "string"},
                    "file": {"type": "string", "description": "Path or file number for does_not_hold"},
                    "line": {"type": "integer", "minimum": 1, "description": "Line read for does_not_hold"},
                }),
                &["finding", "verdict", "why"],
            ),
        },
        ToolSpec {
            name: PROFILE,
            description: "Keep a draft description of the project for the person to confirm: \
                          what it does, who uses it, what each kind of user may see and do, and \
                          what is sensitive. Say what you are guessing.",
            arguments: object(json!({"text": {"type": "string"}}), &["text"]),
        },
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    term: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    file: Option<String>,
    line: Option<u32>,
    finding: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteArgs {
    text: String,
    finding: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Why {
    why: String,
    module: Option<String>,
}

/// Said when what was given to suspect cannot be read.
const SUSPECT_SHAPE: &str = "suspect takes: file (text), line and cwe (numbers), title, impact, \
                             confirm and change (text), severity and certainty (high, medium or \
                             low).";

/// A number, also when it comes as text, such as "12" or "CWE-89".
fn number<'de, D: serde::Deserializer<'de>>(from: D) -> Result<u32, D::Error> {
    use serde::de::Error as _;
    match Value::deserialize(from)? {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => {
            let s = s.trim().to_ascii_uppercase();
            s.strip_prefix("CWE-").unwrap_or(&s).parse().ok()
        }
        _ => None,
    }
    .ok_or_else(|| D::Error::custom("not a number"))
}

/// What a model adds beyond what is asked is left out, not a reason to lose
/// what it found.
#[derive(Deserialize)]
struct Suspect {
    file: String,
    #[serde(deserialize_with = "number")]
    line: u32,
    #[serde(deserialize_with = "number")]
    cwe: u32,
    title: String,
    impact: String,
    confirm: String,
    #[serde(alias = "fix")]
    change: String,
    severity: String,
    #[serde(alias = "confidence")]
    certainty: String,
}

#[derive(Deserialize)]
struct Assess {
    finding: String,
    verdict: String,
    why: String,
    file: Option<String>,
    line: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Described {
    text: String,
}

/// A request that was not served: the words to send back.
type Refused = &'static str;

fn arguments<T: DeserializeOwned>(given: &Value) -> Result<T, Refused> {
    let empty = Value::Object(serde_json::Map::new());
    let given = if given.is_null() { &empty } else { given };
    T::deserialize(given).map_err(|_| "The arguments of this tool are not as described.")
}

/// Why the engine did not serve a request, in words that repeat nothing of
/// this computer.
fn why_not(error: &EngineError) -> Refused {
    match error {
        EngineError::Withheld(Withheld::NotChecked) => {
            "Content is not given until a check for secrets has covered the files as they are now. \
             You may ask for one with request_check."
        }
        EngineError::Withheld(Withheld::PrivateFolder) => {
            "That folder holds logins and keys. Nothing of it is given."
        }
        EngineError::Withheld(Withheld::NotText) => {
            "That is not a text file that can be read, or it is too large."
        }
        EngineError::NotInProject(_) => "There is no such file in the project.",
        EngineError::UnknownFinding(_) => "No single finding has that id.",
        EngineError::UnknownModule(_) => "There is no such module: ask for modules.",
        EngineError::NotAChecker(_) => "That module does not look for flaws.",
        EngineError::Unchanged => {
            "The file of that suspicion did not change since it was kept: it stands, and there is \
             nothing to confirm."
        }
        EngineError::NotSeen => {
            "Read that line first: use read before keeping a suspicion or assessing a finding."
        }
        EngineError::NoContainerEngine => "Podman could not be found.",
        EngineError::ContainerEngine(_) => "Podman is installed but could not be used.",
        EngineError::NeedsInstall(_) => "No tool is installed. The person can install them.",
        EngineError::EmptyNote | EngineError::EmptyReason => "Give a reason or text to keep.",
        EngineError::TooLong(_) => "The text is too long to keep.",
        EngineError::DataDir(_) => "The engine could not use its data folder.",
        EngineError::Memory(_) if error.code() == "in_use" => {
            "Another session is using this project's memory."
        }
        EngineError::Memory(_) => "The engine could not use this project's memory.",
        EngineError::Intake(_) | EngineError::NotAFolder(_) => {
            "The engine could not open the project folder."
        }
        EngineError::NoPackFolder(_) => "A configured rule pack folder does not exist.",
        EngineError::Rules(_) => "The engine could not load a rule pack.",
        EngineError::Modules(_) => "The engine could not load a module.",
        EngineError::ModuleChanged(_) => "The module changed since it was shown.",
        EngineError::DataInProject => "The engine's data folder is inside the project.",
        EngineError::ByThePerson => "Only the person can do that.",
        EngineError::NotRejected(_) => "The finding was not rejected.",
        EngineError::NotFound(_) => "Nothing in the project matches that request.",
        EngineError::UnknownDecision(_) => "No decision has that id.",
        EngineError::DecisionOver(..) => "That decision was rejected or replaced.",
        EngineError::UnknownConversation(_) | EngineError::NoConversation => {
            "The conversation is no longer kept."
        }
        EngineError::UnknownNote(_) => "No open record has that id.",
        EngineError::NothingRemembered => "Nothing is remembered of this project.",
        EngineError::Download(_) => "The tool could not be downloaded.",
        EngineError::Cancelled => "The person cancelled.",
    }
}

fn view_name(view: View) -> &'static str {
    match view {
        View::Code => "as it is, with secrets and personal data replaced",
        View::Settings => "names only, without values",
        View::Queries => "without the values carried by its statements",
        View::Database => "how the database is made, without rows",
        View::Sheet => "names of the columns only",
        View::Key => "a key: nothing of it",
    }
}

/// The names of what a part of the check covers, in words the filter does not
/// take for the start of a credential.
fn part(coverage: &Coverage) -> Option<&'static str> {
    Some(match coverage.capability.as_str() {
        "secrets" => "leaked keys",
        "dependencies" => "known flaws in libraries",
        "patterns" => "risky code",
        "routes" => "addresses the program answers",
        _ => return None,
    })
}

fn state(state: State) -> &'static str {
    match state {
        State::Complete => "complete",
        State::Partial => "partial",
        State::Unavailable => "unavailable",
        State::NotRun => "not run",
    }
}

/// The tools, for one question of one conversation.
pub(crate) struct Port<'a> {
    pub engine: &'a Engine,
    pub root: &'a Path,
    pub person: &'a mut dyn Person,
    pub cancel: &'a Cancel,
    pub filter: &'a mut Filter,
    pub draft_filter: Filter,
    pub unfinished_line: String,
    pub shown_draft: String,
    /// Files whose name the filter would change, so that they can still be
    /// asked for, by number.
    pub aliases: &'a mut Vec<RelPath>,
    pub talk: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub calls: usize,
    pub kept: usize,
    pub suspicions: usize,
    pub checks: usize,
    pub check_refused: bool,
    /// The person was already told that the check they allowed did not run.
    pub check_failed: bool,
    /// The conversation could not be kept: nothing more is given.
    pub broken: Option<EngineError>,
}

impl Tools for Port<'_> {
    fn writing(&mut self, piece: Piece<'_>) {
        let Piece::Text(text) = piece else {
            self.clear_draft();
            return;
        };
        let mut rest = text;
        while let Some((line, after)) = rest.split_once('\n') {
            self.unfinished_line.push_str(line);
            let text = self.filter.prose_line(&self.unfinished_line);
            self.person.saw(&Step::AnswerLine { text });
            self.unfinished_line.clear();
            self.shown_draft.clear();
            rest = after;
        }
        self.unfinished_line.push_str(rest);
        // Give the filter all the context available. Even after filtering,
        // the last word may still be an incomplete credential.
        let filtered = self.draft_filter.prose_line(&self.unfinished_line);
        let draft = filtered.rsplit_once(' ').map_or("", |(before, _)| before);
        if draft != self.shown_draft {
            let text = draft.to_owned();
            self.shown_draft.clone_from(&text);
            self.person.saw(&Step::AnswerDraft { text });
        }
    }

    fn retrying(&mut self, attempt: u64) {
        self.person.saw(&Step::Retrying { attempt });
    }

    fn call(&mut self, name: &str, given: &Value) -> ToolResult {
        let refused = |words: &str| ToolResult {
            text: words.to_owned(),
            ok: false,
        };
        let tool = NAMES.into_iter().find(|tool| *tool == name);
        if let Some(error) = &self.broken {
            let why = why_not(error);
            self.tell_refusal(tool, why);
            return refused(why);
        }
        let keeping = matches!(tool, Some(SUSPECT | NOTE | PROFILE | ASSESS));
        let over = if keeping {
            self.kept += 1;
            self.kept > MOST_KEEPING
        } else {
            self.calls += 1;
            self.calls > MOST_CALLS
        };
        let answer = if self.cancel.is_cancelled() {
            Err("The person cancelled.")
        } else if over && keeping {
            Err("Nothing more can be kept for this question. Answer with what you have.")
        } else if over {
            Err(
                "Nothing more can be looked at for this question. Keep what you found with \
                 suspect, then answer.",
            )
        } else {
            match tool {
                Some(BRIEF) => arguments(given).and_then(|Nothing {}| self.brief()),
                Some(SEARCH) => arguments(given).and_then(|a| self.search(&a)),
                Some(READ) => arguments(given).and_then(|a| self.read(&a)),
                Some(NOTE) => arguments(given).and_then(|a| self.note(&a)),
                Some(REQUEST_CHECK) => arguments(given).and_then(|a| self.request_check(&a)),
                Some(MODULES) => arguments(given).and_then(|Nothing {}| self.modules()),
                Some(SUSPECT) => arguments(given)
                    .map_err(|_| SUSPECT_SHAPE)
                    .and_then(|a| self.suspect(&a)),
                Some(PROFILE) => arguments(given).and_then(|a| self.profile(&a)),
                Some(ASSESS) => arguments(given).and_then(|a| self.assess(&a)),
                _ => Err(UNKNOWN_TOOL),
            }
        };
        let refusal = answer.as_ref().err().copied();
        let result = match answer {
            Ok(text) => ToolResult { text, ok: true },
            Err(words) => refused(words),
        };
        let kept = self.engine.keep_message(
            self.root,
            self.talk,
            &NewMessage {
                role: Role::ToolResult,
                tool: Some(tool.unwrap_or(UNKNOWN)),
                text: &result.text,
                provider: self.provider,
                model: self.model,
            },
        );
        match kept {
            Ok(()) => {
                if let Some(why) = refusal
                    && !std::mem::take(&mut self.check_failed)
                {
                    self.tell_refusal(tool, why);
                }
                result
            }
            Err(error) => {
                let why = why_not(&error);
                self.broken = Some(error);
                self.tell_refusal(tool, why);
                refused(why)
            }
        }
    }
}

impl Port<'_> {
    fn tell_refusal(&mut self, tool: Option<&'static str>, why: Refused) {
        self.person.saw(&match (tool, why) {
            (None, UNKNOWN_TOOL) => Step::Refused { tool },
            _ => Step::ToolFailed { tool, why },
        });
    }

    pub(crate) fn clear_draft(&mut self) {
        self.unfinished_line.clear();
        if !self.shown_draft.is_empty() {
            self.shown_draft.clear();
            self.person.saw(&Step::AnswerDraft {
                text: String::new(),
            });
        }
    }

    /// A name as the person is told it.
    fn told(&mut self, name: &str) -> String {
        sanitize_short(&self.filter.line(name), SHOWN_CHARS)
    }

    /// What the AI wrote, as the person is told it.
    fn told_words(&mut self, text: &str) -> String {
        sanitize_short(&self.filter.prose_line(text), SHOWN_CHARS)
    }

    fn brief(&mut self) -> Result<String, Refused> {
        let brief = self.engine.ai_brief(self.root).map_err(|e| why_not(&e))?;
        let resume = self
            .engine
            .resume_whole(self.root)
            .map_err(|e| why_not(&e))?;
        let (routes, unread) = self.engine.ai_routes(self.root).map_err(|e| why_not(&e))?;
        self.person.saw(&Step::Brief);
        let mut out = Out::new(self.filter);
        standing(&mut out, &resume, self.aliases);
        if routes > 0 {
            out.say("\nFiles that answer requests and you have not read: ");
            out.number(unread.len() as u64);
            out.say(" of ");
            out.number(routes as u64);
            for path in unread.iter().take(MOST_UNREAD) {
                out.say("\n  ");
                out.file(path, self.aliases);
            }
        }
        out.say("\nLanguages:");
        for (language, files) in &brief.languages {
            out.say("\n  ");
            out.data(language);
            out.say(" - ");
            out.number(*files);
        }
        out.say(if brief.checked {
            "\nContent of files: can be read and searched."
        } else {
            "\nContent of files: not given until a check for secrets covers the files as they \
             are now (request_check)."
        });
        out.say("\nWhat was looked at:");
        for line in &brief.coverage {
            out.say("\n  ");
            match part(line) {
                Some(words) => out.say(words),
                None => out.data(&line.label),
            }
            out.say(" = ");
            out.say(state(line.state));
            out.say(" - ");
            out.data(&line.reason);
        }
        if !brief.not_seen.is_empty() {
            out.say("\nNot seen when the folder was listed:");
            for note in &brief.not_seen {
                out.say("\n  ");
                out.data(note);
            }
        }
        out.say("\nFindings of the tools (id | severity | file | what):");
        for item in &brief.findings {
            listed(&mut out, item, self.aliases);
        }
        if brief.more_findings > 0 {
            out.say("\n  not listed here: ");
            out.number(brief.more_findings as u64);
        }
        if brief.findings.is_empty() {
            out.say("\n  none reported. That does not mean there is no flaw.");
        }
        // Last, as what can be spared when the result has to be cut: names can be
        // searched for.
        out.say("\nFiles (those of libraries and of logins are not listed):");
        for path in &brief.files {
            out.say("\n  ");
            out.file(path, self.aliases);
        }
        if brief.more_files > 0 {
            out.say("\n  not listed here: ");
            out.number(brief.more_files as u64);
        }
        Ok(out.finish(BRIEF))
    }

    fn search(&mut self, asked: &Search) -> Result<String, Refused> {
        let term = asked.term.trim();
        if !(2..=TERM_CHARS).contains(&term.chars().count()) {
            return Err("The term has to have from 2 to 100 characters.");
        }
        let stop = self.cancel.flag();
        let found = self
            .engine
            .ai_search(self.root, term, &mut self.filter.labels, &stop)
            .map_err(|e| why_not(&e))?;
        let told = self.told_words(term);
        self.person.saw(&Step::Searched { term: told });
        let mut out = Out::new(self.filter);
        // The term is not repeated back: it may be a guess at a hidden value.
        out.say("File names:");
        for path in &found.files {
            out.say("\n  ");
            out.file(path, self.aliases);
        }
        if found.checked {
            out.say("\nNames defined in the code:");
            for symbol in &found.symbols {
                out.say("\n  ");
                out.data(&symbol.name);
                out.say(" in ");
                out.file(&symbol.path, self.aliases);
                out.say(" (line ");
                out.number(symbol.line.into());
                out.say(")");
            }
            out.say("\nMatching lines of the filtered text (use read to inspect the file):");
            for hit in &found.matches {
                out.say("\n  ");
                out.file(&hit.path, self.aliases);
                out.say(" (line ");
                out.number(hit.line.number.into());
                out.say(")\n    ");
                out.data(&hit.line.text);
            }
            if found.not_searched > 0 {
                out.say("\nFiles whose content was not searched: ");
                out.number(found.not_searched);
            }
        } else {
            out.say(
                "\nOnly names of files were looked at: content is not given until a check for \
                 secrets covers the files as they are now (request_check).",
            );
        }
        if found.cut {
            out.say("\nA limit was reached: there may be more.");
        }
        Ok(out.finish(SEARCH))
    }

    fn read(&mut self, asked: &Read) -> Result<String, Refused> {
        match (&asked.finding, &asked.file) {
            (Some(id), None) if asked.line.is_none() => self.read_finding(id),
            (None, Some(file)) => self.read_file(file, asked.line),
            _ => Err("Ask for a file, with or without a line, or for a finding."),
        }
    }

    /// The file named by the AI: by its path, or by its number.
    fn named(&self, file: &str) -> Result<RelPath, Refused> {
        Ok(match file.strip_prefix('#') {
            Some(number) => number
                .parse::<usize>()
                .ok()
                .and_then(|n| self.aliases.get(n.checked_sub(1)?))
                .cloned()
                .ok_or("There is no such file in the project.")?,
            None => RelPath::from_bytes(file.trim_start_matches("./").as_bytes()),
        })
    }

    fn read_file(&mut self, file: &str, line: Option<u32>) -> Result<String, Refused> {
        let path = self.named(file)?;
        let (from, around) = match line {
            Some(line) => (line.max(1), AROUND_LINE),
            None => (1, AROUND_START),
        };
        let read = self
            .engine
            .ai_file(self.root, &path, from, around, &mut self.filter.labels)
            .map_err(|e| why_not(&e))?;
        let told = self.told(&path.display());
        self.person.saw(&Step::Read { file: told, line });
        let mut out = Out::new(self.filter);
        out.say("File: ");
        out.file(&path, self.aliases);
        let mut shown = Vec::new();
        content(&mut out, &read, &path, &mut shown);
        let kept = kept_lines(&out, shown);
        let text = out.finish(READ);
        self.engine
            .ai_saw(self.root, &kept)
            .map_err(|e| why_not(&e))?;
        Ok(text)
    }

    fn read_finding(&mut self, id: &str) -> Result<String, Refused> {
        let found = self
            .engine
            .ai_finding(self.root, id, AROUND_FINDING, &mut self.filter.labels)
            .map_err(|e| why_not(&e))?;
        let item = &found.detail.finding;
        let told = self.told(&item.id);
        self.person.saw(&Step::ReadFinding { id: told });
        let mut out = Out::new(self.filter);
        out.say("Finding (id | severity | file | what):");
        listed(&mut out, item, self.aliases);
        out.say("\nReported by: ");
        out.data(&item.finding.module);
        out.say(", rule ");
        out.data(&item.finding.rule);
        if let Some(message) = &item.finding.message {
            out.say("\nMessage of the tool: ");
            out.data(message);
        }
        if let Some(why) = item.why {
            out.say("\nTo be confirmed because ");
            out.say(why);
        }
        if let Some(rejection) = &item.rejected {
            out.say("\nThe person rejected it: ");
            out.data(&rejection.reason);
        }
        if let Some(explain) = &found.detail.explanation {
            for (words, text) in [
                ("\nWhat it is: ", &explain.what),
                ("\nWhy it matters: ", &explain.why),
                ("\nWhat the person can change: ", &explain.fix),
                ("\nHow to confirm: ", &explain.confirm),
            ] {
                out.say(words);
                out.prose(text);
            }
        }
        if !found.detail.same_cause.is_empty() {
            out.say("\nSame cause:");
            for other in &found.detail.same_cause {
                listed(&mut out, other, self.aliases);
            }
        }
        let mut shown = Vec::new();
        match &found.code {
            Some(Ok(code)) => content(&mut out, code, &item.finding.path, &mut shown),
            Some(Err(error)) => {
                out.say("\n");
                out.say(why_not(error));
            }
            None => {}
        }
        let kept = kept_lines(&out, shown);
        let text = out.finish(READ);
        self.engine
            .ai_saw(self.root, &kept)
            .map_err(|e| why_not(&e))?;
        Ok(text)
    }

    fn note(&mut self, asked: &NoteArgs) -> Result<String, Refused> {
        let text = asked.text.trim();
        if text.is_empty() {
            return Err("Write what there is to keep.");
        }
        if text.chars().count() > NOTE_CHARS {
            return Err("Too long to keep: at most 1000 characters.");
        }
        let mut text = self.filter.prose(text);
        let mut about = Vec::new();
        if let Some(id) = &asked.finding {
            let detail = self
                .engine
                .finding(self.root, id)
                .map_err(|e| why_not(&e))?;
            let path = detail.finding.finding.path;
            if !path.as_bytes().is_empty() {
                about.push(PathBuf::from(OsStr::from_bytes(path.as_bytes())));
            }
            text = format!("Finding {}: {text}", detail.finding.id);
        }
        let keep = |about: &[PathBuf]| {
            self.engine.note(
                self.root,
                &NewNote {
                    kind: Kind::Note,
                    text: &text,
                    about,
                    channel: Channel::Ai,
                },
            )
        };
        let note = match keep(&about) {
            // The file of the finding is gone: the note is still worth keeping.
            Err(EngineError::NotInProject(_)) => keep(&[]),
            other => other,
        }
        .map_err(|e| why_not(&e))?;
        let told = self.told_words(&text);
        self.person.saw(&Step::Noted { text: told });
        let mut out = Out::new(self.filter);
        out.say("Kept, marked as written by the AI. Its id is ");
        out.data(&note.id);
        Ok(out.finish(NOTE))
    }

    fn request_check(&mut self, asked: &Why) -> Result<String, Refused> {
        if self.check_refused {
            return Err("The person already said no. Do not ask again for this question.");
        }
        if self.checks >= MOST_CHECKS {
            return Err("Enough checks for one question. Use what they gave.");
        }
        let why = sanitize_short(&self.filter.prose_line(&asked.why), WHY_CHARS);
        let only = asked.module.as_deref();
        let modules = self.engine.modules().map_err(|e| why_not(&e))?;
        if only.is_some_and(|only| !modules.iter().any(|m| m.name == only)) {
            return Err("There is no such module: ask for modules.");
        }
        // Whoever answers says whether those of the engine, which only read in
        // a closed room, may run without asking.
        let own = modules
            .iter()
            .any(|m| only.is_none_or(|only| m.name == only) && m.source != Source::BuiltIn);
        let running = why.clone();
        if !self.person.approve(&CheckRequest { why, own }) {
            self.check_refused = true;
            return Err("The person said no. Nothing was run.");
        }
        self.person.saw(&Step::Running { why: running });
        if self.cancel.is_cancelled() {
            return Err("The person cancelled.");
        }
        self.checks += 1;
        // Nothing of a file can be read before secrets were looked for, so the
        // tool that does it runs with whatever one tool was asked for.
        let first = match only {
            Some(only) => self
                .engine
                .ai_needs(self.root)
                .map_err(|e| why_not(&e))?
                .filter(|needed| needed != only),
            None => None,
        };
        let checked = {
            let person = RefCell::new(&mut *self.person);
            let watch = Watch::new(self.cancel.flag(), |progress| {
                if let Ok(mut person) = person.try_borrow_mut() {
                    person.saw(&Step::Checking(progress));
                }
            });
            match first {
                Some(first) => self
                    .engine
                    .check_watched(self.root, Some(&first), &watch)
                    .and_then(|_| self.engine.check_watched(self.root, only, &watch)),
                None => self.engine.check_watched(self.root, only, &watch),
            }
        };
        match checked {
            Ok(report) => Ok(self.checked(&report)),
            Err(error) => {
                // The person said yes: they are told why nothing came of it.
                if !matches!(error, EngineError::Cancelled) {
                    let why = sanitize_short(&error.to_string(), ERROR_CHARS);
                    self.person.saw(&Step::CheckFailed { why });
                    self.check_failed = true;
                }
                Err(why_not(&error))
            }
        }
    }

    fn modules(&mut self) -> Result<String, Refused> {
        let modules = self.engine.modules().map_err(|e| why_not(&e))?;
        self.person.saw(&Step::Modules);
        let mut out = Out::new(self.filter);
        out.say("Modules (name - what it looks for - what a run covers):");
        for module in &modules {
            out.say("\n  ");
            out.data(&module.name);
            out.say(" - ");
            out.data(&module.label);
            out.say(" - ");
            out.data(&module.scope);
            if module.source != Source::BuiltIn {
                out.say(" [the person's own]");
            }
            out.say(if module.unknown {
                " [not known whether it is installed]"
            } else if module.installed {
                " [installed]"
            } else {
                " [not installed: the person can install it]"
            });
        }
        out.say("\nNothing here runs the program of the project or tries it while it runs.");
        Ok(out.finish(MODULES))
    }

    fn suspect(&mut self, asked: &Suspect) -> Result<String, Refused> {
        if self.suspicions >= MOST_SUSPICIONS {
            return Err("Enough suspicions for one question: keep the gravest.");
        }
        let found = match asked.severity.trim().to_ascii_lowercase().as_str() {
            "high" | "critical" => Severity::High,
            "medium" => Severity::Medium,
            "low" => Severity::Low,
            _ => return Err("severity is high, medium or low."),
        };
        let confidence = match asked.certainty.trim().to_ascii_lowercase().as_str() {
            "high" => Confidence::High,
            "medium" => Confidence::Medium,
            "low" => Confidence::Low,
            _ => return Err("certainty is high, medium or low."),
        };
        let file = self.named(&asked.file)?;
        let title = self.filter.prose_line(&asked.title);
        let id = self
            .engine
            .suspect(
                self.root,
                &Suspicion {
                    file: &file,
                    line: asked.line,
                    cwe: asked.cwe,
                    title: &title,
                    impact: &self.filter.prose_line(&asked.impact),
                    confirm: &self.filter.prose_line(&asked.confirm),
                    change: &self.filter.prose_line(&asked.change),
                    severity: found,
                    confidence,
                },
            )
            .map_err(|e| why_not(&e))?;
        self.suspicions += 1;
        let told_file = self.told(&file.display());
        let title = sanitize_short(&title, SHOWN_CHARS);
        self.person.saw(&Step::Suspected {
            file: told_file,
            line: asked.line,
            title,
            severity: found,
        });
        let mut out = Out::new(self.filter);
        out.say("Kept as a suspicion, not proven, with id ");
        out.data(&id);
        Ok(out.finish(SUSPECT))
    }

    fn assess(&mut self, asked: &Assess) -> Result<String, Refused> {
        let reading = Reading::from_name(asked.verdict.trim().to_ascii_lowercase().as_str())
            .ok_or("verdict is holds, does_not_hold or unsure.")?;
        let evidence = if reading == Reading::DoesNotHold {
            let (Some(file), Some(line)) = (asked.file.as_deref(), asked.line) else {
                return Err("For does_not_hold, give the file and line you read that shows why.");
            };
            if file.trim().is_empty() || line == 0 {
                return Err("For does_not_hold, give a file name and a line numbered 1 or more.");
            }
            Some((self.named(file)?, line))
        } else {
            None
        };
        let why = self.filter.prose_line(&asked.why);
        let id = self
            .engine
            .assess(
                self.root,
                asked.finding.trim(),
                reading,
                &why,
                evidence.as_ref().map(|(file, line)| (file, *line)),
            )
            .map_err(|e| why_not(&e))?;
        self.person.saw(&Step::Assessed {
            id: id.clone(),
            reading,
        });
        let mut out = Out::new(self.filter);
        out.say("Kept beside the finding ");
        out.data(&id);
        Ok(out.finish(ASSESS))
    }

    fn profile(&mut self, asked: &Described) -> Result<String, Refused> {
        let text = asked.text.trim();
        if text.is_empty() || text.chars().count() > PROFILE_CHARS {
            return Err("Write the description in 1 to 2000 characters.");
        }
        let text = self.filter.prose(text);
        self.engine
            .note(
                self.root,
                &NewNote {
                    kind: Kind::Profile,
                    text: &text,
                    about: &[],
                    channel: Channel::Ai,
                },
            )
            .map_err(|e| why_not(&e))?;
        let told = self.told_words(&text);
        self.person.saw(&Step::Drafted { text: told });
        let mut out = Out::new(self.filter);
        out.say("Kept as a draft. The person confirms it with /profile ok, or writes their own.");
        Ok(out.finish(PROFILE))
    }

    fn checked(&mut self, report: &Report) -> String {
        let mut out = Out::new(self.filter);
        out.say("The check ran.");
        for result in &report.ran {
            out.say("\n  ");
            out.data(&result.module);
            out.say(" = ");
            out.say(result.status.as_str());
            out.say(", new findings: ");
            out.number(result.new);
            if let Some(error) = &result.error {
                out.say(" - ");
                out.data(error);
            }
        }
        for module in &report.not_installed {
            out.say("\n  not installed, so not run: ");
            out.data(module);
        }
        match report.verdict() {
            Verdict::Findings => out.say("\nThere are findings: ask for brief."),
            Verdict::Quiet => out.say(
                "\nNo current finding above information. That is only as wide as what was looked \
                 at; it does not mean there is no flaw.",
            ),
            Verdict::Incomplete(why) => {
                out.say("\nPart of it gave no result - ");
                out.data(&why);
            }
        }
        out.finish(REQUEST_CHECK)
    }
}

/// One line about a finding.
fn listed(out: &mut Out<'_>, item: &Listed, aliases: &mut Vec<RelPath>) {
    out.say("\n  ");
    out.data(&item.id);
    out.say(" | ");
    out.say(item.finding.severity.as_str());
    out.say(" | ");
    if item.finding.path.as_bytes().is_empty() {
        out.say("the whole project");
    } else {
        out.file(&item.finding.path, aliases);
    }
    if let Some(line) = item.finding.line {
        out.say(" (line ");
        out.number(line.into());
        out.say(")");
    }
    out.say(" | ");
    out.data(&item.finding.title);
    if item.stale {
        out.say(" [from before, to be confirmed]");
    }
    if item.finding.module == AI_MODULE {
        out.say(" [a suspicion of the AI, not proven]");
    }
    if let Some(opinion) = &item.opinion {
        out.say(" [an AI read it: ");
        out.say(opinion.reading.as_str());
        out.say("]");
    }
    if let Some(rejection) = &item.rejected {
        out.say(" [rejected by the person: ");
        out.data(&rejection.reason);
        out.say("]");
    }
}

/// Of the lines written, those that are in the result, as ranges.
fn kept_lines(out: &Out<'_>, shown: Vec<(RelPath, u32, usize)>) -> Vec<(RelPath, u32, u32)> {
    let mut ranges: Vec<(RelPath, u32, u32)> = Vec::new();
    for (path, line, end) in shown {
        if !out.keeps(end) {
            continue;
        }
        match ranges.last_mut() {
            Some((of, _, last)) if *of == path && *last + 1 == line => *last = line,
            _ => ranges.push((path, line, line)),
        }
    }
    ranges
}

/// Who wrote a record, as far as the engine can tell.
fn by(out: &mut Out<'_>, note: &Note) {
    out.say(match note.channel {
        Channel::Terminal => " [the person] ",
        Channel::Program => " [a script or another program] ",
        Channel::Ai => " [written by an AI: not a decision of the person] ",
    });
}

/// A long record is told by its start.
fn short(text: &str) -> String {
    match text.char_indices().nth(TOLD_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// Where the work on the project stands, from what is remembered.
fn standing(out: &mut Out<'_>, resume: &Resume, aliases: &mut Vec<RelPath>) {
    out.say("What the project is:");
    match (&resume.profile, &resume.profile_draft) {
        (None, None) => out.say(
            "\n  not said yet. Draft it with profile, and ask the person what you cannot tell \
             from the code.",
        ),
        (confirmed, draft) => {
            if let Some(note) = confirmed {
                by(out, note);
                out.prose(&note.text);
            }
            if let Some(note) = draft {
                out.say("\n  draft not confirmed by the person:");
                by(out, note);
                out.prose(&note.text);
            }
        }
    }
    if let Some(goal) = &resume.goal {
        out.say("\nGoal:");
        by(out, goal);
        out.prose(&goal.text);
    }
    for (title, notes) in [
        ("\nLeft to do:", &resume.todo),
        ("\nNot known yet:", &resume.questions),
        ("\nLatest notes:", &resume.notes),
    ] {
        if notes.is_empty() {
            continue;
        }
        out.say(title);
        for note in notes.iter().rev().take(MOST_TOLD) {
            out.say("\n ");
            by(out, note);
            out.prose(&short(&note.text));
        }
    }
    let approved: Vec<_> = resume
        .decisions
        .iter()
        .filter(|d| d.state == DecisionState::Approved)
        .collect();
    if !approved.is_empty() {
        out.say("\nDecisions the person approved:");
        for decision in approved.iter().rev().take(MOST_TOLD) {
            out.say("\n  ");
            out.prose(&short(&decision.note.text));
        }
    }
    let since = &resume.since;
    if since.compared_with != "nothing" {
        for (title, paths) in [
            ("\nAdded since the work was last noted:", &since.added),
            ("\nChanged since then:", &since.changed),
            ("\nRemoved since then:", &since.removed),
        ] {
            if paths.is_empty() {
                continue;
            }
            out.say(title);
            for path in paths.iter().take(MOST_CHANGED) {
                out.say("\n  ");
                out.file(path, aliases);
            }
        }
    }
}

/// One line of a file. The words that stand for a hidden line are our own, and
/// filtering them again would break them.
fn shown_line(out: &mut Out<'_>, text: &str) {
    for hidden in [HIDDEN, HIDDEN_CHANGED] {
        if let Some(before) = text.strip_suffix(hidden) {
            out.data(before);
            out.say(hidden);
            return;
        }
    }
    out.data(text);
}

/// The lines of a file, numbered. `shown` gets where each one ends.
fn content(
    out: &mut Out<'_>,
    file: &AiFile,
    path: &RelPath,
    shown: &mut Vec<(RelPath, u32, usize)>,
) {
    out.say("\nShown ");
    out.say(view_name(file.view));
    out.say(":");
    if let Some(next) = file.next_line {
        out.say("\n[More lines follow. Use read with line ");
        out.number(next.into());
        out.say(" to continue.]");
    }
    for line in &file.lines {
        out.say("\n");
        out.number(line.number.into());
        out.say("| ");
        shown_line(out, &line.text);
        shown.push((path.clone(), line.number, out.written()));
    }
    if file.lines.is_empty() {
        out.say("\nThere is nothing at that line.");
    }
}
