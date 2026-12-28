//! A report said briefly, with the numbers that `/why` and `/reject` use.

use super::{draw::middle, settings::Lang, words};
use rustcry_core::{
    finding::Severity,
    map::State,
    text::{sanitize, sanitize_short},
};
use rustcry_engine::{Listed, Report};
use std::fmt::Write as _;

/// Most findings listed at once.
const SHOWN: usize = 50;

/// The longest place written on one line.
const PLACE: usize = 100;

/// Every finding in one or two lines, then what was not looked at. The order is
/// the report's, one entry for each cause, called by the number given for its
/// id.
// Writing to a String cannot fail.
pub fn summary(report: &Report, number: &dyn Fn(&str) -> usize, lang: Lang) -> String {
    let mut out = String::new();
    for run in &report.ran {
        if let Some(error) = &run.error {
            let _ = writeln!(
                out,
                "{}: {} {}",
                sanitize(&run.module),
                lang.pick("NO RESULT.", "SEM RESULTADO."),
                sanitize_short(error, 300)
            );
        }
    }
    let causes: Vec<&Listed> = report.findings.iter().filter(|f| f.id == f.cause).collect();
    let open: Vec<&&Listed> = causes
        .iter()
        .filter(|f| !f.stale && f.rejected.is_none() && f.finding.severity != Severity::Info)
        .collect();
    if open.is_empty() {
        out.push_str(lang.pick(
            "Nothing current is reported. This only covers what is listed as looked at.\n",
            "Nada de atual foi reportado. Só vale para o que está listado como visto.\n",
        ));
    } else {
        let _ = writeln!(
            out,
            "{} {}",
            open.len(),
            lang.pick("thing(s) to look at:", "coisa(s) para ver:")
        );
    }
    for f in open.iter().take(SHOWN) {
        let finding = &f.finding;
        let line = finding.line.map(|l| format!(":{l}")).unwrap_or_default();
        let place = middle(&sanitize(&finding.path.display()), PLACE);
        let severity = match finding.severity {
            Severity::High => lang.pick("HIGH", "ALTA"),
            Severity::Medium => lang.pick("MEDIUM", "MÉDIA"),
            Severity::Low => lang.pick("LOW", "BAIXA"),
            Severity::Info => "INFO",
        };
        let _ = writeln!(out, "{:>3}  {severity:<6} {place}{line}", number(&f.id));
        let title = match lang {
            Lang::Pt => words::title(finding),
            Lang::En => finding.title.clone(),
        };
        let _ = writeln!(out, "     {}", sanitize_short(&title, 200));
    }
    if open.len() > SHOWN {
        let _ = writeln!(
            out,
            "     … {} {}",
            open.len() - SHOWN,
            lang.pick("more, in the Findings tab", "mais, na aba Falhas")
        );
    }
    let information = causes
        .iter()
        .filter(|f| f.finding.severity == Severity::Info && f.rejected.is_none())
        .count();
    let rejected = causes.iter().filter(|f| f.rejected.is_some()).count();
    let old = causes
        .iter()
        .filter(|f| f.stale && f.rejected.is_none())
        .count();
    for (count, en, pt) in [
        (
            information,
            "for information, such as addresses the program answers",
            "de informação, como os endereços a que o programa responde",
        ),
        (
            old,
            "from before, to be confirmed",
            "de antes, por confirmar",
        ),
        (rejected, "rejected by you", "rejeitada(s) por ti"),
    ] {
        if count > 0 {
            let _ = writeln!(out, "     + {count} {}", lang.pick(en, pt));
        }
    }
    if !report.suppressions.is_empty() {
        let _ = writeln!(
            out,
            "{} {} {}",
            lang.pick(
                "The project asks tools to look away in",
                "O projeto pede às ferramentas que não olhem em"
            ),
            report.suppressions.len(),
            lang.pick(
                "place(s). It was not obeyed.",
                "sítio(s). Não foi obedecido."
            )
        );
    }
    // What was not looked at is never left unsaid.
    let labels = |wanted: fn(State) -> bool| {
        let mut labels: Vec<String> = report
            .coverage
            .iter()
            .filter(|c| wanted(c.state))
            .map(|c| {
                sanitize(match lang {
                    Lang::Pt => words::portuguese(&c.label).unwrap_or(&c.label),
                    Lang::En => &c.label,
                })
            })
            .collect();
        labels.dedup();
        labels.join(", ")
    };
    let _ = writeln!(out);
    for (name, list) in [
        (
            lang.pick("Looked at", "Visto"),
            labels(|s| s == State::Complete),
        ),
        (
            lang.pick("Only in part", "Só em parte"),
            labels(|s| s == State::Partial),
        ),
        (
            lang.pick("Not looked at", "Por ver"),
            labels(|s| !matches!(s, State::Complete | State::Partial)),
        ),
    ] {
        if !list.is_empty() {
            let _ = writeln!(out, "{name}: {list}");
        }
    }
    if !report.not_installed.is_empty() {
        let _ = writeln!(
            out,
            "{}: {}",
            lang.pick(
                "Not installed (see the Coverage tab)",
                "Por instalar (ver a aba Cobertura)"
            ),
            sanitize(&report.not_installed.join(", "))
        );
    }
    if !causes.is_empty() {
        out.push_str(lang.pick(
            "\nTab opens the Findings tab. /why <number> opens one.\n",
            "\nTab abre a aba Falhas. /why <número> abre uma.\n",
        ));
    }
    out
}
