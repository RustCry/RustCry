//! Made-up applications with flaws planted in them, and the same applications
//! repaired. It counts what is caught, what gets past and what is raised for
//! nothing, and fails when any of that changes. Some flaws are planted that no
//! current module can see: they are expected to get past, so that the numbers
//! do not flatter the engine.
//!
//! The applications were written knowing the rules. The numbers say that the
//! engine still does what it did, not how it fares on real projects.
//!
//! The whole run needs Podman; the first one downloads the four modules. The
//! small tests of the judging itself need nothing.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers

use rustcry_core::{
    finding::{Finding, RunStatus, Severity},
    map::State,
    path::RelPath,
};
use rustcry_engine::{Engine, Listed, ModuleInfo, Report, Verdict};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Instant,
};
use tempfile::TempDir;

/// Results on a repaired application that are known and accepted, as
/// `app: module rule file:line`. None today.
const KNOWN_ALARMS: &[&str] = &[];

/// Results on a vulnerable application that are not one of its planted flaws
/// and were looked at: legitimate second detections.
const ACCEPTED_EXTRA: &[&str] = &[];

const MODULES: [&str; 4] = ["gitleaks", "noir", "opengrep", "osv"];

/// What has to report a flaw for it to count as caught.
#[derive(Clone, Copy)]
enum Expect {
    /// This module, with this rule, on the line of the flaw.
    Rule(&'static str, &'static str),
    /// The dependency module, naming this package.
    Package(&'static str),
    /// No current module can see it.
    Unseen,
}

impl Expect {
    fn module(self) -> Option<&'static str> {
        match self {
            Self::Rule(module, _) => Some(module),
            Self::Package(_) => Some("osv"),
            Self::Unseen => None,
        }
    }
}

/// A flaw: where it is, the text of its line (or the package it is in), and
/// what is expected to report it.
struct Flaw {
    name: &'static str,
    file: &'static str,
    at: &'static str,
    expect: Expect,
}

struct App {
    name: &'static str,
    vulnerable: Vec<(&'static str, String)>,
    repaired: Vec<(&'static str, String)>,
    flaws: Vec<Flaw>,
    /// Addresses the application answers, repaired or not.
    routes: &'static [&'static str],
}

fn flaw(name: &'static str, file: &'static str, at: &'static str, expect: Expect) -> Flaw {
    Flaw {
        name,
        file,
        at,
        expect,
    }
}

fn unseen(name: &'static str, file: &'static str, at: &'static str) -> Flaw {
    flaw(name, file, at, Expect::Unseen)
}

fn secret() -> Expect {
    Expect::Rule("gitleaks", "github-pat")
}

fn pattern(rule: &'static str) -> Expect {
    Expect::Rule("opengrep", rule)
}

/// Built at run time, so that no file of the repository looks like a secret.
fn token(seed: char) -> String {
    let middle: String = "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA".chars().collect();
    format!("ghp_{middle}{seed}")
}

fn apps() -> Vec<App> {
    vec![
        first_app(),
        second_app(),
        third_app(),
        fourth_app(),
        no_code(),
    ]
}

fn first_app() -> App {
    let code = |key: &str, body: &str| {
        format!(
            "import json, os, subprocess, sqlite3\nimport requests\nfrom flask import Flask, request\n\
             app = Flask(__name__)\nAPI_KEY = {key}\n\n{body}"
        )
    };
    let bad = "@app.route('/calc')\ndef calc():\n    return str(eval(request.args['q']))\n\n\
               @app.route('/ping')\ndef ping():\n    os.system('ping -c1 ' + request.args['host'])\n\n\
               @app.route('/find')\ndef find():\n    db = sqlite3.connect('x.db')\n    \
               db.execute(\"select * from t where n = '\" + request.args['n'] + \"'\")\n\n\
               @app.route('/fetch')\ndef fetch():\n    requests.get('https://example.com', verify=False)\n\n\
               @app.route('/order/<id>')\ndef order(id):\n    return ORDERS[id]  # any order, of anyone\n\n\
               @app.route('/search')\ndef search():\n    query = 'select * from t where n = ' + request.args['n']\n    \
               sqlite3.connect('x.db').execute(query)\n";
    let good = "@app.route('/calc')\ndef calc():\n    return str(json.loads(request.args['q']))\n\n\
                @app.route('/ping')\ndef ping():\n    subprocess.run(['ping', '-c1', request.args['host']])\n\n\
                @app.route('/find')\ndef find():\n    db = sqlite3.connect('x.db')\n    \
                db.execute('select * from t where n = ?', (request.args['n'],))\n\n\
                @app.route('/fetch')\ndef fetch():\n    requests.get('https://example.com')\n";
    App {
        name: "web service A",
        routes: &["/calc", "/ping", "/find"],
        vulnerable: vec![
            ("app.py", code(&format!("'{}'", token('1')), bad)),
            ("requirements.txt", "requests==2.19.0\n".into()),
        ],
        repaired: vec![
            ("app.py", code("os.environ['API_KEY']", good)),
            ("requirements.txt", "six==1.17.0\n".into()),
        ],
        flaws: vec![
            flaw("key in code", "app.py", "API_KEY =", secret()),
            flaw(
                "old library",
                "requirements.txt",
                "requests",
                Expect::Package("requests"),
            ),
            flaw(
                "text run as code",
                "app.py",
                "eval(",
                pattern("python-code-built-from-data"),
            ),
            flaw(
                "shell command",
                "app.py",
                "os.system",
                pattern("python-shell-command"),
            ),
            flaw(
                "query joined",
                "app.py",
                "db.execute(",
                pattern("python-sql-built-by-hand"),
            ),
            flaw(
                "certificate off",
                "app.py",
                "verify=False",
                pattern("python-certificate-not-checked"),
            ),
            unseen("anyone's order", "app.py", "return ORDERS"),
            unseen("query joined earlier", "app.py", "query = "),
        ],
    }
}

fn lock(name: &str, version: &str) -> String {
    format!(
        "{{\"name\":\"x\",\"lockfileVersion\":3,\"packages\":{{\"\":{{\"name\":\"x\",\"dependencies\":{{\"{name}\":\"{version}\"}}}},\
         \"node_modules/{name}\":{{\"version\":\"{version}\"}}}}}}\n"
    )
}

fn second_app() -> App {
    let bad = "const express = require('express');\nconst { exec } = require('child_process');\n\
               const app = express();\n\
               app.get('/calc', (req, res) => res.send(String(eval(req.query.q))));\n\
               app.get('/ping', (req, res) => exec(`ping -c1 ${req.query.host}`));\n\
               app.get('/find', (req, res) => db.query(\"select * from t where n = '\" + req.query.n));\n\
               const agent = new https.Agent({rejectUnauthorized: false});\n\
               app.get('/hello', (req, res) => res.send('<h1>' + req.query.name));\n";
    let good = "const express = require('express');\nconst { execFile } = require('child_process');\n\
                const app = express();\n\
                app.get('/calc', (req, res) => res.json(JSON.parse(req.query.q)));\n\
                app.get('/ping', (req, res) => execFile('ping', ['-c1', req.query.host]));\n\
                app.get('/find', (req, res) => db.query('select * from t where n = ?', [req.query.n]));\n\
                const agent = new https.Agent({});\n\
                app.get('/hello', (req, res) => res.render('hello', {name: req.query.name}));\n";
    App {
        name: "web service B",
        routes: &["/calc", "/ping", "/find", "/hello"],
        vulnerable: vec![
            ("server.js", bad.into()),
            (".env", format!("GITHUB_TOKEN={}\n", token('2'))),
            ("package-lock.json", lock("lodash", "4.17.4")),
        ],
        repaired: vec![
            ("server.js", good.into()),
            (".env", "GITHUB_TOKEN=\n".into()),
            ("package-lock.json", lock("left-pad", "1.3.0")),
        ],
        flaws: vec![
            flaw("key in settings", ".env", "GITHUB_TOKEN", secret()),
            flaw(
                "old library",
                "package-lock.json",
                "lodash",
                Expect::Package("lodash"),
            ),
            flaw(
                "text run as code",
                "server.js",
                "eval(",
                pattern("javascript-code-built-from-data"),
            ),
            flaw(
                "shell command",
                "server.js",
                "exec(`",
                pattern("javascript-shell-command"),
            ),
            flaw(
                "query joined",
                "server.js",
                "db.query(",
                pattern("javascript-sql-built-by-hand"),
            ),
            flaw(
                "certificate off",
                "server.js",
                "rejectUnauthorized",
                pattern("javascript-certificate-not-checked"),
            ),
            unseen("page built from input", "server.js", "<h1>"),
        ],
    }
}

fn third_app() -> App {
    let composer = |name: &str, version: &str| {
        format!(
            "{{\"packages\":[{{\"name\":\"{name}\",\"version\":\"{version}\"}}],\"packages-dev\":[]}}\n"
        )
    };
    App {
        name: "web pages C",
        routes: &[],
        vulnerable: vec![
            (
                "index.php",
                "<?php\n$x = eval($_GET['q']);\nsystem('ping -c1 ' . $_GET['host']);\n\
                 $db->query(\"select * from t where n = '\" . $_GET['n']);\ninclude($_GET['page']);\n"
                    .into(),
            ),
            ("composer.lock", composer("guzzlehttp/guzzle", "6.2.0")),
        ],
        repaired: vec![
            (
                "index.php",
                "<?php\n$x = json_decode($_GET['q']);\nproc_open(['ping', '-c1', $_GET['host']], [], $pipes);\n\
                 $db->prepare('select * from t where n = ?')->execute([$_GET['n']]);\ninclude 'home.php';\n"
                    .into(),
            ),
            ("composer.lock", composer("psr/log", "3.0.2")),
        ],
        flaws: vec![
            flaw("old library", "composer.lock", "guzzlehttp/guzzle", Expect::Package("guzzlehttp/guzzle")),
            flaw("text run as code", "index.php", "eval(", pattern("php-code-built-from-data")),
            flaw("shell command", "index.php", "system(", pattern("php-shell-command")),
            flaw("query joined", "index.php", "->query(", pattern("php-sql-built-by-hand")),
            unseen("file chosen by input", "index.php", "include("),
        ],
    }
}

fn fourth_app() -> App {
    let module =
        |dependency: &str| format!("module example.com/x\n\ngo 1.22\n\nrequire {dependency}\n");
    App {
        name: "service D",
        routes: &["/ping"],
        vulnerable: vec![
            (
                "main.go",
                format!(
                    "package main\n\nimport (\n\t\"crypto/tls\"\n\t\"net/http\"\n\t\"os/exec\"\n)\n\n\
                     const key = \"{}\"\n\n\
                     func ping(w http.ResponseWriter, r *http.Request) {{\n\
                     \texec.Command(\"sh\", \"-c\", \"ping -c1 \"+r.URL.Query().Get(\"host\")).Run()\n}}\n\n\
                     func main() {{\n\t_ = &tls.Config{{InsecureSkipVerify: true}}\n\
                     \thttp.HandleFunc(\"/ping\", ping)\n}}\n",
                    token('4')
                ),
            ),
            ("go.mod", module("golang.org/x/text v0.3.0")),
        ],
        repaired: vec![
            (
                "main.go",
                "package main\n\nimport (\n\t\"net/http\"\n\t\"os\"\n\t\"os/exec\"\n)\n\n\
                 var key = os.Getenv(\"KEY\")\n\n\
                 func ping(w http.ResponseWriter, r *http.Request) {\n\
                 \texec.Command(\"ping\", \"-c1\", r.URL.Query().Get(\"host\")).Run()\n}\n\n\
                 func main() {\n\thttp.HandleFunc(\"/ping\", ping)\n}\n"
                    .into(),
            ),
            ("go.mod", module("github.com/google/uuid v1.6.0")),
        ],
        flaws: vec![
            flaw("key in code", "main.go", "const key", secret()),
            flaw(
                "old library",
                "go.mod",
                "golang.org/x/text",
                Expect::Package("golang.org/x/text"),
            ),
            flaw(
                "certificate off",
                "main.go",
                "InsecureSkipVerify",
                pattern("go-certificate-not-checked"),
            ),
            unseen("shell command", "main.go", "exec.Command"),
        ],
    }
}

fn no_code() -> App {
    App {
        name: "folder without code",
        routes: &[],
        vulnerable: vec![("notes/deploy.yaml", format!("token: \"{}\"\n", token('5')))],
        repaired: vec![("notes/deploy.yaml", "token: from the vault\n".into())],
        flaws: vec![flaw(
            "key in a file",
            "notes/deploy.yaml",
            "token:",
            secret(),
        )],
    }
}

/// Files with one flaw for each module, present in both versions of an
/// application. A run that says nothing about them did not really look.
fn canaries(app: &App) -> (Vec<(&'static str, String)>, Vec<Flaw>) {
    let mut files = vec![("canary/settings.env", format!("TOKEN={}\n", token('9')))];
    let mut flaws = vec![flaw(
        "canary key",
        "canary/settings.env",
        "TOKEN=",
        secret(),
    )];
    if app.name != "folder without code" {
        files.push(("canary/requirements.txt", "urllib3==1.24.1\n".into()));
        // The route is there for the module that lists addresses: without it,
        // one that says nothing would pass where there is no other route.
        files.push((
            "canary/probe.py",
            "from flask import Flask\n\napp = Flask(__name__)\n\n\
             @app.route('/canary-probe')\ndef probe():\n    return 'ok'\n\n\
             value = eval(input())\n"
                .into(),
        ));
        flaws.push(flaw(
            "canary library",
            "canary/requirements.txt",
            "urllib3",
            Expect::Package("urllib3"),
        ));
        flaws.push(flaw(
            "canary code",
            "canary/probe.py",
            "eval(",
            pattern("python-code-built-from-data"),
        ));
    }
    (files, flaws)
}

fn write(root: &Path, files: &[(&str, String)]) {
    for (path, content) in files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
}

fn line_of(files: &[(&str, String)], flaw: &Flaw) -> u32 {
    let content = files
        .iter()
        .find(|(path, _)| *path == flaw.file)
        .map(|(_, c)| c.as_str());
    let at = content.and_then(|c| c.lines().position(|l| l.contains(flaw.at)));
    let at = at.unwrap_or_else(|| panic!("{}: `{}` is not in {}", flaw.name, flaw.at, flaw.file));
    u32::try_from(at).unwrap() + 1
}

/// The package a dependency result is about: it quotes `name@version`.
fn package(finding: &Finding) -> Option<&str> {
    let quoted = finding.message.as_deref()?.split('\'').nth(1)?;
    Some(quoted.rsplit_once('@')?.0)
}

/// Whether this result is the detection that was expected: the same module and
/// rule or package, not merely something on the same line.
fn about(finding: &Finding, flaw: &Flaw, files: &[(&str, String)]) -> bool {
    if finding.path.escaped() != flaw.file {
        return false;
    }
    match flaw.expect {
        Expect::Rule(module, rule) => {
            finding.module == module
                && finding.rule == rule
                && finding.line == Some(line_of(files, flaw))
        }
        Expect::Package(name) => finding.module == "osv" && package(finding) == Some(name),
        // Anything at all on that line shows that it is seen after all.
        Expect::Unseen => finding.line == Some(line_of(files, flaw)),
    }
}

/// Results that claim a flaw. A list of addresses claims none.
fn claims(report: &Report) -> impl Iterator<Item = &Listed> {
    report
        .findings
        .iter()
        .filter(|f| f.finding.module != "noir" && !f.stale)
}

fn place(app: &str, finding: &Finding) -> String {
    let line = finding.line.map_or_else(String::new, |l| format!(":{l}"));
    format!(
        "{app}: {} {} {}{line}",
        finding.module,
        finding.rule,
        finding.path.escaped()
    )
}

/// What a list of accepted entries does not explain, in either direction.
fn against(what: &str, seen: &BTreeSet<String>, accepted: &[&str]) -> Vec<String> {
    let accepted: BTreeSet<String> = accepted.iter().map(|a| (*a).to_owned()).collect();
    let new = seen
        .difference(&accepted)
        .map(|s| format!("new {what}: {s}"));
    let gone = accepted
        .difference(seen)
        .map(|s| format!("listed {what} no longer seen, remove it: {s}"));
    new.chain(gone).collect()
}

/// What a finding says, without its names: each memory has its own key, so the
/// same result has another name in another one. Its cause is told by the place
/// in the list of the first result that shares it.
fn told(report: &Report, item: &Listed) -> String {
    let cause = report.findings.iter().position(|f| f.cause == item.cause);
    format!("{cause:?} {:?} {} {:?}", item.finding, item.stale, item.why)
}

/// Everything in a report that two equal readings must share. The folder and
/// the counts of what changed differ by nature.
fn snapshot(report: &Report) -> String {
    let findings: Vec<String> = report.findings.iter().map(|f| told(report, f)).collect();
    let ran: Vec<String> = report
        .ran
        .iter()
        .map(|m| {
            format!(
                "{} {:?} {:?} {:?} {:?} {} {}",
                m.module, m.status, m.error, m.category, m.reasons, m.files, m.left_out
            )
        })
        .collect();
    format!(
        "{findings:#?}\n{ran:#?}\n{:#?}\n{:#?}\n{:?}\n{:?}",
        report.coverage,
        report.suppressions,
        report.not_installed,
        report.verdict()
    )
}

/// Why a run cannot be judged: a module missing, failed, cut short or with a
/// gap of its own.
fn invalid(report: &Report, scopes: &BTreeMap<String, String>) -> Vec<String> {
    let ran: Vec<&str> = report.ran.iter().map(|m| m.module.as_str()).collect();
    let mut wrong = Vec::new();
    if ran != MODULES || !report.not_installed.is_empty() {
        wrong.push(format!(
            "ran {ran:?}, not installed {:?}",
            report.not_installed
        ));
    }
    for m in &report.ran {
        let only_its_scope = m.reasons.iter().all(|r| scopes.get(&m.module) == Some(r));
        if m.status == RunStatus::Failed
            || m.category.is_some()
            || m.left_out != 0
            || !only_its_scope
        {
            wrong.push(format!(
                "{}: {:?} {:?} {:?} left out {}",
                m.module, m.status, m.error, m.reasons, m.left_out
            ));
        }
    }
    wrong
}

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("modules-data")
}

fn engine() -> Engine {
    let engine = Engine::new(data_dir(), Vec::new());
    for module in engine.modules().unwrap() {
        if !module.installed {
            engine
                .install(&module.name, || eprintln!("downloading {}", module.name))
                .unwrap();
        }
    }
    engine
}

/// The peak resident memory of this process. That of the rooms is not measured.
fn own_peak() -> String {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmHWM:").map(|v| v.trim().to_owned()))
        })
        .unwrap_or_else(|| "unavailable".into())
}

/// Counts for one capability.
#[derive(Default)]
struct Count {
    caught: u32,
    missed: u32,
    alarms: u32,
    not_evaluated: u32,
}

/// What all the applications added up to.
#[derive(Default)]
struct Tally {
    counts: BTreeMap<String, Count>,
    beyond: u32,
    extra: BTreeSet<String>,
    alarms: BTreeSet<String>,
    failures: Vec<String>,
}

struct Judge {
    engine: Engine,
    scopes: BTreeMap<String, String>,
    capability: BTreeMap<String, String>,
}

impl Judge {
    /// One check, which only counts when every module really ran.
    fn check(&self, app: &str, phase: &str, root: &Path, tally: &mut Tally) -> Report {
        let started = Instant::now();
        let report = self.engine.check(root, None).unwrap();
        println!("  {app}, {phase}: {:.1}s", started.elapsed().as_secs_f32());
        for why in invalid(&report, &self.scopes) {
            tally
                .failures
                .push(format!("{app}, {phase}: no valid run: {why}"));
        }
        report
    }

    fn count<'a>(&self, tally: &'a mut Tally, module: &str) -> &'a mut Count {
        tally
            .counts
            .entry(self.capability[module].clone())
            .or_default()
    }

    /// The planted flaws of one first reading: caught, missed or beyond reach.
    fn flaws(
        &self,
        app: &App,
        first: &Report,
        files: &[(&str, String)],
        canaries: &[Flaw],
        tally: &mut Tally,
    ) {
        let valid = invalid(first, &self.scopes).is_empty();
        for flaw in &app.flaws {
            let found = claims(first).any(|f| about(&f.finding, flaw, files));
            let Some(module) = flaw.expect.module() else {
                if found {
                    tally.failures.push(format!(
                        "{}: \"{}\" is seen after all; expect it from now on",
                        app.name, flaw.name
                    ));
                }
                tally.beyond += 1;
                continue;
            };
            if !valid {
                self.count(tally, module).not_evaluated += 1;
            } else if found {
                self.count(tally, module).caught += 1;
            } else {
                self.count(tally, module).missed += 1;
                tally
                    .failures
                    .push(format!("{}: missed \"{}\" ({module})", app.name, flaw.name));
            }
        }
        for item in claims(first) {
            let mut planted = app.flaws.iter().chain(canaries);
            if !planted.any(|f| f.expect.module().is_some() && about(&item.finding, f, files)) {
                tally.extra.insert(place(app.name, &item.finding));
            }
        }
    }

    fn app(&self, app: &App, tally: &mut Tally) {
        let (canary_files, canary_flaws) = canaries(app);
        let with_canaries = |files: &[(&'static str, String)]| {
            let mut all = files.to_vec();
            all.extend(canary_files.clone());
            all
        };
        let vulnerable = with_canaries(&app.vulnerable);
        let repaired = with_canaries(&app.repaired);
        let project = TempDir::new().unwrap();

        write(project.path(), &vulnerable);
        let first = self.check(app.name, "first", project.path(), tally);
        self.flaws(app, &first, &vulnerable, &canary_flaws, tally);

        let again = self.check(app.name, "repeat", project.path(), tally);
        if snapshot(&again) != snapshot(&first) {
            tally
                .failures
                .push(format!("{}: a repeat differs", app.name));
        }
        if again
            .ran
            .iter()
            .any(|m| m.new + m.no_longer_reported + m.to_confirm != 0)
        {
            tally
                .failures
                .push(format!("{}: a repeat reports changes", app.name));
        }

        // One file changes a little: the others must not move.
        let touched = canary_files[canary_files.len() - 1].0;
        let mut content = fs::read_to_string(project.path().join(touched)).unwrap();
        content.push_str("# touched\n");
        fs::write(project.path().join(touched), content).unwrap();
        let small = self.check(app.name, "small change", project.path(), tally);
        let elsewhere = |r: &Report| -> Vec<String> {
            r.findings
                .iter()
                .filter(|f| f.finding.path.escaped() != touched)
                .map(|f| told(r, f))
                .collect()
        };
        if elsewhere(&small) != elsewhere(&first) {
            tally.failures.push(format!(
                "{}: a change of one file moved results of others",
                app.name
            ));
        }

        write(project.path(), &repaired);
        let after = self.check(app.name, "repaired", project.path(), tally);
        // The same repaired app, never seen before: what is current must agree.
        let fresh = TempDir::new().unwrap();
        write(fresh.path(), &repaired);
        let whole = self.check(app.name, "whole", fresh.path(), tally);
        let current = |r: &Report| -> Vec<String> {
            r.findings
                .iter()
                .filter(|f| !f.stale)
                .map(|f| told(r, f))
                .collect()
        };
        if current(&after) != current(&whole) {
            tally.failures.push(format!(
                "{}: incremental differs from a whole reading",
                app.name
            ));
        }

        for (phase, report, files) in [
            ("first", &first, &vulnerable),
            ("repeat", &again, &vulnerable),
            ("repaired", &after, &repaired),
            ("whole", &whole, &repaired),
        ] {
            for canary in &canary_flaws {
                if !claims(report).any(|f| about(&f.finding, canary, files)) {
                    tally.failures.push(format!(
                        "{}, {phase}: \"{}\" not reported",
                        app.name, canary.name
                    ));
                }
            }
            let listed: BTreeSet<&str> = report
                .findings
                .iter()
                .filter(|f| f.finding.module == "noir" && !f.stale)
                .map(|f| f.finding.title.as_str())
                .collect();
            let probe: &[&str] = if app.name == "folder without code" {
                &[]
            } else {
                &["/canary-probe"]
            };
            for route in app.routes.iter().chain(probe) {
                if !listed
                    .iter()
                    .any(|t| t.split(' ').any(|word| word == *route))
                {
                    tally.failures.push(format!(
                        "{}, {phase}: route {route} is not listed, only {listed:?}",
                        app.name
                    ));
                }
            }
        }

        for item in claims(&after) {
            if !canary_flaws
                .iter()
                .any(|f| about(&item.finding, f, &repaired))
            {
                tally.alarms.insert(place(app.name, &item.finding));
                self.count(tally, &item.finding.module).alarms += 1;
            }
        }
        let pending = after.findings.iter().filter(|f| f.stale).count();
        if pending != 0 {
            tally.failures.push(format!(
                "{}: {pending} left to confirm after the repair",
                app.name
            ));
        }
        self.without_controls(app, project.path(), &canary_files, tally);
        let results = claims(&first).count();
        let causes: BTreeSet<&String> = claims(&first).map(|f| &f.cause).collect();
        println!(
            "{:<20} {results:>2} results, {} causes, {} files given",
            app.name,
            causes.len(),
            first.ran.iter().map(|m| m.files).max().unwrap_or(0),
        );
    }
}

impl Judge {
    /// The repaired application on its own, with nothing planted to be found.
    /// Reached by removing the controls, and read again from nothing: the two
    /// must agree. Finding nothing is still not being safe: coverage says how
    /// far the answer reaches.
    fn without_controls(
        &self,
        app: &App,
        project: &Path,
        controls: &[(&str, String)],
        tally: &mut Tally,
    ) {
        for (path, _) in controls {
            fs::remove_file(project.join(path)).unwrap();
        }
        fs::remove_dir(project.join("canary")).unwrap();
        let changed = self.check(app.name, "controls removed", project, tally);
        let fresh = TempDir::new().unwrap();
        write(fresh.path(), &app.repaired);
        let bare = self.check(app.name, "bare", fresh.path(), tally);

        let mut wrong = Vec::new();
        for item in claims(&bare) {
            tally.alarms.insert(place(app.name, &item.finding));
        }
        if bare.verdict() != Verdict::Quiet {
            wrong.push(format!("the verdict is {:?}", bare.verdict()));
        }
        // What is only information, such as addresses, is legitimate here.
        if let Some(item) = bare
            .findings
            .iter()
            .find(|f| f.finding.module == "noir" && f.finding.severity != Severity::Info)
        {
            wrong.push(format!("an address is raised as a problem: {}", item.id));
        }
        // Rules, addresses and known flaws of libraries never cover everything,
        // however well the tools ran.
        for capability in ["patterns", "routes", "dependencies"] {
            if bare
                .coverage
                .iter()
                .any(|c| c.capability == capability && c.state == State::Complete)
            {
                wrong.push(format!("{capability} reads as everything covered"));
            }
        }
        let all = |r: &Report| -> Vec<String> { r.findings.iter().map(|f| told(r, f)).collect() };
        if all(&changed) != all(&bare) {
            wrong.push("reached by removing files, it differs from a new reading".to_owned());
        }
        // Memory read again, by an engine that has run nothing.
        let later = Engine::new(data_dir(), Vec::new())
            .findings(fresh.path())
            .unwrap();
        if all(&later) != all(&bare)
            || format!("{:?}", later.coverage) != format!("{:?}", bare.coverage)
        {
            wrong.push("memory read again says something else".to_owned());
        }
        tally.failures.extend(
            wrong
                .into_iter()
                .map(|w| format!("{}, bare: {w}", app.name)),
        );
    }
}

#[test]
#[ignore = "needs Podman; the first run downloads the four modules"]
fn planted_flaws_are_counted_as_caught_missed_or_raised_for_nothing() {
    let engine = engine();
    let installed: Vec<ModuleInfo> = engine.modules().unwrap();
    let judge = Judge {
        scopes: installed
            .iter()
            .map(|m| (m.name.clone(), m.scope.clone()))
            .collect(),
        capability: installed
            .iter()
            .map(|m| (m.name.clone(), m.capability.clone()))
            .collect(),
        engine,
    };
    let mut tally = Tally::default();

    for app in apps() {
        judge.app(&app, &mut tally);
    }

    tally.failures.extend(against(
        "result nobody planted",
        &tally.extra,
        ACCEPTED_EXTRA,
    ));
    tally.failures.extend(against(
        "alarm on a repaired app",
        &tally.alarms,
        KNOWN_ALARMS,
    ));
    for m in &installed {
        println!(
            "module {} {} ({}), data from {:?}",
            m.name,
            m.passport.as_ref().map_or("?", |p| p.tool_version.as_str()),
            m.capability,
            m.data_date
        );
    }
    for (capability, c) in &tally.counts {
        println!(
            "{capability:<13} caught {}, missed {}, alarms {}, not evaluated {}",
            c.caught, c.missed, c.alarms, c.not_evaluated
        );
    }
    println!(
        "planted beyond the modules: {}; test process peak {}; room memory not measured",
        tally.beyond,
        own_peak()
    );
    assert!(tally.failures.is_empty(), "{:#?}", tally.failures);
}

fn reported(module: &str, rule: &str, line: Option<u32>, message: Option<&str>) -> Finding {
    Finding {
        module: module.into(),
        rule: rule.into(),
        title: rule.into(),
        severity: Severity::High,
        path: RelPath::from_bytes("a"),
        line,
        message: message.map(str::to_owned),
    }
}

#[test]
fn only_the_expected_module_and_rule_get_the_credit() {
    let files = [("a", "one\neval(x)\n".to_owned())];
    let code = flaw("code", "a", "eval(", pattern("run-text"));
    assert!(about(
        &reported("opengrep", "run-text", Some(2), None),
        &code,
        &files
    ));
    for other in [
        reported("gitleaks", "run-text", Some(2), None),
        reported("opengrep", "another-rule", Some(2), None),
        reported("opengrep", "run-text", Some(1), None),
        reported("opengrep", "run-text", None, None),
    ] {
        assert!(!about(&other, &code, &files), "{:?}", other);
    }
    let library = flaw("library", "a", "left", Expect::Package("left"));
    let named = |name| reported("osv", "X", None, Some(name));
    assert!(about(&named("Package 'left@1.0' is old"), &library, &files));
    assert!(!about(
        &named("Package 'leftover@1.0' is old"),
        &library,
        &files
    ));
}

/// Results on ordinary code that are not a flaw of it, as
/// `project: module rule file:line`. Each is a known limit of the rules.
const RAISED_ON_ORDINARY_CODE: &[&str] = &[];

/// Code that uses the words the rules look for in harmless ways, other folder
/// layouts, and folders with little or nothing in them. Written by someone who
/// knows the rules: it is wider than the planted applications, not independent
/// of them.
fn ordinary() -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    vec![
        (
            "a script",
            vec![(
                "tools/report.py",
                "import ast, re, subprocess, sqlite3\n\n\
                 LIMIT = ast.literal_eval('10')\n\
                 PATTERN = re.compile(r'exec|eval')\n\n\
                 def rows(db, name):\n    \
                 query = 'select * from report ' 'where owner = ?'\n    \
                 return db.execute(query, (name,))\n\n\
                 def train(model):\n    model.eval()\n    return model\n\n\
                 def label(name):\n    return 'Select a report for ' + name\n\n\
                 def version():\n    return subprocess.check_output(['git', '--version'])\n"
                    .to_owned(),
            )],
        ),
        (
            "a page",
            vec![
                (
                    "src/ui/forms.js",
                    "const key = /(\\w+)=(\\w+)/.exec(location.search);\n\
                     export const title = (name) => 'Select an option for ' + name;\n\
                     export const remove = (list, id) => list.delete('item-' + id);\n\
                     export const later = () => setTimeout(() => refresh(), 100);\n"
                        .to_owned(),
                ),
                (
                    "docs/setup.md",
                    "Put your token in the settings: `GITHUB_TOKEN=ghp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx`\n"
                        .to_owned(),
                ),
                (
                    "public/app.min.js",
                    "!function(e){var t={};e.exports=function(n){return t[n]||(t[n]={})}}(module);\n"
                        .to_owned(),
                ),
            ],
        ),
        (
            "services without their dependency files",
            vec![
                (
                    "cmd/worker/main.go",
                    "package main\n\nimport \"os/exec\"\n\nfunc main() {\n\texec.Command(\"date\").Run()\n}\n"
                        .to_owned(),
                ),
                (
                    "web/index.php",
                    "<?php\n$report->system('daily');\n$db->query('select 1');\ninclude __DIR__ . '/menu.php';\n"
                        .to_owned(),
                ),
            ],
        ),
        (
            "writing",
            vec![(
                "chapter one/notes to self.txt",
                "We select the best from where we are. Run eval later, and exec the plan.\n"
                    .to_owned(),
            )],
        ),
        ("nothing at all", vec![]),
    ]
}

/// Flaws spread as a repository with several programs spreads them, in folders
/// with spaces and accents. Each must be found where it is.
fn spread() -> (Vec<(&'static str, String)>, Vec<Flaw>) {
    let files = vec![
        ("packages/api/package-lock.json", lock("lodash", "4.17.4")),
        (
            "services/worker/requirements.txt",
            "urllib3==1.24.1\n".to_owned(),
        ),
        (
            "apps/área de cliente/load.py",
            "value = eval(input())\n".to_owned(),
        ),
        ("infra/.env.production", format!("TOKEN={}\n", token('7'))),
    ];
    let flaws = vec![
        flaw(
            "nested javascript library",
            "packages/api/package-lock.json",
            "lodash",
            Expect::Package("lodash"),
        ),
        flaw(
            "nested python library",
            "services/worker/requirements.txt",
            "urllib3",
            Expect::Package("urllib3"),
        ),
        flaw(
            "code under an accented folder",
            "apps/área de cliente/load.py",
            "eval(",
            pattern("python-code-built-from-data"),
        ),
        flaw(
            "key in a hidden file",
            "infra/.env.production",
            "TOKEN=",
            secret(),
        ),
    ];
    (files, flaws)
}

#[test]
#[ignore = "needs Podman; the first run downloads the four modules"]
fn ordinary_code_stays_quiet_and_other_layouts_are_seen() {
    let engine = engine();
    let mut raised = BTreeSet::new();
    let mut wrong = Vec::new();
    for (name, files) in ordinary() {
        let project = TempDir::new().unwrap();
        write(project.path(), &files);
        let report = engine.check(project.path(), None).unwrap();
        raised.extend(claims(&report).map(|f| place(name, &f.finding)));
        for m in &report.ran {
            if m.category.is_some() {
                wrong.push(format!("{name}: {} gave {:?}", m.module, m.error));
            }
        }
        println!(
            "  {name}: {} results, verdict {:?}",
            report.findings.len(),
            report.verdict()
        );
    }
    let project = TempDir::new().unwrap();
    let (files, flaws) = spread();
    write(project.path(), &files);
    let report = engine.check(project.path(), None).unwrap();
    for flaw in &flaws {
        let found = claims(&report).any(|f| {
            f.finding.path.as_bytes() == flaw.file.as_bytes()
                && match flaw.expect {
                    Expect::Package(name) => package(&f.finding) == Some(name),
                    _ => f.finding.line == Some(line_of(&files, flaw)),
                }
        });
        if !found {
            wrong.push(format!("spread out: missed \"{}\"", flaw.name));
        }
    }
    wrong.extend(against(
        "result on ordinary code",
        &raised,
        RAISED_ON_ORDINARY_CODE,
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}
