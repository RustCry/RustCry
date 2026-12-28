//! The report: one document with what was found, how sure it is and what was
//! not looked at. It needs no AI.
//!
//! What comes from the project or from a tool is data: in the document it can
//! become neither a link, nor markup, nor a command.

use crate::{Failure, emit};
use rustcry_core::{
    envelope::ExitCode,
    text::{redact_prose, sanitize},
};
use rustcry_engine::{
    AI_MODULE, Engine, EngineError, Explain, Listed, Note, Reading, Report, Severity, State,
};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::Write as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Which of the two texts is written.
pub type Pick = fn(&'static str, &'static str) -> &'static str;

/// Most files named in a list.
const SHOWN_FILES: usize = 200;

/// Text of the project or of a tool, so that it is only read.
fn plain(text: &str) -> String {
    let text = sanitize(&redact_prose(text))
        .replace("://", "[:]//")
        .replace("www.", "www[.]");
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (at, c) in chars.iter().enumerate() {
        let word = |at: Option<usize>| {
            at.and_then(|at| chars.get(at))
                .is_some_and(|c| c.is_alphanumeric())
        };
        let special = match c {
            '\\' | '`' | '*' | '[' | ']' | '<' | '>' | '#' | '|' | '~' => true,
            // Inside a word it marks nothing.
            '_' => !(word(at.checked_sub(1)) && word(Some(at + 1))),
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(*c);
    }
    out
}

/// A name or a path, as code.
fn code(text: &str) -> String {
    let text = sanitize(text);
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    if longest == 0 {
        format!("{fence}{text}{fence}")
    } else {
        format!("{fence} {text} {fence}")
    }
}

/// The day, as year-month-day, in universal time.
fn today(seconds: u64) -> String {
    // The civil calendar from days since 1970 (Howard Hinnant's method).
    let z = seconds / 86_400 + 719_468;
    let era = z / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn grave(severity: Severity, t: Pick) -> &'static str {
    match severity {
        Severity::High => t("High", "Alta"),
        Severity::Medium => t("Medium", "Média"),
        Severity::Low => t("Low", "Baixa"),
        Severity::Info => t("Information", "Informação"),
    }
}

/// The name of the folder, without where it is on this computer.
fn name_of(path: &Path) -> String {
    path.canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "project".to_owned())
}

fn one(out: &mut String, t: Pick, number: usize, item: &Listed, explain: Option<&Explain>) {
    let finding = &item.finding;
    // Writing to a String cannot fail, here and below.
    let _ = writeln!(out, "\n### {number}. {}", plain(&finding.title));
    let place = if finding.path.as_bytes().is_empty() {
        t("the whole project", "o projeto inteiro").to_owned()
    } else {
        let line = finding.line.map(|l| format!(":{l}")).unwrap_or_default();
        code(&format!("{}{line}", finding.path.display()))
    };
    let _ = writeln!(out, "\n- {}: {place}", t("Where", "Onde"));
    let _ = writeln!(
        out,
        "- {}: {}",
        t("Severity", "Gravidade"),
        grave(finding.severity, t)
    );
    let certainty = if finding.module == AI_MODULE {
        t(
            "suspicion of an AI that read the code; not proven",
            "suspeita de uma IA que leu o código; por provar",
        )
    } else {
        t(
            "reported by a tool that read the code; not tried on the running program",
            "apontada por uma ferramenta que leu o código; não experimentada com o programa a correr",
        )
    };
    let _ = writeln!(out, "- {}: {certainty}", t("Certainty", "Certeza"));
    let _ = writeln!(
        out,
        "- {}: {} ({})",
        t("Found by", "Encontrada por"),
        code(&finding.module),
        code(&finding.rule)
    );
    let _ = writeln!(out, "- id: {}", code(&item.id));
    if let Some(said) = rustcry_engine::said(finding) {
        let sure = match said.confidence {
            "high" => t("high", "alta"),
            "medium" => t("medium", "média"),
            _ => t("low", "baixa"),
        };
        for (title, text) in [
            (
                t("What someone could do", "O que se pode fazer com isto"),
                said.impact,
            ),
            (t("How to confirm", "Como confirmar"), said.confirm),
            (t("What to change", "O que mudar"), said.change),
            (t("Certainty of the AI", "Certeza da IA"), sure),
        ] {
            let _ = writeln!(out, "\n**{title}.** {}", plain(text));
        }
    } else if let Some(message) = &finding.message {
        let _ = writeln!(out, "\n{}", plain(message));
    }
    if let Some(explain) = explain {
        for (title, text) in [
            (t("What it is", "O que é"), &explain.what),
            (t("Why it matters", "Porque importa"), &explain.why),
            (t("How to confirm", "Como confirmar"), &explain.confirm),
            (t("What to change", "O que mudar"), &explain.fix),
        ] {
            let _ = writeln!(out, "\n**{title}.** {}", plain(text));
        }
    }
    if let Some(opinion) = &item.opinion {
        let again = item.finding.module == AI_MODULE;
        let word = match opinion.reading {
            Reading::Holds if again => t("still there", "continua lá"),
            Reading::DoesNotHold if again => t("no longer there", "já não está lá"),
            Reading::Holds => t("looks real", "parece real"),
            Reading::DoesNotHold => t("looks like a false alarm", "parece falso alarme"),
            Reading::Unsure => t("cannot tell", "não sabe dizer"),
        };
        let _ = writeln!(
            out,
            "\n**{} ({word}).** {}",
            t(
                "Reading of an AI, not verified",
                "Leitura de uma IA, por confirmar"
            ),
            plain(&opinion.why)
        );
    }
    if let Some(why) = item.why {
        let _ = writeln!(out, "\n**{}.** {why}", t("To confirm", "A confirmar"));
    }
    if let Some(note) = &item.note {
        let _ = writeln!(out, "\n**{}.** {}", t("Note", "Nota"), plain(note));
    }
    if let Some(rejection) = &item.rejected {
        let _ = writeln!(
            out,
            "\n**{}.** {}",
            t("Rejected because", "Rejeitada porque"),
            plain(&rejection.reason)
        );
    }
}

fn said(out: &mut String, title: &str, note: &Note) {
    let _ = writeln!(out, "\n**{title}.** {}", plain(&note.text));
}

/// The whole document, in markdown.
pub fn document(engine: &Engine, path: &Path, t: Pick) -> Result<String, EngineError> {
    let report: Report = engine.findings(path)?;
    let resume = engine.resume_whole(path)?;
    let modules = engine.modules()?;
    let (read, changed) = engine.ai_seen(path)?;
    let (routes, unread) = engine.ai_routes(path)?;

    let mut explains: BTreeMap<String, Option<Explain>> = BTreeMap::new();
    for item in &report.findings {
        let module = &item.finding.module;
        if !explains.contains_key(module) {
            let explain = engine.finding(path, &item.id)?.explanation;
            explains.insert(module.clone(), explain);
        }
    }
    // A suspicion whose file changed and that was read again is told apart:
    // still there, it is a suspicion as before; gone, it has a part of its own.
    let again = |f: &Listed| {
        f.opinion
            .as_ref()
            .filter(|_| f.stale && f.finding.module == AI_MODULE)
            .map(|o| o.reading)
    };
    let current =
        |f: &&Listed| (!f.stale || again(f) == Some(Reading::Holds)) && f.rejected.is_none();
    let tools: Vec<&Listed> = report
        .findings
        .iter()
        .filter(current)
        .filter(|f| f.finding.module != AI_MODULE && f.finding.severity != Severity::Info)
        .collect();
    let suspected: Vec<&Listed> = report
        .findings
        .iter()
        .filter(current)
        .filter(|f| f.finding.module == AI_MODULE)
        .collect();
    let information: Vec<&Listed> = report
        .findings
        .iter()
        .filter(current)
        .filter(|f| f.finding.module != AI_MODULE && f.finding.severity == Severity::Info)
        .collect();
    let older: Vec<&Listed> = report
        .findings
        .iter()
        .filter(|f| {
            f.stale
                && f.rejected.is_none()
                && !matches!(again(f), Some(Reading::Holds | Reading::DoesNotHold))
        })
        .collect();
    let gone: Vec<&Listed> = report
        .findings
        .iter()
        .filter(|f| f.rejected.is_none() && again(f) == Some(Reading::DoesNotHold))
        .collect();
    let rejected: Vec<&Listed> = report
        .findings
        .iter()
        .filter(|f| f.rejected.is_some())
        .collect();

    let mut out = String::new();
    let _ = writeln!(
        out,
        "# {}: {}\n\n{} {}. RustCry {}.",
        t("Security report", "Relatório de segurança"),
        code(&name_of(path)),
        t("Written on", "Escrito em"),
        today(now()),
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(
        out,
        "\n> {}",
        t(
            "The code was read; the program was not run or tried. Tools find only some kinds of \
             flaw. Finding nothing does not mean there is nothing: see what was not looked at, at \
             the end.",
            "O código foi lido; o programa não foi posto a correr nem experimentado. As \
             ferramentas só encontram alguns tipos de falha. Não encontrar nada não quer dizer \
             que não haja: ver no fim o que não foi visto."
        )
    );

    let _ = writeln!(out, "\n## {}", t("The project", "O projeto"));
    match (&resume.profile, &resume.profile_draft) {
        (None, None) => {
            let _ = writeln!(
                out,
                "\n{}",
                t(
                    "Not described. Without knowing who may do what, flaws of permissions cannot \
                     be judged.",
                    "Não foi descrito. Sem saber quem pode fazer o quê, não se julgam falhas de \
                     permissões."
                )
            );
        }
        (profile, draft) => {
            if let Some(note) = profile {
                said(&mut out, t("As confirmed", "Confirmado"), note);
            }
            if let Some(note) = draft {
                said(
                    &mut out,
                    t(
                        "Draft of an AI, not confirmed",
                        "Rascunho de uma IA, por confirmar",
                    ),
                    note,
                );
            }
        }
    }
    if let Some(goal) = &resume.goal {
        said(&mut out, t("Goal of the work", "Objetivo"), goal);
    }

    let _ = writeln!(out, "\n## {}", t("In short", "Em resumo"));
    let count = |list: &[&Listed], severity| {
        list.iter()
            .filter(|f| f.finding.severity == severity)
            .count()
    };
    let _ = writeln!(
        out,
        "\n| | {} | {} | {} |\n|---|---|---|---|",
        t("High", "Alta"),
        t("Medium", "Média"),
        t("Low", "Baixa")
    );
    for (title, list) in [
        (
            t("Reported by tools", "Apontadas pelas ferramentas"),
            &tools,
        ),
        (t("Suspected by an AI", "Suspeitas de uma IA"), &suspected),
    ] {
        let _ = writeln!(
            out,
            "| {title} | {} | {} | {} |",
            count(list, Severity::High),
            count(list, Severity::Medium),
            count(list, Severity::Low)
        );
    }

    let mut number = 0;
    for (title, list) in [
        (
            t(
                "Flaws reported by tools",
                "Falhas apontadas pelas ferramentas",
            ),
            &tools,
        ),
        (
            t("Suspicions, not proven", "Suspeitas, por provar"),
            &suspected,
        ),
        (
            t(
                "From before, to be confirmed with a new check",
                "De antes, a confirmar com nova verificação",
            ),
            &older,
        ),
        (
            t(
                "No longer there, as an AI read the changed code",
                "Já não estão lá, na leitura que uma IA fez do código mudado",
            ),
            &gone,
        ),
        (
            t("Rejected by a person", "Rejeitadas por uma pessoa"),
            &rejected,
        ),
    ] {
        if list.is_empty() {
            continue;
        }
        let _ = writeln!(out, "\n## {title}");
        for item in list {
            number += 1;
            let explain = explains.get(&item.finding.module).and_then(Option::as_ref);
            one(&mut out, t, number, item, explain);
        }
    }
    if !information.is_empty() {
        let _ = writeln!(out, "\n## {}\n", t("Information", "Informação"));
        for item in &information {
            let line = item
                .finding
                .line
                .map(|l| format!(":{l}"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "- {} ({})",
                plain(&item.finding.title),
                code(&format!("{}{line}", item.finding.path.display()))
            );
        }
    }

    let _ = writeln!(
        out,
        "\n## {}\n",
        t(
            "What was and was not looked at",
            "O que foi e não foi visto"
        )
    );
    for line in &report.coverage {
        let state = match line.state {
            State::Complete => t("done", "feito"),
            State::Partial => t("partly", "em parte"),
            State::NotRun => t("NOT done", "NÃO feito"),
            State::Unavailable => t("NOT available", "NÃO disponível"),
        };
        let _ = writeln!(
            out,
            "- {}: **{state}** — {}",
            plain(&line.label),
            plain(&line.reason)
        );
    }
    let _ = writeln!(
        out,
        "- {}: **{}**",
        t(
            "Trying the program while it runs",
            "Experimentar o programa a correr"
        ),
        t("NOT done", "NÃO feito")
    );
    let _ = writeln!(
        out,
        "- {}: **{}**",
        t(
            "Secrets inside folders of libraries (node_modules, vendor, virtual environments)",
            "Segredos dentro de pastas de bibliotecas (node_modules, vendor, ambientes virtuais)"
        ),
        t("NOT searched", "NÃO procurados")
    );
    // Only said when an AI read something: without one it says nothing new.
    if routes > 0 && !read.is_empty() {
        let _ = writeln!(
            out,
            "- {}: **{} / {routes}**",
            t(
                "Files that answer requests that no AI was shown",
                "Ficheiros que respondem a pedidos e que nenhuma IA viu"
            ),
            unread.len()
        );
        for file in unread.iter().take(SHOWN_FILES) {
            let _ = writeln!(out, "  - {}", code(&file.display()));
        }
    }
    if !report.suppressions.is_empty() {
        let _ = writeln!(
            out,
            "\n{}\n",
            t(
                "The project asks tools to look away here:",
                "O projeto pede às ferramentas para não olharem aqui:"
            )
        );
        for s in report.suppressions.iter().take(SHOWN_FILES) {
            let _ = writeln!(out, "- {}: {}", code(&s.path.display()), plain(&s.what));
        }
    }

    if !read.is_empty() || !changed.is_empty() {
        let _ = writeln!(
            out,
            "\n## {}\n\n{}\n",
            t("Files an AI was shown", "Ficheiros mostrados a uma IA"),
            t(
                "Shown means that at least some lines were sent to it, not that the file was \
                 studied or is free of flaws.",
                "Mostrado quer dizer que pelo menos algumas linhas lhe foram enviadas, não que o \
                 ficheiro foi estudado ou está livre de falhas."
            )
        );
        for file in read.iter().take(SHOWN_FILES) {
            let _ = writeln!(out, "- {}", code(&file.display()));
        }
        for file in changed.iter().take(SHOWN_FILES) {
            let _ = writeln!(
                out,
                "- {} — {}",
                code(&file.display()),
                t("changed since", "mudou desde então")
            );
        }
    }

    let open = resume.todo.iter().chain(&resume.questions);
    if open.clone().next().is_some() {
        let _ = writeln!(out, "\n## {}\n", t("Left to do", "Por fazer"));
        for note in open {
            let _ = writeln!(out, "- {}", plain(&note.text));
        }
    }

    let _ = writeln!(out, "\n## {}\n", t("Tools", "Ferramentas"));
    for module in &modules {
        let _ = writeln!(
            out,
            "- {} {} — {} — {}",
            code(&module.name),
            module.version,
            code(&module.image),
            if module.installed {
                t("installed", "instalada")
            } else {
                t("NOT installed", "NÃO instalada")
            }
        );
    }
    Ok(out)
}

/// Writes the report to a new file, outside the project and only the person's
/// to read. Without a name, one is made in their home folder.
pub fn save(
    engine: &Engine,
    project: &Path,
    named: Option<&Path>,
    t: Pick,
) -> Result<PathBuf, String> {
    let text = document(engine, project, t).map_err(|e| e.to_string())?;
    let root = project.canonicalize().map_err(|e| e.to_string())?;
    let candidates: Vec<PathBuf> = if let Some(named) = named {
        vec![named.to_owned()]
    } else {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "there is no home folder: name the file".to_owned())?;
        let stem = format!("rustcry-{}-{}", name_of(project), today(now()));
        std::iter::once(home.join(format!("{stem}.md")))
            .chain((2..100).map(|n| home.join(format!("{stem}-{n}.md"))))
            .collect()
    };
    for target in candidates {
        let folder = match target.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let folder = folder
            .canonicalize()
            .map_err(|_| "the folder for the report does not exist".to_owned())?;
        if folder.starts_with(&root) {
            return Err(
                "the report is not written inside the project: name a file elsewhere".to_owned(),
            );
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&target) {
            Ok(mut file) => {
                file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
                return Ok(target);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && named.is_none() => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err("that file already exists: name another".to_owned());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("too many reports of today in the home folder: name the file".to_owned())
}

/// `rustcry report`.
pub fn run(
    engine: &Engine,
    path: &Path,
    output: Option<&Path>,
    json: bool,
) -> Result<ExitCode, Failure> {
    let english: Pick = |en, _| en;
    if let Some(output) = output {
        let written = save(engine, path, Some(output), english)
            .map_err(|e| Failure::new("report", anyhow::anyhow!(e)))?;
        emit(json, "report", written.display().to_string(), |file| {
            format!("The report is in {file}\n")
        })?;
    } else {
        let text = document(engine, path, english)?;
        emit(json, "report", text, Clone::clone)?;
    }
    Ok(ExitCode::Ok)
}
