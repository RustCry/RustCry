//! The facts of a project: the current ones, by file.
//!
//! Each file's facts are tied to the content and the rules that gave them, so
//! that only what changed is read again.

use crate::{Memory, StoreError};
use rusqlite::{OptionalExtension, params};
use rustcry_core::{
    fact::{Fact, FactChange, FactKind, FileFacts},
    path::RelPath,
};
use std::collections::BTreeMap;

pub(crate) const FACTS: &str = "
CREATE TABLE source (
    module TEXT NOT NULL,
    path BLOB NOT NULL,
    sha256 TEXT NOT NULL,
    rules TEXT NOT NULL,
    complete INTEGER NOT NULL,
    PRIMARY KEY (module, path)
) WITHOUT ROWID;
CREATE TABLE fact (
    module TEXT NOT NULL,
    path BLOB NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    line INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    block TEXT NOT NULL
);
CREATE INDEX fact_file ON fact (module, path);";

/// What the facts of a file were read from.
#[derive(Clone, Debug)]
pub struct FactSource {
    /// Content of the file then.
    pub sha256: String,
    /// Fingerprint of the module that read it.
    pub rules: String,
    /// False when the tool could not read all of it.
    pub complete: bool,
}

/// The blocks of each thing of a file, to tell what differs.
type Blocks = BTreeMap<(FactKind, String), Vec<String>>;

impl Memory {
    /// What each file's facts of a module were read from.
    pub fn fact_sources(&self, module: &str) -> Result<BTreeMap<RelPath, FactSource>, StoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT path, sha256, rules, complete FROM source WHERE module = ?1")?;
        let rows = statement.query_map([module], |r| {
            Ok((
                RelPath::from_bytes(r.get::<_, Vec<u8>>(0)?),
                FactSource {
                    sha256: r.get(1)?,
                    rules: r.get(2)?,
                    complete: r.get(3)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every fact of a module, in the order of files and lines.
    pub fn facts(&self, module: &str) -> Result<Vec<Fact>, StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT kind, name, path, line, end_line FROM fact WHERE module = ?1
             ORDER BY path, line, kind, name",
        )?;
        let mut rows = statement.query([module])?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next()? {
            // A kind written by a newer engine is left out, not guessed.
            let Some(kind) = FactKind::from_name(&row.get::<_, String>(0)?) else {
                continue;
            };
            facts.push(Fact {
                kind,
                name: row.get(1)?,
                path: RelPath::from_bytes(row.get::<_, Vec<u8>>(2)?),
                line: row.get(3)?,
                end_line: row.get(4)?,
            });
        }
        Ok(facts)
    }

    /// Puts the facts of the files just read in the place of the ones before,
    /// drops those of files that are gone, and says what differs in files that
    /// had been read already. Either all of it happens or nothing does.
    pub fn replace_facts(
        &mut self,
        module: &str,
        rules: &str,
        read: &[FileFacts],
        gone: &[RelPath],
    ) -> Result<Vec<FactChange>, StoreError> {
        let transaction = self.writing()?;
        let mut changes = Vec::new();
        {
            let mut before = transaction
                .prepare("SELECT kind, name, block FROM fact WHERE module = ?1 AND path = ?2")?;
            let mut known = transaction
                .prepare("SELECT complete FROM source WHERE module = ?1 AND path = ?2")?;
            let mut clear =
                transaction.prepare("DELETE FROM fact WHERE module = ?1 AND path = ?2")?;
            let mut forget =
                transaction.prepare("DELETE FROM source WHERE module = ?1 AND path = ?2")?;
            let mut add = transaction.prepare(
                "INSERT INTO fact (module, path, kind, name, line, end_line, block)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut source = transaction.prepare(
                "INSERT OR REPLACE INTO source (module, path, sha256, rules, complete)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut blocks = |path: &RelPath| -> Result<Blocks, StoreError> {
                let mut rows = before.query(params![module, path.as_bytes()])?;
                let mut found = Blocks::new();
                while let Some(row) = rows.next()? {
                    if let Some(kind) = FactKind::from_name(&row.get::<_, String>(0)?) {
                        found
                            .entry((kind, row.get(1)?))
                            .or_default()
                            .push(row.get(2)?);
                    }
                }
                found.values_mut().for_each(|b| b.sort());
                Ok(found)
            };
            for path in gone {
                for (kind, name) in blocks(path)?.into_keys() {
                    changes.push(FactChange {
                        kind,
                        name,
                        path: path.clone(),
                        what: "removed",
                    });
                }
                clear.execute(params![module, path.as_bytes()])?;
                forget.execute(params![module, path.as_bytes()])?;
            }
            for file in read {
                let path = file.path.as_bytes();
                let had: Option<bool> = known
                    .query_row(params![module, path], |r| r.get(0))
                    .optional()?;
                let mut old = blocks(&file.path)?;
                let mut new = Blocks::new();
                clear.execute(params![module, path])?;
                for (fact, block) in &file.facts {
                    add.execute(params![
                        module,
                        path,
                        fact.kind.as_str(),
                        fact.name,
                        fact.line,
                        fact.end_line,
                        block
                    ])?;
                    new.entry((fact.kind, fact.name.clone()))
                        .or_default()
                        .push(block.clone());
                }
                source.execute(params![module, path, file.sha256, rules, file.complete])?;
                // What a tool could not read all of says nothing about removals,
                // and against it nothing can be called new.
                let Some(was_whole) = had else {
                    continue;
                };
                for ((kind, name), mut now) in new {
                    now.sort();
                    let what = match old.remove(&(kind, name.clone())) {
                        None if was_whole => "added",
                        None => continue,
                        Some(was) if was != now => "changed",
                        Some(_) => continue,
                    };
                    changes.push(FactChange {
                        kind,
                        name,
                        path: file.path.clone(),
                        what,
                    });
                }
                if file.complete {
                    changes.extend(old.into_keys().map(|(kind, name)| FactChange {
                        kind,
                        name,
                        path: file.path.clone(),
                        what: "removed",
                    }));
                }
            }
        }
        transaction.commit()?;
        Ok(changes)
    }
}
