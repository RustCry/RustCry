//! Reading SARIF, the common report format of analysis tools.
//!
//! Only rule, level, message, file and line are read. Code snippets, which may
//! hold the secret that was found, are never deserialised. A report that does
//! not say it looked and found nothing is an error, not a clean result.

use rustcry_core::{
    finding::{Finding, Severity},
    path::RelPath,
    text::redact,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};

/// Most findings accepted from one run.
pub(crate) const MAX_FINDINGS: usize = 10_000;
const TEXT_CHARS: usize = 300;

/// Why a report cannot be used. It never quotes the report.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReportError {
    /// Not JSON of the expected shape.
    #[error("the report is not valid (line {line}, column {column})")]
    Syntax {
        /// Line in the report.
        line: usize,
        /// Column in the report.
        column: usize,
    },
    /// The report holds no run.
    #[error("the report describes no run")]
    NoRun,
    /// A run does not list results, so it cannot be taken as finding nothing.
    #[error("the report does not list results")]
    NoResults,
}

/// Runs and results are read one at a time: a part that cannot be read does not
/// take the others with it, and results past the limit are never built.
#[derive(Deserialize)]
struct Report<'a> {
    #[serde(borrow)]
    runs: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct SarifRun<'a> {
    tool: Tool,
    #[serde(borrow)]
    results: Option<Vec<&'a RawValue>>,
    #[serde(default)]
    invocations: Vec<Invocation>,
}

#[derive(Deserialize)]
struct Tool {
    driver: Driver,
}

#[derive(Deserialize)]
struct Driver {
    #[serde(default)]
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
struct Invocation {
    #[serde(default, rename = "executionSuccessful")]
    execution_successful: Option<bool>,
    #[serde(default, rename = "toolExecutionNotifications")]
    execution: Vec<Notification>,
    #[serde(default, rename = "toolConfigurationNotifications")]
    configuration: Vec<Notification>,
}

#[derive(Deserialize)]
struct Notification {
    #[serde(default)]
    message: Text,
    #[serde(default)]
    level: Option<String>,
}

#[derive(Deserialize)]
struct Rule {
    id: String,
    #[serde(default, rename = "shortDescription")]
    short_description: Text,
    #[serde(default, rename = "defaultConfiguration")]
    default_configuration: Configuration,
    #[serde(default)]
    properties: Properties,
}

#[derive(Default, Deserialize)]
struct Configuration {
    #[serde(default)]
    level: Option<String>,
}

#[derive(Default, Deserialize)]
struct Properties {
    /// A score from 0 to 10, written as text.
    #[serde(default, rename = "security-severity")]
    security_severity: Option<String>,
}

#[derive(Default, Deserialize)]
struct Text {
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct SarifResult {
    #[serde(default, rename = "ruleId")]
    rule_id: String,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    message: Text,
    #[serde(default)]
    locations: Vec<Location>,
}

#[derive(Deserialize)]
struct Location {
    #[serde(rename = "physicalLocation")]
    physical: Option<Physical>,
}

#[derive(Deserialize)]
struct Physical {
    #[serde(rename = "artifactLocation")]
    artifact: Artifact,
    #[serde(default)]
    region: Option<Region>,
}

#[derive(Deserialize)]
struct Artifact {
    #[serde(default)]
    uri: String,
}

#[derive(Deserialize)]
struct Region {
    #[serde(rename = "startLine")]
    start_line: Option<u32>,
    #[serde(default, rename = "endLine")]
    end_line: Option<u32>,
}

/// What to keep from a report.
pub(crate) struct Options<'a> {
    pub module: &'a str,
    pub severity: Option<Severity>,
    pub keep_messages: bool,
    pub title_from_message: bool,
    pub omits_empty_results: bool,
    /// The files the tool was given, by their name in the project.
    pub given: &'a BTreeMap<RelPath, String>,
    /// Renamed files: the name the tool saw and the name in the project.
    pub renamed: &'a BTreeMap<RelPath, RelPath>,
}

/// A report that could be read.
#[derive(Debug)]
pub(crate) struct Parsed {
    pub findings: Vec<Finding>,
    /// Why the report does not cover everything. Empty when it does.
    pub incomplete: Vec<String>,
    /// The tool itself says it did not finish.
    pub unfinished: bool,
    /// Files it says it could not read whole, whatever it calls the problem.
    pub troubled: BTreeSet<RelPath>,
}

pub(crate) fn parse(report: &[u8], options: &Options<'_>) -> Result<Parsed, ReportError> {
    let report: Report = serde_json::from_slice(report).map_err(|e| ReportError::Syntax {
        line: e.line(),
        column: e.column(),
    })?;
    if report.runs.is_empty() {
        return Err(ReportError::NoRun);
    }
    let mut findings = Vec::new();
    let mut incomplete = Vec::new();
    let mut unfinished = false;
    let mut errors = 0_usize;
    let mut unreadable = 0_usize;
    let mut unplaced = 0_usize;
    let mut usable = 0_usize;
    let mut troubled = BTreeSet::new();
    let seen = names_seen(options.given, options.renamed);
    for run in report.runs {
        let Ok(run) = serde_json::from_str::<SarifRun<'_>>(run.get()) else {
            incomplete.push("a part of the report could not be read".to_owned());
            unfinished = true;
            continue;
        };
        let succeeded = !run.invocations.is_empty()
            && run
                .invocations
                .iter()
                .all(|i| i.execution_successful == Some(true));
        let results = match run.results {
            Some(results) => results,
            None if options.omits_empty_results && succeeded => Vec::new(),
            None => {
                incomplete.push("a part of the report lists no results".to_owned());
                unfinished = true;
                continue;
            }
        };
        usable += 1;
        if run
            .invocations
            .iter()
            .any(|i| i.execution_successful == Some(false))
        {
            incomplete.push("the tool says it did not finish".to_owned());
            unfinished = true;
        }
        troubled.extend(
            run.invocations
                .iter()
                .flat_map(|i| i.execution.iter().chain(&i.configuration))
                .filter_map(|n| troubled_file(&n.message.text, &seen)),
        );
        let is_error = |n: &&Notification| n.level.as_deref() == Some("error");
        // Errors met reading single files leave the rest looked at. Errors in
        // its settings mean the run as a whole cannot be relied on.
        if run
            .invocations
            .iter()
            .any(|i| i.configuration.iter().any(|n| is_error(&n)))
        {
            unfinished = true;
        }
        errors += run
            .invocations
            .iter()
            .flat_map(|i| i.execution.iter().chain(&i.configuration))
            .filter(is_error)
            .count();
        let rules: BTreeMap<String, Rule> = run
            .tool
            .driver
            .rules
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();
        for result in results {
            if findings.len() >= MAX_FINDINGS {
                incomplete.push(format!("only the first {MAX_FINDINGS} results were kept"));
                break;
            }
            let Ok(result) = serde_json::from_str::<SarifResult>(result.get()) else {
                unreadable += 1;
                continue;
            };
            let (finding, placed) = finding(result, &rules, &seen, options);
            unplaced += usize::from(!placed);
            findings.push(finding);
        }
    }
    if usable == 0 {
        return Err(ReportError::NoResults);
    }
    if unreadable > 0 {
        incomplete.push(format!("{unreadable} result(s) could not be read"));
        unfinished = true;
    }
    if unplaced > 0 {
        incomplete.push(format!(
            "{unplaced} result(s) point at no single file that was given"
        ));
    }
    if errors > 0 {
        incomplete.push(format!("the tool reported {errors} error(s) while reading"));
    }
    incomplete.sort();
    incomplete.dedup();
    findings.sort_by(|a, b| {
        (a.severity, &a.path, a.line, &a.rule, &a.title, &a.message)
            .cmp(&(b.severity, &b.path, b.line, &b.rule, &b.title, &b.message))
    });
    findings.dedup_by(|a, b| {
        a.path == b.path
            && a.line == b.line
            && a.rule == b.rule
            && a.title == b.title
            && a.message == b.message
    });
    Ok(Parsed {
        findings,
        incomplete,
        unfinished,
        troubled,
    })
}

/// The names the tool saw and the name of each in the project. A report can
/// only point at one of these.
fn names_seen<'a>(
    given: &'a BTreeMap<RelPath, String>,
    renamed: &'a BTreeMap<RelPath, RelPath>,
) -> BTreeMap<&'a RelPath, &'a RelPath> {
    let mut seen: BTreeMap<&RelPath, &RelPath> = given
        .keys()
        .filter(|path| !renamed.values().any(|original| original == *path))
        .map(|path| (path, path))
        .collect();
    seen.extend(renamed);
    seen
}

/// One result, and whether its place in the project is known. A result that
/// names no file has no place, and that is not a problem.
fn finding(
    result: SarifResult,
    rules: &BTreeMap<String, Rule>,
    seen: &BTreeMap<&RelPath, &RelPath>,
    options: &Options<'_>,
) -> (Finding, bool) {
    let physical = result.locations.into_iter().find_map(|l| l.physical);
    let mut within = None;
    let (place, line) = match physical {
        Some(p) => match locate(&p.artifact.uri, seen) {
            Some(path) => (Some(path), p.region.and_then(|r| r.start_line)),
            // Its line is one of the file inside, not of the archive.
            None => match archived(&p.artifact.uri, seen) {
                Some((path, name)) => {
                    within = Some(cut(&format!("{INSIDE}{name}")));
                    (Some(path), None)
                }
                None => (None, None),
            },
        },
        None => (Some(RelPath::root()), None),
    };
    let placed = place.is_some();
    let path = place.unwrap_or_else(RelPath::root);
    let line = line.filter(|_| placed);
    let rule = rules.get(&result.rule_id);
    let severity = options
        .severity
        .unwrap_or_else(|| severity(result.level.as_deref(), rule));
    let message = options
        .keep_messages
        .then(|| cut(&result.message.text))
        .filter(|m| !m.is_empty());
    let described = rule
        .map(|r| r.short_description.text.as_str())
        .filter(|t| !t.is_empty());
    let (title, message) = match message {
        Some(message) if options.title_from_message => (message, None),
        message => (cut(described.unwrap_or(&result.rule_id)), message),
    };
    // Said even for tools whose own messages are never kept.
    let message = within.or(message);
    let finding = Finding {
        module: options.module.to_owned(),
        rule: cut(&result.rule_id),
        title,
        severity,
        path,
        line,
        message,
    };
    (finding, placed)
}

/// A numeric score says more than the level, which many tools leave at
/// "warning" for everything.
fn severity(level: Option<&str>, rule: Option<&Rule>) -> Severity {
    let score = rule
        .and_then(|r| r.properties.security_severity.as_deref())
        .and_then(|s| s.parse::<f32>().ok());
    if let Some(score) = score {
        return match score {
            s if s >= 7.0 => Severity::High,
            s if s >= 4.0 => Severity::Medium,
            _ => Severity::Low,
        };
    }
    match level.or_else(|| rule.and_then(|r| r.default_configuration.level.as_deref())) {
        Some("error") => Severity::High,
        Some("note") => Severity::Low,
        Some("none") => Severity::Info,
        _ => Severity::Medium,
    }
}

/// Text from a tool: filtered for credentials, then shortened.
fn cut(text: &str) -> String {
    redact(text).chars().take(TEXT_CHARS).collect()
}

/// The file of the project that a report means, only when there is no doubt. A
/// path written in a report is never opened: it is looked up among the names the
/// tool was given.
fn locate(uri: &str, seen: &BTreeMap<&RelPath, &RelPath>) -> Option<RelPath> {
    let readings = match uri.strip_prefix("file://") {
        Some(encoded) => vec![percent_decode(encoded)],
        // Some tools encode relative paths and some write them as they are.
        None => vec![uri.as_bytes().to_vec(), percent_decode(uri)],
    };
    // An absolute path outside `/work` names a file of the tool's own image,
    // however much it looks like one of the project.
    let absolute = uri.starts_with("file:") || uri.starts_with('/');
    if absolute && !readings.iter().any(|path| path.starts_with(b"/work/")) {
        return None;
    }
    let as_written = |path: &[u8]| RelPath::from_bytes(path.strip_prefix(b"./").unwrap_or(path));
    let mut found = readings
        .iter()
        .flat_map(|path| {
            let relative = (!absolute).then(|| as_written(path));
            [Some(inside(path)), relative]
        })
        .flatten()
        .filter_map(|meant| seen.get(&meant).copied());
    let first = found.next()?;
    found.all(|other| other == first).then(|| first.clone())
}

/// What says, in the message of a result, which file of an archive it is in.
const INSIDE: &str = "Inside the archive: ";

/// A file inside an archive is written as `archive!name`: the archive is the
/// file of the project.
fn archived(uri: &str, seen: &BTreeMap<&RelPath, &RelPath>) -> Option<(RelPath, String)> {
    uri.match_indices('!').find_map(|(at, _)| {
        let (archive, name) = uri.split_at_checked(at)?;
        Some((locate(archive, seen)?, name.get(1..)?.to_owned()))
    })
}

/// Tools are given `/work`, and some write it without the leading slash.
fn inside(path: &[u8]) -> RelPath {
    let path = path.strip_prefix(b"/").unwrap_or(path);
    let path = path.strip_prefix(b"work/").unwrap_or(path);
    let path = path.strip_prefix(b"./").unwrap_or(path);
    RelPath::from_bytes(path)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let mut rest = bytes.clone();
            let code = rest.next().zip(rest.next()).and_then(|(high, low)| {
                let high = char::from(high).to_digit(16)?;
                let low = char::from(low).to_digit(16)?;
                u8::try_from(high * 16 + low).ok()
            });
            if let Some(code) = code {
                out.push(code);
                bytes = rest;
                continue;
            }
        }
        out.push(byte);
    }
    out
}

/// Where a result of a module that reads facts is.
#[derive(Debug)]
pub(crate) struct Place {
    pub rule: String,
    pub message: String,
    pub path: RelPath,
    pub line: u32,
    pub end_line: u32,
}

/// The report of a module that reads facts.
#[derive(Debug, Default)]
pub(crate) struct Places {
    pub places: Vec<Place>,
    /// Files the tool says it could not read whole.
    pub troubled: BTreeSet<RelPath>,
    pub incomplete: Vec<String>,
    /// The tool did not finish, and does not say which files that leaves.
    pub unfinished: bool,
}

/// Most facts taken from one report.
const MAX_PLACES: usize = 200_000;

pub(crate) fn places(
    report: &[u8],
    given: &BTreeMap<RelPath, String>,
    renamed: &BTreeMap<RelPath, RelPath>,
) -> Result<Places, ReportError> {
    let report: Report = serde_json::from_slice(report).map_err(|e| ReportError::Syntax {
        line: e.line(),
        column: e.column(),
    })?;
    if report.runs.is_empty() {
        return Err(ReportError::NoRun);
    }
    let seen = names_seen(given, renamed);
    let mut out = Places::default();
    let mut usable = 0_usize;
    for run in report.runs {
        let Ok(run) = serde_json::from_str::<SarifRun<'_>>(run.get()) else {
            out.unfinished = true;
            continue;
        };
        let Some(results) = run.results else {
            out.unfinished = true;
            continue;
        };
        usable += 1;
        for invocation in &run.invocations {
            if invocation.execution_successful == Some(false) {
                out.unfinished = true;
            }
            for note in invocation.execution.iter().chain(&invocation.configuration) {
                match troubled_file(&note.message.text, &seen) {
                    Some(path) => {
                        out.troubled.insert(path);
                    }
                    None if note.level.as_deref() == Some("error") => out.unfinished = true,
                    None => {}
                }
            }
        }
        for result in results {
            if out.places.len() >= MAX_PLACES {
                out.unfinished = true;
                out.incomplete
                    .push(format!("only the first {MAX_PLACES} facts were kept"));
                break;
            }
            let Ok(result) = serde_json::from_str::<SarifResult>(result.get()) else {
                out.unfinished = true;
                continue;
            };
            let Some(physical) = result.locations.into_iter().find_map(|l| l.physical) else {
                continue;
            };
            let region = physical.region;
            let line = region.as_ref().and_then(|r| r.start_line);
            let (Some(path), Some(line)) = (locate(&physical.artifact.uri, &seen), line) else {
                continue;
            };
            out.places.push(Place {
                rule: result.rule_id,
                message: result.message.text,
                path,
                line,
                end_line: region.and_then(|r| r.end_line).unwrap_or(line).max(line),
            });
        }
    }
    if usable == 0 {
        return Err(ReportError::NoResults);
    }
    if out.unfinished && out.incomplete.is_empty() {
        out.incomplete
            .push("the tool did not finish reading".to_owned());
    }
    Ok(out)
}

/// The file a complaint of the tool is about, when it names one that was given.
fn troubled_file(message: &str, seen: &BTreeMap<&RelPath, &RelPath>) -> Option<RelPath> {
    let start = message.find("/work/")?;
    let named = message.get(start..)?.split('\n').next()?;
    // A name can hold a ':' of its own: the longest one that was given wins.
    named
        .char_indices()
        .filter(|(_, c)| *c == ':')
        .map(|(at, _)| at)
        .chain([named.len()])
        .rev()
        .find_map(|end| locate(named.get(..end)?, seen))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn read(
        report: &[u8],
        keep_messages: bool,
        renamed: &[(&str, &str)],
    ) -> Result<Parsed, ReportError> {
        let renamed: BTreeMap<RelPath, RelPath> = renamed
            .iter()
            .map(|(a, b)| (RelPath::from_bytes(*a), RelPath::from_bytes(*b)))
            .collect();
        let given = [
            "a b/k",
            "work/a",
            "b",
            "x.renamed",
            "x",
            "p%20q",
            "p q",
            "etc/passwd",
            "srv/x",
            "work/c",
            "c",
        ]
        .iter()
        .map(|p| (RelPath::from_bytes(*p), String::new()))
        .collect();
        parse(
            report,
            &Options {
                module: "m",
                severity: None,
                keep_messages,
                title_from_message: false,
                omits_empty_results: false,
                given: &given,
                renamed: &renamed,
            },
        )
    }

    fn one_run(body: &str) -> Vec<u8> {
        format!(r#"{{"runs":[{{"tool":{{"driver":{{"name":"t"}}}},{body}}}]}}"#).into_bytes()
    }

    #[test]
    fn a_file_inside_an_archive_is_said_to_be_in_the_archive() {
        let report = one_run(
            r#""results":[{"ruleId":"r","message":{"text":"not kept"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"/work/b!deep/.env"},"region":{"startLine":3}}}]}]"#,
        );
        let found = read(&report, false, &[]).unwrap().findings;
        let finding = found.first().unwrap();
        assert_eq!(finding.path.display(), "b");
        assert_eq!(finding.line, None);
        assert_eq!(
            finding.message.as_deref(),
            Some("Inside the archive: deep/.env")
        );
    }

    #[test]
    fn keeps_the_place_and_never_the_snippet() {
        let report = br#"{"runs":[{"tool":{"driver":{"rules":[{"id":"r","shortDescription":{"text":"A key"}}]}},
            "results":[{"ruleId":"r","level":"error","message":{"text":"found SECRET"},
            "locations":[{"physicalLocation":{"artifactLocation":{"uri":"file:///work/a%20b/k.renamed"},
            "region":{"startLine":3,"snippet":{"text":"SECRET"}}}}]}]}]}"#;
        let parsed = read(report, false, &[("a b/k.renamed", "a b/k")]).unwrap();
        assert!(parsed.incomplete.is_empty());
        let finding = parsed.findings.first().unwrap();
        assert_eq!(
            (finding.title.as_str(), finding.severity),
            ("A key", Severity::High)
        );
        assert_eq!(
            (finding.path.escaped().as_str(), finding.line),
            ("a b/k", Some(3))
        );
        assert!(
            !serde_json::to_string(&parsed.findings)
                .unwrap()
                .contains("SECRET")
        );
    }

    #[test]
    fn a_part_that_cannot_be_read_does_not_take_the_others_with_it() {
        let good = r#"{"tool":{"driver":{}},"results":[{"ruleId":"r","message":{"text":"x"}}]}"#;
        for broken in [
            r#"{"tool":{"driver":{}},"results":7}"#,
            r#"{"tool":{"driver":{}},"results":[{"ruleId":["not a name"]}]}"#,
            "5",
        ] {
            for report in [
                format!(r#"{{"runs":[{good},{broken}]}}"#),
                format!(r#"{{"runs":[{broken},{good}]}}"#),
            ] {
                let parsed = read(report.as_bytes(), false, &[]).unwrap();
                assert_eq!(parsed.findings.len(), 1, "{report}");
                assert!(parsed.unfinished, "{report}");
                assert!(!parsed.incomplete.is_empty(), "{report}");
            }
        }
        // With nothing readable beside it, it is no report.
        let alone = br#"{"runs":[{"tool":{"driver":{}},"results":7}]}"#;
        assert!(read(alone, false, &[]).is_err());
        // One result among good ones.
        let mixed = one_run(
            r#""results":[{"ruleId":"a","message":{"text":"x"}},{"ruleId":7},{"ruleId":"b","message":{"text":"x"}}]"#,
        );
        let parsed = read(&mixed, false, &[]).unwrap();
        assert_eq!(parsed.findings.len(), 2);
        assert!(parsed.unfinished);
    }

    /// SARIF 2.1.0, 3.20.22: an error here means the run failed. Errors met
    /// while reading single files leave coverage partial, and no more.
    #[test]
    fn an_error_in_the_settings_of_the_tool_means_it_did_not_finish() {
        let with = |list: &str| {
            one_run(&format!(
                r#""results":[],"invocations":[{{"executionSuccessful":true,"{list}":[{{"level":"error"}}]}}]"#
            ))
        };
        let settings = read(&with("toolConfigurationNotifications"), false, &[]).unwrap();
        assert!(settings.unfinished);
        assert!(!settings.incomplete.is_empty());
        let reading = read(&with("toolExecutionNotifications"), false, &[]).unwrap();
        assert!(!reading.unfinished);
        assert!(!reading.incomplete.is_empty());
    }

    #[test]
    fn severity_and_paths_of_different_tools() {
        let report = br#"{"runs":[{"tool":{"driver":{"rules":[
            {"id":"score","properties":{"security-severity":"9.8"}},
            {"id":"default","defaultConfiguration":{"level":"note"}}]}},
            "results":[
            {"ruleId":"score","level":"warning","message":{"text":"one"},
             "locations":[{"physicalLocation":{"artifactLocation":{"uri":"work/work/a"}}}]},
            {"ruleId":"score","level":"warning","message":{"text":"two"},
             "locations":[{"physicalLocation":{"artifactLocation":{"uri":"work/work/a"}}}]},
            {"ruleId":"default","locations":[{"physicalLocation":{"artifactLocation":{"uri":"/work/b"}}}]}]}]}"#;
        let parsed = read(report, true, &[]).unwrap();
        let seen: Vec<_> = parsed
            .findings
            .iter()
            .map(|f| (f.severity, f.path.escaped()))
            .collect();
        let high = (Severity::High, "work/a".to_owned());
        assert_eq!(seen, [high.clone(), high, (Severity::Low, "b".to_owned())]);
    }

    #[test]
    fn only_a_run_that_lists_no_results_is_clean() {
        let clean = read(&one_run(r#""results":[]"#), false, &[]).unwrap();
        assert!(clean.findings.is_empty() && clean.incomplete.is_empty());
        for bad in [
            &b""[..],
            b"{}",
            b"[]",
            b"no leaks found",
            b"{\"runs\":",
            br#"{"runs":{}}"#,
        ] {
            assert!(matches!(
                read(bad, false, &[]),
                Err(ReportError::Syntax { .. })
            ));
        }
        assert_eq!(
            read(br#"{"runs":[]}"#, false, &[]).unwrap_err(),
            ReportError::NoRun
        );
        for body in [r#""results":null"#, r#""columnKind":"x""#] {
            assert_eq!(
                read(&one_run(body), false, &[]).unwrap_err(),
                ReportError::NoResults
            );
        }
    }

    #[test]
    fn a_missing_list_is_accepted_only_from_a_tool_known_to_do_that() {
        let renamed = BTreeMap::new();
        let given = BTreeMap::new();
        let read = |body: &str, omits| {
            let options = Options {
                module: "m",
                severity: None,
                keep_messages: false,
                title_from_message: false,
                omits_empty_results: omits,
                given: &given,
                renamed: &renamed,
            };
            parse(&one_run(body), &options).map(|p| p.findings.len())
        };
        let succeeded = r#""invocations":[{"executionSuccessful":true}]"#;
        assert_eq!(read(succeeded, true), Ok(0));
        assert_eq!(read(succeeded, false), Err(ReportError::NoResults));
        for unsure in [
            r#""invocations":[]"#,
            r#""invocations":[{}]"#,
            r#""invocations":[{"executionSuccessful":false}]"#,
        ] {
            assert_eq!(read(unsure, true), Err(ReportError::NoResults), "{unsure}");
        }
    }

    #[test]
    fn a_tool_that_admits_gaps_is_not_complete() {
        for body in [
            r#""results":[],"invocations":[{"executionSuccessful":false}]"#,
            r#""results":[],"invocations":[{"executionSuccessful":true,"toolExecutionNotifications":[{"level":"error"}]}]"#,
        ] {
            assert_eq!(
                read(&one_run(body), false, &[]).unwrap().incomplete.len(),
                1,
                "{body}"
            );
        }
        let warned = r#""results":[],"invocations":[{"executionSuccessful":true,"toolExecutionNotifications":[{"level":"warning"}]}]"#;
        assert!(
            read(&one_run(warned), false, &[])
                .unwrap()
                .incomplete
                .is_empty()
        );
        // One failed run among several marks the whole report.
        let two = br#"{"runs":[{"tool":{"driver":{}},"results":[]},
            {"tool":{"driver":{}},"results":[],"invocations":[{"executionSuccessful":false}]}]}"#;
        assert!(!read(two, false, &[]).unwrap().incomplete.is_empty());
    }

    #[test]
    fn a_part_without_results_does_not_take_the_valid_part_with_it() {
        let run = r#"{"tool":{"driver":{}},"results":[{"ruleId":"r"}]}"#;
        let empty = r#"{"tool":{"driver":{}}}"#;
        let both = format!(r#"{{"runs":[{run},{empty}]}}"#);
        let parsed = read(both.as_bytes(), false, &[]).unwrap();
        assert_eq!(parsed.findings.len(), 1);
        assert!(parsed.unfinished);
        assert_eq!(parsed.incomplete.len(), 1);
        let none = format!(r#"{{"runs":[{empty},{empty}]}}"#);
        assert!(read(none.as_bytes(), false, &[]).is_err());
    }

    #[test]
    fn a_result_is_placed_only_when_there_is_no_doubt() {
        let at = |uri: &str, renamed: &[(&str, &str)]| {
            let report = one_run(&format!(
                r#""results":[{{"ruleId":"r","locations":[{{"physicalLocation":{{"artifactLocation":{{"uri":"{uri}"}},"region":{{"startLine":2}}}}}}]}}]"#
            ));
            let parsed = read(&report, false, renamed).unwrap();
            let finding = parsed.findings.first().unwrap();
            (
                finding.path.escaped(),
                finding.line,
                parsed.incomplete.len(),
            )
        };
        let placed = |path: &str| (path.to_owned(), Some(2), 0);
        let unplaced = (String::new(), None, 1);
        // A legitimate name that ends like a renamed copy keeps its own place.
        assert_eq!(at("x.renamed", &[]), placed("x.renamed"));
        // Renamed away from a taken name: each comes back to where it was.
        let renamed = [("x.renamed1", "x")];
        assert_eq!(at("x.renamed1", &renamed), placed("x"));
        assert_eq!(at("x.renamed", &renamed), placed("x.renamed"));
        // The tool never saw the name of a file that was renamed.
        assert_eq!(at("x", &renamed), unplaced);
        assert_eq!(at("/work/a%20b/k", &[]), placed("a b/k"));
        for copy in ["/work/b", "file:///work/b", "work/b", "b"] {
            assert_eq!(at(copy, &[]), placed("b"), "{copy}");
        }
        // Two files could be meant.
        assert_eq!(at("p%20q", &[]), unplaced);
        assert_eq!(at("work/c", &[]), unplaced);
        assert_eq!(at("/work/c", &[]), placed("c"));
        assert_eq!(at("work/a", &[]), placed("work/a"));
        for elsewhere in [
            "../../etc/passwd",
            "/etc/passwd",
            "file:///srv/x",
            "file:///etc/passwd",
            "file://work/b",
            "file:b",
            "missing",
        ] {
            assert_eq!(at(elsewhere, &[]), unplaced, "{elsewhere}");
        }
    }

    #[test]
    fn a_warning_that_names_a_file_is_kept_apart_from_an_error() {
        let report = br#"{"runs":[{"tool":{"driver":{}},"invocations":[{"executionSuccessful":true,
            "toolExecutionNotifications":[{"level":"warning","message":{"text":"at /work/x:1:\n busy"}},
            {"level":"warning","message":{"text":"nothing named"}}]}],"results":[]}]}"#;
        let parsed = read(report, false, &[]).unwrap();
        assert_eq!(
            parsed.troubled.into_iter().collect::<Vec<_>>(),
            [RelPath::from_bytes("x")]
        );
        // The rest of the files were examined.
        assert!(parsed.incomplete.is_empty() && !parsed.unfinished);
    }

    #[test]
    fn errors_never_quote_the_report() {
        let error = read(br#"{"runs":"hunter22-secret"}"#, false, &[]).unwrap_err();
        assert!(!error.to_string().contains("hunter22"), "{error}");
    }

    proptest! {
        #[test]
        fn never_panics(report in any::<Vec<u8>>(), uri in any::<String>()) {
            let _ = read(&report, true, &[]);
            let _ = locate(&uri, &BTreeMap::new());
            let _ = locate(&format!("file://{uri}"), &BTreeMap::new());
        }
    }
}
