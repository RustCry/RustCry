//! Keeping the conversations with the AI. What is kept is what was sent: the
//! caller filters it before it leaves, and the same text is stored here.

use crate::{Engine, EngineError, notes::now_ms};
use rustcry_core::record::Role;
use rustcry_store::{Memory, Message, Talk};
use std::path::{Path, PathBuf};

/// A message to keep.
#[derive(Debug)]
pub struct NewMessage<'a> {
    /// Whose it is.
    pub role: Role,
    /// The tool it came from, for a result.
    pub tool: Option<&'a str>,
    /// The text, already filtered.
    pub text: &'a str,
    /// Who the conversation is with.
    pub provider: &'a str,
    /// The model, as the provider names it.
    pub model: &'a str,
}

impl Engine {
    /// The folder conversations are about, never one that holds the data of
    /// the engine.
    fn talked_about(&self, path: &Path) -> Result<PathBuf, EngineError> {
        let root = path
            .canonicalize()
            .ok()
            .filter(|root| root.is_dir())
            .ok_or_else(|| EngineError::NotAFolder(path.to_owned()))?;
        if self.data_inside(&root) {
            return Err(EngineError::DataInProject);
        }
        Ok(root)
    }

    /// The memory of a folder, which is not listed for this.
    fn memory_at(&self, path: &Path) -> Result<Memory, EngineError> {
        Ok(Memory::open(&self.data, &self.talked_about(path)?)?)
    }

    /// The memory of a folder that has conversations to look for: none is made
    /// for one that is not remembered.
    fn memory_kept(&self, path: &Path) -> Result<Option<Memory>, EngineError> {
        let root = self.talked_about(path)?;
        if !self.remembers(&root)? {
            return Ok(None);
        }
        Ok(Some(Memory::open(&self.data, &root)?))
    }

    /// Fails when the folder at `path` cannot be talked about: it is not one,
    /// or the data of the engine would be written inside it. Nothing is created.
    pub fn check_conversation_folder(&self, path: &Path) -> Result<(), EngineError> {
        self.talked_about(path).map(drop)
    }

    /// Starts a conversation about a folder. Returns its short name.
    pub fn start_conversation(&self, path: &Path) -> Result<String, EngineError> {
        Ok(self.memory_at(path)?.start_talk(now_ms())?)
    }

    /// Adds a message to a conversation.
    pub fn keep_message(
        &self,
        path: &Path,
        conversation: &str,
        message: &NewMessage<'_>,
    ) -> Result<(), EngineError> {
        let message = Message {
            role: message.role,
            tool: message.tool.map(str::to_owned),
            text: message.text.to_owned(),
            provider: message.provider.to_owned(),
            model: message.model.to_owned(),
            at_ms: now_ms(),
        };
        // A memory that was forgotten meanwhile is not made again.
        let added = self
            .memory_kept(path)?
            .map(|mut memory| memory.add_message(conversation, &message))
            .transpose()?;
        if added == Some(true) {
            Ok(())
        } else {
            Err(EngineError::UnknownConversation(conversation.to_owned()))
        }
    }

    /// The messages of a conversation, oldest first.
    pub fn conversation(
        &self,
        path: &Path,
        conversation: &str,
    ) -> Result<Vec<Message>, EngineError> {
        self.memory_kept(path)?
            .map(|memory| memory.messages(conversation))
            .transpose()?
            .flatten()
            .ok_or_else(|| EngineError::UnknownConversation(conversation.to_owned()))
    }

    /// The conversations kept about a folder, the oldest first. A folder that
    /// is not remembered has none, and stays not remembered.
    pub fn conversations(&self, path: &Path) -> Result<Vec<Talk>, EngineError> {
        let memory = self.memory_kept(path)?;
        Ok(memory
            .map(|memory| memory.talks())
            .transpose()?
            .unwrap_or_default())
    }

    /// The conversation a person means by `which`: its number or its name.
    pub fn find_conversation(&self, path: &Path, which: &str) -> Result<Talk, EngineError> {
        let number = which.parse::<u64>().ok();
        self.conversations(path)?
            .into_iter()
            .find(|talk| talk.id == which || Some(talk.number) == number)
            .ok_or_else(|| EngineError::UnknownConversation(which.to_owned()))
    }

    /// The conversation that was added to last.
    pub fn last_conversation(&self, path: &Path) -> Result<Talk, EngineError> {
        self.conversations(path)?
            .into_iter()
            .filter(|talk| talk.messages > 0)
            .max_by_key(|talk| talk.latest)
            .ok_or(EngineError::NoConversation)
    }

    /// Deletes one conversation, by its name.
    pub fn delete_conversation(&self, path: &Path, conversation: &str) -> Result<(), EngineError> {
        let deleted = self
            .memory_kept(path)?
            .map(|mut memory| memory.delete_talk(conversation))
            .transpose()?;
        if deleted == Some(true) {
            Ok(())
        } else {
            Err(EngineError::UnknownConversation(conversation.to_owned()))
        }
    }
}
