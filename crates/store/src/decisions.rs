//! What was decided about a project, and how each decision came to stand.
//!
//! A decision is a record with more to it. Nothing is rewritten: approving,
//! rejecting and replacing each add a ruling.

use crate::{Memory, StoreError, notes};
use rusqlite::{OptionalExtension, Transaction, params};
use rustcry_core::{
    path::RelPath,
    record::{Channel, DecisionState, Kind},
    text::redact,
};
use std::collections::BTreeMap;

/// What goes with a decision, its rulings and what each approval looked at.
pub(crate) const DECISIONS: &str = "
CREATE TABLE choice (
    record INTEGER PRIMARY KEY,
    why TEXT,
    alternatives TEXT NOT NULL,
    consequences TEXT NOT NULL,
    decided_by TEXT,
    replaces INTEGER
);
CREATE TABLE ruling (
    id INTEGER PRIMARY KEY,
    record INTEGER NOT NULL,
    state TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    channel TEXT NOT NULL,
    reason TEXT
);
CREATE TABLE reviewed (
    ruling INTEGER NOT NULL,
    reading INTEGER,
    path BLOB NOT NULL,
    basis TEXT NOT NULL,
    PRIMARY KEY (ruling, path)
) WITHOUT ROWID;";

/// What a new decision says.
#[derive(Debug, Default)]
pub struct DecisionText {
    /// What was decided.
    pub text: String,
    /// The reason.
    pub why: Option<String>,
    /// What else was considered.
    pub alternatives: Vec<String>,
    /// What follows from it.
    pub consequences: Vec<String>,
    /// Who decided, as written.
    pub by: Option<String>,
}

/// One change of where a decision stands.
#[derive(Clone, Debug)]
pub struct Ruling {
    /// Where it stands from then on.
    pub state: DecisionState,
    /// When, in milliseconds since 1970.
    pub at_ms: i64,
    /// How it reached the engine. Not who did it.
    pub channel: Channel,
    /// Why.
    pub reason: Option<String>,
}

/// A decision with everything said of it.
#[derive(Clone, Debug)]
pub struct StoredDecision {
    /// The record itself. What it is about, and the reading it is compared
    /// with, are those of the latest approval when there is one.
    pub record: crate::Record,
    /// What it says, besides its text.
    pub why: Option<String>,
    /// What else was considered.
    pub alternatives: Vec<String>,
    /// What follows from it.
    pub consequences: Vec<String>,
    /// Who decided, as written.
    pub by: Option<String>,
    /// The decision it is meant to take the place of.
    pub replaces: Option<String>,
    /// The approved decision that took its place.
    pub replaced_by: Option<String>,
    /// Every ruling, oldest first. The last one stands.
    pub rulings: Vec<Ruling>,
}

impl StoredDecision {
    /// Where it stands.
    pub fn state(&self) -> DecisionState {
        self.rulings
            .last()
            .map_or(DecisionState::Proposed, |r| r.state)
    }
}

/// Why a ruling was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// There is no decision of that name.
    Unknown,
    /// The decision is over: rejected or replaced.
    Over(DecisionState),
    /// What it was to replace is over already.
    ReplacedIsOver(String, DecisionState),
}

fn number_and_state(
    transaction: &Transaction<'_>,
    name: &str,
) -> Result<Option<(i64, DecisionState, Option<i64>)>, StoreError> {
    Ok(transaction
        .query_row(
            "SELECT r.id,
                    (SELECT state FROM ruling WHERE record = r.id ORDER BY id DESC LIMIT 1),
                    d.replaces
             FROM record r JOIN choice d ON d.record = r.id WHERE r.name = ?1",
            [name],
            |row| {
                let state: Option<String> = row.get(1)?;
                Ok((
                    row.get(0)?,
                    state.map_or(DecisionState::Proposed, |s| DecisionState::from_name(&s)),
                    row.get(2)?,
                ))
            },
        )
        .optional()?)
}

fn rule(
    transaction: &Transaction<'_>,
    record: i64,
    state: DecisionState,
    channel: Channel,
    at_ms: i64,
    reason: Option<&str>,
) -> Result<i64, StoreError> {
    transaction.execute(
        "INSERT INTO ruling (record, state, at_ms, channel, reason) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            record,
            state.as_str(),
            at_ms,
            channel.as_str(),
            reason.map(redact),
        ],
    )?;
    Ok(transaction.last_insert_rowid())
}

/// Marks a decision approved, with what it was about like then, and takes the
/// one it replaces out of force.
fn approve(
    transaction: &Transaction<'_>,
    record: i64,
    replaces: Option<i64>,
    channel: Channel,
    at_ms: i64,
    about: &[(RelPath, String)],
) -> Result<Option<Refused>, StoreError> {
    if let Some(old) = replaces {
        let (name, state): (String, Option<String>) = transaction.query_row(
            "SELECT name, (SELECT state FROM ruling WHERE record = ?1 ORDER BY id DESC LIMIT 1)
             FROM record WHERE id = ?1",
            [old],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let state = state.map_or(DecisionState::Proposed, |s| DecisionState::from_name(&s));
        // Approving again what already replaced it changes nothing.
        let own: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM ruling WHERE record = ?1 AND state = 'approved')",
            [record],
            |row| row.get(0),
        )?;
        if !own {
            if state.is_over() {
                return Ok(Some(Refused::ReplacedIsOver(name, state)));
            }
            rule(
                transaction,
                old,
                DecisionState::Superseded,
                channel,
                at_ms,
                None,
            )?;
        }
    }
    let ruling = rule(
        transaction,
        record,
        DecisionState::Approved,
        channel,
        at_ms,
        None,
    )?;
    for (path, basis) in about {
        transaction.execute(
            "INSERT OR IGNORE INTO reviewed (ruling, reading, path, basis)
             VALUES (?1, (SELECT max(id) FROM reading), ?2, ?3)",
            params![ruling, path.as_bytes(), basis],
        )?;
    }
    Ok(None)
}

fn list(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

fn stored(list: &[String]) -> String {
    let clean: Vec<String> = list.iter().map(|s| redact(s)).collect();
    serde_json::to_string(&clean).unwrap_or_else(|_| "[]".to_owned())
}

impl Memory {
    /// Keeps a new decision, proposed or already approved, in one go. Returns
    /// its short name. `replaces` is the name of the one it is to take the
    /// place of.
    pub fn add_decision(
        &mut self,
        decision: &DecisionText,
        replaces: Option<&str>,
        approved: bool,
        channel: Channel,
        at_ms: i64,
        about: &[(RelPath, String)],
    ) -> Result<Result<String, Refused>, StoreError> {
        let transaction = self.writing()?;
        let old = match replaces {
            Some(name) => match number_and_state(&transaction, name)? {
                Some((_, state, _)) if state.is_over() => {
                    return Ok(Err(Refused::ReplacedIsOver(name.to_owned(), state)));
                }
                Some((number, _, _)) => Some(number),
                None => return Ok(Err(Refused::Unknown)),
            },
            None => None,
        };
        let name = notes::insert(
            &transaction,
            Kind::Decision,
            &decision.text,
            channel,
            at_ms,
            about,
        )?;
        let record: i64 =
            transaction.query_row("SELECT id FROM record WHERE name = ?1", [&name], |r| {
                r.get(0)
            })?;
        transaction.execute(
            "INSERT INTO choice (record, why, alternatives, consequences, decided_by, replaces)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                record,
                decision.why.as_deref().map(redact),
                stored(&decision.alternatives),
                stored(&decision.consequences),
                decision.by.as_deref().map(redact),
                old,
            ],
        )?;
        if approved {
            if let Some(refused) = approve(&transaction, record, old, channel, at_ms, about)? {
                return Ok(Err(refused));
            }
        } else {
            rule(
                &transaction,
                record,
                DecisionState::Proposed,
                channel,
                at_ms,
                None,
            )?;
        }
        transaction.commit()?;
        Ok(Ok(name))
    }

    /// Approves or rejects a decision. `about` is what its files are like now,
    /// kept with an approval. Nothing is written when refused.
    pub fn rule_decision(
        &mut self,
        name: &str,
        approved: bool,
        reason: Option<&str>,
        channel: Channel,
        at_ms: i64,
        about: &[(RelPath, String)],
    ) -> Result<Option<Refused>, StoreError> {
        let transaction = self.writing()?;
        let Some((record, state, replaces)) = number_and_state(&transaction, name)? else {
            return Ok(Some(Refused::Unknown));
        };
        if state.is_over() {
            return Ok(Some(Refused::Over(state)));
        }
        if approved {
            if let Some(refused) = approve(&transaction, record, replaces, channel, at_ms, about)? {
                return Ok(Some(refused));
            }
        } else {
            rule(
                &transaction,
                record,
                DecisionState::Rejected,
                channel,
                at_ms,
                reason,
            )?;
        }
        transaction.commit()?;
        Ok(None)
    }

    /// Every decision, oldest first.
    pub fn choices(&self) -> Result<Vec<StoredDecision>, StoreError> {
        let records = self.records()?;
        let names: BTreeMap<i64, String> = {
            let mut statement = self.connection.prepare("SELECT id, name FROM record")?;
            let rows = statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut decisions = Vec::new();
        for record in records.into_iter().filter(|r| r.kind == Kind::Decision) {
            let (number, why, alternatives, consequences, by, replaces) =
                self.connection.query_row(
                    "SELECT r.id, d.why, d.alternatives, d.consequences, d.decided_by, d.replaces
                 FROM record r JOIN choice d ON d.record = r.id WHERE r.name = ?1",
                    [&record.id],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<i64>>(5)?,
                        ))
                    },
                )?;
            let mut statement = self.connection.prepare(
                "SELECT state, at_ms, channel, reason FROM ruling WHERE record = ?1 ORDER BY id",
            )?;
            let rulings = statement
                .query_map([number], |r| {
                    Ok(Ruling {
                        state: DecisionState::from_name(&r.get::<_, String>(0)?),
                        at_ms: r.get(1)?,
                        channel: Channel::from_name(&r.get::<_, String>(2)?),
                        reason: r.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut record = record;
            self.as_approved(number, &mut record)?;
            let replaced_by: Option<String> = self
                .connection
                .query_row(
                    "SELECT r.name FROM choice d JOIN record r ON r.id = d.record
                     WHERE d.replaces = ?1
                       AND EXISTS (SELECT 1 FROM ruling g WHERE g.record = d.record AND g.state = 'approved')
                     ORDER BY d.record LIMIT 1",
                    [number],
                    |r| r.get(0),
                )
                .optional()?;
            let superseded = rulings
                .last()
                .is_some_and(|r| r.state == DecisionState::Superseded);
            decisions.push(StoredDecision {
                record,
                why,
                alternatives: list(&alternatives),
                consequences: list(&consequences),
                by,
                replaces: replaces.and_then(|old| names.get(&old).cloned()),
                replaced_by: replaced_by.filter(|_| superseded),
                rulings,
            });
        }
        Ok(decisions)
    }

    /// Puts in a record what its files were like at the latest approval.
    fn as_approved(&self, number: i64, record: &mut crate::Record) -> Result<(), StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT reading, path, basis FROM reviewed WHERE ruling =
             (SELECT max(id) FROM ruling WHERE record = ?1 AND state = 'approved')",
        )?;
        let mut rows = statement.query([number])?;
        while let Some(row) = rows.next()? {
            record.reading = row.get(0)?;
            let path = RelPath::from_bytes(row.get::<_, Vec<u8>>(1)?);
            let basis: String = row.get(2)?;
            if let Some(about) = record.about.iter_mut().find(|a| a.0 == path) {
                about.1 = basis;
            }
        }
        Ok(())
    }
}
