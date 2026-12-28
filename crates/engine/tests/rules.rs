//! Every rule of our own, in every language it claims, against code it must
//! catch and code it must leave alone. A rule that stops matching says nothing,
//! so only this shows it.
//!
//! Needs Podman. The first run downloads the module.

#![allow(clippy::unwrap_used)] // test helpers

use rustcry_engine::Engine;
use std::{collections::BTreeSet, fs, path::Path};
use tempfile::TempDir;

/// Rule, file extension, lines that must be caught, lines that must not.
const CASES: &[(&str, &str, &[&str], &[&str])] = &[
    (
        "python-code-built-from-data",
        "py",
        &["eval(a)", "x = str(eval(request.args['q']))"],
        &["eval(\"1+1\")"],
    ),
    (
        "javascript-code-built-from-data",
        "js",
        &["eval(a);", "res.send(String(eval(req.query.q)));"],
        &["eval(\"1+1\");"],
    ),
    (
        "javascript-code-built-from-data",
        "ts",
        &["eval(a);"],
        &["eval(\"1+1\");"],
    ),
    (
        "php-code-built-from-data",
        "php",
        &["eval($a);", "$x = eval($_GET['q']);"],
        &["eval(\"return 1;\");"],
    ),
    (
        "ruby-code-built-from-data",
        "rb",
        &["eval(a)", "x = eval(params[:q])"],
        &["eval(\"1+1\")"],
    ),
    (
        "python-shell-command",
        "py",
        &[
            "os.system(c)",
            "os.popen(c)",
            "subprocess.run(c, shell=True)",
        ],
        &["os.system(\"ls\")", "subprocess.run(['ls', c])"],
    ),
    (
        "javascript-shell-command",
        "js",
        &[
            "exec(`ping ${h}`);",
            "cp.execSync(\"ping \" + h);",
            "exec(\"ping \" + h + \" -c1\");",
        ],
        &[
            "exec(\"ls\");",
            "execFile('ping', [h]);",
            "/a+/.exec(\"x\" + s);",
        ],
    ),
    (
        "javascript-shell-command",
        "ts",
        &["exec(`ping ${h}`);"],
        &["exec(\"ls\");"],
    ),
    (
        "php-shell-command",
        "php",
        &[
            "system('ping ' . $h);",
            "shell_exec($c);",
            "exec($c);",
            "passthru($c);",
        ],
        &["system('ls');"],
    ),
    (
        "python-sql-built-by-hand",
        "py",
        &[
            "db.execute(\"x \" + a)",
            "db.execute(\"x '\" + a + \"'\")",
            "db.execute(f\"x {a}\")",
            "db.execute(\"x %s\" % a)",
            "db.execute(\"x {}\".format(a))",
        ],
        &["db.execute(\"x ?\", (a,))", "db.execute(\"a\" + \"b\")"],
    ),
    (
        "javascript-sql-built-by-hand",
        "js",
        &[
            "db.query(\"x \" + a);",
            "db.query(\"x '\" + a + \"' and \" + b);",
            "db.execute(`x ${a}`);",
        ],
        &["db.query(\"x ?\", [a]);", "db.query(\"a\" + \"b\");"],
    ),
    (
        "javascript-sql-built-by-hand",
        "ts",
        &["db.query(\"x \" + a);"],
        &["db.query(\"x ?\", [a]);"],
    ),
    (
        "php-sql-built-by-hand",
        "php",
        &[
            "$db->query(\"x \" . $a);",
            "$db->query(\"x '\" . $a . \"'\");",
            "mysqli_query($db, \"x \" . $a);",
        ],
        &["$db->query('x');", "$db->prepare('x ?');"],
    ),
    (
        "python-certificate-not-checked",
        "py",
        &["requests.get(u, verify=False)"],
        &["requests.get(u)"],
    ),
    (
        "python-signature-not-checked",
        "py",
        &["jwt.decode(t, k, verify=False)"],
        &["jwt.decode(t, k, algorithms=['HS256'])"],
    ),
    (
        "javascript-certificate-not-checked",
        "js",
        &["new https.Agent({rejectUnauthorized: false});"],
        &["new https.Agent({});"],
    ),
    (
        "javascript-certificate-not-checked",
        "ts",
        &["new https.Agent({rejectUnauthorized: false});"],
        &["new https.Agent({});"],
    ),
    (
        "go-certificate-not-checked",
        "go",
        &["var a = &tls.Config{InsecureSkipVerify: true}"],
        &["var b = &tls.Config{InsecureSkipVerify: false}"],
    ),
];

/// One file per line, so that each case is judged by itself.
fn source(extension: &str, line: &str) -> String {
    match extension {
        "php" => format!("<?php\n{line}\n"),
        "go" => format!("package p\n{line}\n"),
        _ => format!("\n{line}\n"),
    }
}

/// A rule added without a case here would be silent without anyone knowing.
#[test]
fn every_rule_has_a_case_in_every_language_it_claims() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules/opengrep/module.toml");
    let manifest = fs::read_to_string(manifest).unwrap();
    let mut claimed = BTreeSet::new();
    let mut rule = "";
    for line in manifest.lines().map(str::trim) {
        if let Some(id) = line.strip_prefix("- id: ") {
            rule = id;
        } else if let Some(list) = line.strip_prefix("languages: [") {
            for language in list.trim_end_matches(']').split(", ") {
                let extension = match language {
                    "python" => "py",
                    "javascript" => "js",
                    "typescript" => "ts",
                    "ruby" => "rb",
                    other => other,
                };
                claimed.insert((rule, extension));
            }
        }
    }
    let tried: BTreeSet<(&str, &str)> = CASES
        .iter()
        .map(|(rule, extension, ..)| (*rule, *extension))
        .collect();
    assert!(claimed.len() > 10, "{claimed:?}");
    assert_eq!(claimed, tried);
}

#[test]
#[ignore = "needs Podman; the first run downloads the module"]
fn each_rule_catches_what_it_says_and_nothing_harmless() {
    let data = Path::new(env!("CARGO_TARGET_TMPDIR")).join("modules-data");
    let engine = Engine::new(data, Vec::new());
    if !engine
        .modules()
        .unwrap()
        .iter()
        .any(|m| m.name == "opengrep" && m.installed)
    {
        engine
            .install("opengrep", || eprintln!("downloading opengrep"))
            .unwrap();
    }
    let project = TempDir::new().unwrap();
    let mut expected = BTreeSet::new();
    for (number, (rule, extension, bad, good)) in CASES.iter().enumerate() {
        for (at, line) in bad.iter().chain(good.iter()).enumerate() {
            let name = format!("c{number}_{at}.{extension}");
            fs::write(project.path().join(&name), source(extension, line)).unwrap();
            if at < bad.len() {
                expected.insert((name, (*rule).to_owned(), (*line).to_owned()));
            }
        }
    }

    let report = engine.check(project.path(), Some("opengrep")).unwrap();

    assert!(
        report.ran.iter().all(|r| r.error.is_none()),
        "{:?}",
        report.ran
    );
    let found: BTreeSet<(String, String)> = report
        .findings
        .iter()
        .map(|f| (f.finding.path.escaped(), f.finding.rule.clone()))
        .collect();
    let missed: Vec<_> = expected
        .iter()
        .filter(|(file, rule, _)| !found.contains(&(file.clone(), rule.clone())))
        .collect();
    let wrong: Vec<_> = found
        .iter()
        .filter(|(file, rule)| !expected.iter().any(|(f, r, _)| f == file && r == rule))
        .map(|(file, rule)| {
            (
                file,
                rule,
                fs::read_to_string(project.path().join(file)).unwrap(),
            )
        })
        .collect();
    assert!(
        missed.is_empty() && wrong.is_empty(),
        "missed {missed:#?}\nwrong {wrong:#?}"
    );
}
