//! Conversations with the AI: what was asked, what the engine sent to it and
//! what it answered. Messages are only added, and kept as they were given; a
//! conversation is only deleted whole.

use crate::{Memory, StoreError};
use rusqlite::{OptionalExtension, params};
use rustcry_core::record::Role;

/// Conversations and their messages.
pub(crate) const TALKS: &str = "
CREATE TABLE talk (
    -- Never given out again: a person may delete by a number read a while ago.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    at_ms INTEGER NOT NULL
);
CREATE TABLE message (
    id INTEGER PRIMARY KEY,
    talk INTEGER NOT NULL,
    role TEXT NOT NULL,
    tool TEXT,
    text TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    at_ms INTEGER NOT NULL
);
CREATE INDEX message_by_talk ON message (talk);";

/// One message of a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Whose it is.
    pub role: Role,
    /// The tool it came from, for a result.
    pub tool: Option<String>,
    /// The text, which the caller has already filtered.
    pub text: String,
    /// Who the conversation was with.
    pub provider: String,
    /// The model, as the provider names it.
    pub model: String,
    /// When, in milliseconds since 1970.
    pub at_ms: i64,
}

/// A conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Talk {
    /// Short name.
    pub id: String,
    /// The number a person calls it by. It stays while the conversation does,
    /// and no other one is given it afterwards.
    pub number: u64,
    /// When it started, in milliseconds since 1970.
    pub at_ms: i64,
    /// Messages in it.
    pub messages: u64,
    /// The first question, when one was kept.
    pub question: Option<String>,
    /// Larger for the one that was added to last; 0 with no message.
    pub latest: i64,
}

impl Memory {
    /// Starts a conversation. Returns its short name.
    pub fn start_talk(&mut self, at_ms: i64) -> Result<String, StoreError> {
        let name: String = uuid::Uuid::new_v4().simple().to_string();
        let transaction = self.writing()?;
        transaction.execute(
            "INSERT INTO talk (name, at_ms) VALUES (?1, ?2)",
            params![name, at_ms],
        )?;
        transaction.commit()?;
        Ok(name)
    }

    /// Adds a message. False when there is no conversation of that name.
    pub fn add_message(&mut self, talk: &str, message: &Message) -> Result<bool, StoreError> {
        let transaction = self.writing()?;
        let added = transaction.execute(
            "INSERT INTO message (talk, role, tool, text, provider, model, at_ms)
             SELECT id, ?2, ?3, ?4, ?5, ?6, ?7 FROM talk WHERE name = ?1",
            params![
                talk,
                message.role.as_str(),
                message.tool,
                message.text,
                message.provider,
                message.model,
                message.at_ms,
            ],
        )?;
        transaction.commit()?;
        Ok(added > 0)
    }

    /// The messages of a conversation, oldest first; nothing when there is no
    /// conversation of that name.
    pub fn messages(&self, talk: &str) -> Result<Option<Vec<Message>>, StoreError> {
        let number: Option<i64> = self
            .connection
            .query_row("SELECT id FROM talk WHERE name = ?1", [talk], |r| r.get(0))
            .optional()?;
        let Some(number) = number else {
            return Ok(None);
        };
        let mut statement = self.connection.prepare(
            "SELECT role, tool, text, provider, model, at_ms
             FROM message WHERE talk = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([number], |r| {
            Ok(Message {
                role: Role::from_name(&r.get::<_, String>(0)?),
                tool: r.get(1)?,
                text: r.get(2)?,
                provider: r.get(3)?,
                model: r.get(4)?,
                at_ms: r.get(5)?,
            })
        })?;
        Ok(Some(rows.collect::<Result<_, _>>()?))
    }

    /// Every conversation, the oldest first.
    pub fn talks(&self) -> Result<Vec<Talk>, StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT t.name, t.id, t.at_ms, count(m.id), coalesce(max(m.id), 0),
                    (SELECT text FROM message
                     WHERE talk = t.id AND role = ?1 ORDER BY id LIMIT 1)
             FROM talk t LEFT JOIN message m ON m.talk = t.id
             GROUP BY t.id ORDER BY t.id",
        )?;
        let rows = statement.query_map([Role::Question.as_str()], |r| {
            Ok(Talk {
                id: r.get(0)?,
                number: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                at_ms: r.get(2)?,
                messages: u64::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                latest: r.get(4)?,
                question: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Deletes a conversation and its messages. False when there is none of
    /// that name.
    pub fn delete_talk(&mut self, talk: &str) -> Result<bool, StoreError> {
        let transaction = self.writing()?;
        transaction.execute(
            "DELETE FROM message WHERE talk IN (SELECT id FROM talk WHERE name = ?1)",
            [talk],
        )?;
        let deleted = transaction.execute("DELETE FROM talk WHERE name = ?1", [talk])?;
        transaction.commit()?;
        // So that the text does not linger in the journal. Best effort.
        let _: Result<i64, _> =
            self.connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0));
        Ok(deleted > 0)
    }
}
