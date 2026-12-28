//! One conversation with an AI about one project, kept in its memory.

use crate::{
    AgentError, Answer, Cancel, Person, Provider, ProviderError, Question, Step, earlier,
    filter::{Filter, printable},
    port::{Port, tools},
};
use rustcry_core::{path::RelPath, record::Role, text::sanitize_short};
use rustcry_engine::{Engine, EngineError, NewMessage};
use std::path::{Path, PathBuf};

/// Longest question.
const QUESTION_CHARS: usize = 4000;
/// Most of a question that was changed by the filter that is shown again.
const SHOWN_CHARS: usize = 1000;

/// The rules of RustCry for the AI. What it may do is decided by the tools, not
/// by these words.
pub const INSTRUCTIONS: &str = include_str!("instructions.md");

/// A conversation: the labels of personal data and the numbers of files stay
/// the same from one question to the next. The provider given to
/// [`Conversation::ask`] should be the same one throughout.
pub struct Conversation {
    engine: Engine,
    root: PathBuf,
    id: Option<String>,
    filter: Filter,
    aliases: Vec<RelPath>,
    /// What was said before still has to go with a question.
    earlier: bool,
}

impl Conversation {
    /// A conversation about the folder at `path`. Nothing is read or written
    /// before the first question.
    pub fn new(engine: Engine, path: &Path) -> Result<Self, AgentError> {
        let root = path
            .canonicalize()
            .ok()
            .filter(|root| root.is_dir())
            .ok_or_else(|| EngineError::NotAFolder(path.to_owned()))?;
        // Before any AI is started, which works in the data of the engine.
        engine.check_conversation_folder(&root)?;
        Ok(Self {
            filter: Filter::new(&root, engine.data_dir()),
            engine,
            root,
            id: None,
            aliases: Vec::new(),
            earlier: false,
        })
    }

    /// Goes on with the conversation kept under `id`: what is asked and answered
    /// is added to it, and the last questions and answers go with the first
    /// question, since the AI is a new one.
    pub fn resume(engine: Engine, path: &Path, id: &str) -> Result<Self, AgentError> {
        let mut conversation = Self::new(engine, path)?;
        // One that is not kept is said now, before an AI is started.
        conversation.engine.conversation(&conversation.root, id)?;
        conversation.id = Some(id.to_owned());
        conversation.earlier = true;
        Ok(conversation)
    }

    /// Whether the next question takes with it what was said before: it was
    /// asked to, or the AI lost it, as when its service failed and its program
    /// ended. `remembers` is what the AI says of itself.
    pub fn brings_history(&self, remembers: bool) -> bool {
        self.earlier || (self.id.is_some() && !remembers)
    }

    /// The name it is kept under, once something was asked.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Puts a question to `provider`. The question is filtered before it
    /// leaves; it, what the tools gave and the answer are kept.
    pub fn ask(
        &mut self,
        question: &str,
        provider: &mut dyn Provider,
        person: &mut dyn Person,
        cancel: &Cancel,
    ) -> Result<Answer, AgentError> {
        let question = question.trim();
        if question.is_empty() {
            return Err(AgentError::EmptyQuestion);
        }
        if question.chars().count() > QUESTION_CHARS {
            return Err(AgentError::TooLong);
        }
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled.into());
        }
        let written = printable(question);
        let question = self.filter.prose(question);
        let before = match &self.id {
            Some(id) if self.brings_history(provider.remembers()) => {
                let messages = self.engine.conversation(&self.root, id)?;
                earlier::record(&messages, &mut self.filter)
            }
            _ => None,
        };
        let sent = match &before {
            Some(before) => format!("{}\n\nThe question now:\n{question}", before.text),
            None => question.clone(),
        };
        let specs = tools();
        let asked = Question {
            instructions: INSTRUCTIONS,
            tools: &specs,
            text: &sent,
        };
        provider.connect(&asked, cancel)?;
        let talk = match &self.id {
            Some(id) => id.clone(),
            None => {
                let id = self.engine.start_conversation(&self.root)?;
                self.id = Some(id.clone());
                id
            }
        };
        let (name, model) = (provider.name(), provider.model());
        let keep = |role, text: &str| {
            let message = NewMessage {
                role,
                tool: None,
                text,
                provider: &name,
                model: &model,
            };
            self.engine.keep_message(&self.root, &talk, &message)
        };
        // All that leaves is kept, also what leaves again.
        if let Some(before) = &before {
            keep(Role::Earlier, &before.text)?;
        }
        keep(Role::Question, &question)?;
        if let Some(before) = &before {
            let messages = before.messages;
            person.saw(&Step::SentAgain { messages });
        }
        // The screen has what was written: what went is said when it differs.
        if question != written {
            let text = sanitize_short(&question.replace('\n', " "), SHOWN_CHARS);
            person.saw(&Step::Rewritten { text });
        }
        let mut port = Port {
            engine: &self.engine,
            root: &self.root,
            person,
            cancel,
            filter: &mut self.filter,
            draft_filter: Filter::new(&self.root, self.engine.data_dir()),
            unfinished_line: String::new(),
            shown_draft: String::new(),
            aliases: &mut self.aliases,
            talk: &talk,
            provider: &name,
            model: &model,
            calls: 0,
            kept: 0,
            suspicions: 0,
            checks: 0,
            check_refused: false,
            check_failed: false,
            broken: None,
        };
        let answered = provider.ask(&asked, &mut port, cancel);
        port.clear_draft();
        if let Some(error) = port.broken.take() {
            return Err(error.into());
        }
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled.into());
        }
        // What no longer fits is not sent again: the next one starts anew.
        if matches!(answered, Err(ProviderError::ContextFull)) {
            self.id = None;
            self.earlier = false;
        }
        let answer = answered?;
        keep(Role::Answer, &self.filter.prose(&answer))?;
        self.earlier = false;
        Ok(Answer {
            text: printable(&answer),
        })
    }
}
