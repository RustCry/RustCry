//! What the settings files of a project declare: its parts, where it starts
//! and what it uses. Which files and which fields is data of the rule packs.

use crate::{
    autorun::{render, select},
    jsonc,
    rules::{Format, ManifestRule},
};
use rustcry_core::{
    map::{Declared, DeclaredKind},
    path::RelPath,
    text::redact,
};
use serde_json::Value;

/// Longest name or detail kept: it is text of the project.
const TEXT_CHARS: usize = 200;
/// Most declarations taken from one file.
const PER_FILE: usize = 500;

fn clean(text: &str) -> String {
    redact(text.trim()).chars().take(TEXT_CHARS).collect()
}

/// What `content` declares under `rule`, and whether that is all of it, or
/// nothing when it cannot be read as the rule says.
pub(crate) fn read(
    rule: &ManifestRule,
    path: &RelPath,
    content: &[u8],
) -> Option<(Vec<Declared>, bool)> {
    let text = std::str::from_utf8(content).ok()?;
    let mut found = Vec::new();
    let mut whole = true;
    let mut add = |kind, name: &str, detail: Option<&str>, line| {
        let name = clean(name);
        if !name.is_empty() && found.len() >= PER_FILE {
            whole = false;
        } else if !name.is_empty() {
            found.push(Declared {
                kind,
                path: path.clone(),
                name,
                detail: detail.map(clean).filter(|d| !d.is_empty()),
                line,
            });
        }
    };
    let wanted = [
        (DeclaredKind::Service, &rule.service),
        (DeclaredKind::Entry, &rule.entry),
        (DeclaredKind::Dependency, &rule.dependency),
        (DeclaredKind::Name, &rule.name),
    ];
    match rule.format {
        Format::Json | Format::Toml => {
            let document: Value = if rule.format == Format::Json {
                serde_json::from_str(&jsonc::strip(text)).ok()?
            } else {
                serde_json::to_value(toml::from_str::<toml::Table>(text).ok()?).ok()?
            };
            for (kind, selectors) in wanted {
                for selector in selectors {
                    for node in select(&document, selector) {
                        match node {
                            // Each key is a name, with its value beside it.
                            Value::Object(map) => {
                                for (name, value) in map {
                                    let detail = match value {
                                        Value::Object(_) => None,
                                        other => Some(render(other)),
                                    };
                                    add(kind, name, detail.as_deref(), None);
                                }
                            }
                            Value::Array(list) => {
                                for value in list {
                                    add(kind, &render(value), None, None);
                                }
                            }
                            Value::Null => {}
                            // A single name stands for the folder of the file.
                            value if kind == DeclaredKind::Name => {
                                add(kind, &render(value), None, None);
                            }
                            // The field, without the marks of the rule.
                            value => add(
                                kind,
                                &selector.replace("*.", ""),
                                Some(&render(value)),
                                None,
                            ),
                        }
                    }
                }
            }
        }
        Format::Sections => {
            for (kind, sections) in wanted {
                for section in sections {
                    for (name, line) in children(text, section) {
                        add(kind, name, None, Some(line));
                    }
                }
            }
        }
        Format::Lines => {
            let mut inside = false;
            for (number, raw) in (1_u32..).zip(text.lines()) {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                    continue;
                }
                if let Some((open, close)) = &rule.block {
                    if line == open {
                        inside = true;
                        continue;
                    }
                    if inside {
                        if line == close {
                            inside = false;
                        } else {
                            add(DeclaredKind::Dependency, line, None, Some(number));
                        }
                        continue;
                    }
                }
                for (kind, prefixes) in wanted {
                    let matched = prefixes
                        .iter()
                        .find_map(|p| line.strip_prefix(p.as_str()).map(|rest| (p.trim(), rest)));
                    match matched {
                        // How it starts: the word of the line, then what it runs.
                        Some((word, rest)) if kind == DeclaredKind::Entry && !word.is_empty() => {
                            add(kind, word, Some(rest), Some(number));
                        }
                        Some((_, rest)) => add(kind, rest, None, Some(number)),
                        None => {}
                    }
                }
            }
        }
        Format::GitConfig | Format::Exists => return None,
    }
    Some((found, whole))
}

/// The names directly under a top-level `section:` of an indented file, with
/// their lines. Only that layout is understood: a section written on one line
/// yields nothing.
fn children<'a>(text: &'a str, section: &str) -> Vec<(&'a str, u32)> {
    let mut found = Vec::new();
    let mut inside = false;
    let mut depth = None;
    for (number, line) in (1_u32..).zip(text.lines()) {
        let content = line.trim_start();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let indent = line.len() - content.len();
        if indent == 0 {
            // What follows ` #` is said to the reader, not to the program.
            inside = content
                .strip_prefix(section)
                .is_some_and(|rest| rest.split(" #").next().is_some_and(|r| r.trim_end() == ":"));
            depth = None;
            continue;
        }
        if inside
            && indent == *depth.get_or_insert(indent)
            && let Some((name, _)) = content.split_once(':')
        {
            found.push((name.trim_matches(['"', '\'']), number));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_beside_a_section_does_not_hide_what_is_in_it() {
        let text = "services: # the application\n  web:\n    image: x\n  db:\n";
        assert_eq!(children(text, "services"), [("web", 2), ("db", 4)]);
        assert!(children("services: none\n  web:\n", "services").is_empty());
    }
}
