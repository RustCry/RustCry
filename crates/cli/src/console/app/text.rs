//! Words of the command line, said as the console says them.

/// Words of the command line that mean something else here.
const HERE: &[(&str, &str)] = &[
    (
        "`rustcry modules` and `rustcry modules install <name>`",
        "the Coverage tab and /install <name>",
    ),
    (
        "has not been run: rustcry check",
        "has not been run: /check",
    ),
    (
        "the structure of a project: rustcry check",
        "the structure of a project: /check",
    ),
    ("rustcry note <folder> \"...\" --as goal", "/goal <text>"),
    (
        "To take it over: rustcry open",
        "To take it over, in a shell outside this console: rustcry open",
    ),
    ("(use --json to see all)", "(all of them: the Findings tab)"),
];

/// Text of the command line in the words of the console.
pub(super) fn here(text: &str) -> String {
    HERE.iter()
        .fold(text.to_owned(), |text, (from, to)| text.replace(from, to))
}
