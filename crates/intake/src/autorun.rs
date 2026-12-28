//! Finding what would start by itself, from the content of the files.

use crate::{
    gitconfig, jsonc,
    rules::{AutoRunRule, Format},
};
use globset::{GlobBuilder, GlobMatcher};
use rustcry_core::{path::RelPath, report::AutoRun, text::redact};
use serde_json::Value;

/// Longest command kept. It is untrusted text shown to a person.
const COMMAND_CHARS: usize = 400;

/// Evaluates one rule against one file. `content` is `None` when the file was
/// not read, which is reported so that a person looks at it.
pub(crate) fn evaluate(rule: &AutoRunRule, path: &RelPath, content: Option<&[u8]>) -> Vec<AutoRun> {
    let item = |command: Option<String>, unparsed: bool| AutoRun {
        rule: rule.id.clone(),
        trigger: rule.trigger,
        path: path.clone(),
        title: rule.title.clone(),
        // Settings often carry credentials: they are removed before the text
        // is shown or kept.
        command: command.map(|c| redact(&c).chars().take(COMMAND_CHARS).collect()),
        unparsed,
    };
    if rule.format == Format::Exists {
        return vec![item(None, false)];
    }
    let Some(text) = content.and_then(|c| std::str::from_utf8(c).ok()) else {
        return vec![item(None, true)];
    };
    let parsed: Option<Value> = match rule.format {
        Format::Json => serde_json::from_str(&jsonc::strip(text)).ok(),
        Format::Toml => toml::from_str::<toml::Table>(text)
            .ok()
            .and_then(|t| serde_json::to_value(t).ok()),
        Format::GitConfig => {
            return git_settings(rule, text)
                .into_iter()
                .map(|c| item(Some(c), false))
                .collect();
        }
        Format::Exists | Format::Sections | Format::Lines => None,
    };
    let Some(document) = parsed else {
        return vec![item(None, true)];
    };
    let mut found = Vec::new();
    for selector in &rule.select {
        for node in select(&document, selector) {
            if let Some(when) = &rule.when {
                let matches = select(node, &when.key)
                    .into_iter()
                    .any(|v| render(v) == when.equals);
                if !matches {
                    continue;
                }
            }
            let parts: Vec<String> = rule
                .command
                .iter()
                .flat_map(|key| select(node, key))
                .map(render)
                .filter(|s| !s.is_empty())
                .collect();
            let command = match (parts.is_empty(), node) {
                (false, _) => Some(parts.join(" ")),
                (true, Value::Null | Value::Bool(false)) => continue,
                (true, node) => Some(render(node)),
            };
            found.push(item(command, false));
        }
    }
    found
}

/// Follows a dotted path; `*` stands for any key or element.
pub(crate) fn select<'a>(root: &'a Value, path: &str) -> Vec<&'a Value> {
    let mut nodes = vec![root];
    for part in path.split('.') {
        nodes = nodes
            .into_iter()
            .flat_map(|node| -> Vec<&Value> {
                match node {
                    Value::Object(map) if part == "*" => map.values().collect(),
                    Value::Array(list) if part == "*" => list.iter().collect(),
                    Value::Object(map) => map.get(part).into_iter().collect(),
                    _ => Vec::new(),
                }
            })
            .collect();
    }
    nodes
}

pub(crate) fn render(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(list) => list.iter().map(render).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

/// Settings named by the rule. A selector may use `*` and may end in `=!` to
/// keep only values that start a shell command.
fn git_settings(rule: &AutoRunRule, text: &str) -> Vec<String> {
    let matchers: Vec<(GlobMatcher, bool)> = rule
        .select
        .iter()
        .filter_map(|selector| {
            let (pattern, shell_only) = match selector.strip_suffix("=!") {
                Some(pattern) => (pattern, true),
                None => (selector.as_str(), false),
            };
            let glob = GlobBuilder::new(pattern)
                .case_insensitive(true)
                .build()
                .ok()?;
            Some((glob.compile_matcher(), shell_only))
        })
        .collect();
    gitconfig::parse(text)
        .into_iter()
        .filter(|s| {
            matchers.iter().any(|(m, shell_only)| {
                m.is_match(&s.key) && (!shell_only || s.value.starts_with('!'))
            })
        })
        // A monitor set to a boolean uses the built-in one and starts nothing.
        // Only for that key: elsewhere "true" is the name of a folder or program.
        .filter(|s| {
            !s.value.is_empty()
                && !(s.key.eq_ignore_ascii_case("core.fsmonitor")
                    && matches!(s.value.to_ascii_lowercase().as_str(), "true" | "false"))
        })
        .map(|s| format!("{} = {}", s.key, s.value))
        .collect()
}
