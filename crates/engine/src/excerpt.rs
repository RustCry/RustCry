//! A few lines of one file of the project, to show where a finding is.
//!
//! What is shown is read only from inside the folder, following no link, and
//! never repeats a secret: of a line a secrets module pointed at, only a plain
//! name before the value is kept, and anything that looks like a credential is
//! replaced. A file that changed since such a line was found shows names only,
//! for the secret may have moved.

use crate::{Engine, EngineError};
use rustcry_core::{
    path::RelPath,
    text::{hex, redact, sanitize_short},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Largest file opened to show a few lines of it.
pub(crate) const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Longest line shown.
const MAX_CHARS: usize = 400;
/// What stands where a secret was.
pub const HIDDEN: &str = "[hidden: a secret is on this line]";
/// What stands for every line of a file that changed since a secret was found.
pub const HIDDEN_CHANGED: &str =
    "[hidden: this file changed since a secret was found in it; check again]";

/// One line of a file, safe to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLine {
    /// Counted from 1.
    pub number: u32,
    /// The text, with secrets taken out.
    pub text: String,
}

/// Lines around a place in a file, as the file is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excerpt {
    /// The lines, in order.
    pub lines: Vec<SourceLine>,
}

impl Engine {
    /// The lines around `line` of `file`, which belongs to the folder at
    /// `path`. Nothing outside the folder is read and nothing is run.
    ///
    /// `path` is the folder as it was resolved when it was opened: one that
    /// leads elsewhere now has been replaced, and is refused.
    pub fn excerpt(
        &self,
        path: &Path,
        file: &RelPath,
        line: u32,
        around: u32,
    ) -> Result<Excerpt, EngineError> {
        let root = path
            .canonicalize()
            .ok()
            .filter(|root| root == path)
            .ok_or_else(|| EngineError::NotAFolder(path.to_owned()))?;
        let secret = self.secret_lines(&root, file)?;
        let content = rustcry_intake::read_inside(&root, file.as_bytes(), MAX_BYTES)
            .map_err(|_| EngineError::NotInProject(file.display().into()))?;
        if content.contains(&0) {
            return Err(EngineError::NotInProject(file.display().into()));
        }
        Ok(Excerpt {
            lines: lines_of(&content, line, around, &secret),
        })
    }

    /// The lines of `file` that a module looking for secrets has pointed at,
    /// each with what the file was when it did.
    pub(crate) fn secret_lines(
        &self,
        root: &Path,
        file: &RelPath,
    ) -> Result<SecretLines, EngineError> {
        Ok(self.secret_places(root)?.remove(file).unwrap_or_default())
    }

    /// The same for every file of the folder at once.
    pub(crate) fn secret_places(
        &self,
        root: &Path,
    ) -> Result<BTreeMap<RelPath, SecretLines>, EngineError> {
        let mut places: BTreeMap<RelPath, SecretLines> = BTreeMap::new();
        if !self.remembers(root)? {
            return Ok(places);
        }
        let memory = rustcry_store::Memory::open(&self.data, root)?;
        for module in self.load_modules()?.modules {
            if module.capability != "secrets" {
                continue;
            }
            for reported in memory.reported(&module.name)? {
                let found = reported.observation;
                if let Some(line) = found.finding.line {
                    places
                        .entry(found.finding.path)
                        .or_default()
                        .push((line, found.file_sha256));
                }
            }
        }
        Ok(places)
    }
}

/// Lines where a secret was found, each with what the file was then.
pub(crate) type SecretLines = Vec<(u32, Option<String>)>;

/// Whether a line is a long block of encoded bytes, as keys are written.
fn encoded(line: &str) -> bool {
    let line = line.trim().trim_matches(['"', '\'', ',', '+', ' ', '\\']);
    line.len() >= 40
        && line
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-'))
        && line.chars().any(|c| c.is_ascii_digit())
}

/// The lines to show, `secret` being where secrets were found and what the
/// file was then. A file that is no longer that shows names only.
pub(crate) fn lines_of(
    content: &[u8],
    line: u32,
    around: u32,
    secret: &[(u32, Option<String>)],
) -> Vec<SourceLine> {
    let now = hex(&Sha256::digest(content));
    lines_with(
        &String::from_utf8_lossy(content),
        &now,
        line,
        around,
        secret,
        |text| text,
    )
}

/// The same for `text`, which is the file or a view of it that keeps its
/// lines, `now` being the digest of the file itself. `last` sees each line
/// whole, before it is cut to size: what it has to hide is not left in part.
pub(crate) fn lines_with(
    text: &str,
    now: &str,
    line: u32,
    around: u32,
    secret: &[(u32, Option<String>)],
    last: impl FnMut(String) -> String,
) -> Vec<SourceLine> {
    if secret.iter().any(|(_, was)| was.as_deref() != Some(now)) {
        cut(text, line, around, |_| true, HIDDEN_CHANGED, last)
    } else {
        let found: BTreeSet<u32> = secret.iter().map(|(line, _)| *line).collect();
        let found = |number| found.contains(&number);
        cut(text, line, around, found, HIDDEN, last)
    }
}

/// Longest word taken to be part of a name rather than a value.
const MAX_WORD: usize = 24;

/// What the name of a secret says of itself. A name that says none of this may
/// be the secret, written as a key.
const NAMING: [&str; 9] = [
    "key", "token", "secret", "pass", "pwd", "pw", "auth", "api", "cred",
];

/// Words that stand before the name in a declaration or in a name of two words.
const BEFORE_A_NAME: [&str; 23] = [
    "access",
    "api",
    "auth",
    "client",
    "const",
    "declare",
    "env",
    "export",
    "final",
    "let",
    "local",
    "my",
    "private",
    "protected",
    "public",
    "readonly",
    "secret",
    "set",
    "static",
    "str",
    "string",
    "val",
    "var",
];

/// Whether this can only be the name of something, such as `const api_key` or
/// `"password"`: anything with a call, a quote inside or a long run of
/// characters may already hold the value.
fn plain_name(head: &str) -> bool {
    let key = head.trim().trim_start_matches(['{', ',', '-', ' ']);
    let inner = ['"', '\'']
        .iter()
        .find_map(|q| key.strip_prefix(*q)?.strip_suffix(*q))
        .unwrap_or(key);
    // In `export API_KEY` the last word is the name. Anything else before it
    // than the words of a declaration can be the value.
    let mut words = inner.split_whitespace().rev();
    let lower = words.next().unwrap_or_default().to_ascii_lowercase();
    NAMING.iter().any(|n| lower.contains(n))
        && words.all(|w| BEFORE_A_NAME.contains(&w.to_ascii_lowercase().as_str()))
        && inner.split_whitespace().count() <= 4
        && inner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " \t._-$[]".contains(c))
        && inner
            .split([' ', '\t', '.', '_', '-'])
            .all(|word| word.len() <= MAX_WORD)
}

/// What may be shown of a line that holds a secret: the name before the value,
/// when there is one, and otherwise nothing of the line.
fn named(line: &str, mark: &str) -> String {
    if let Some(at) = line.find(['=', ':']) {
        let (head, rest) = line.split_at(at);
        // In `abc==` the signs end a value and name nothing.
        let follows = !rest.trim_matches(['=', ':', ' ', '\t']).is_empty();
        if follows && plain_name(head) {
            return format!("{} {mark}", redact(line.get(..=at).unwrap_or_default()));
        }
    }
    mark.to_owned()
}

/// Whether the value this line announces is on the next one.
fn goes_on(line: &str) -> bool {
    let line = line.trim_end();
    line.ends_with(['=', ':', '(', '[', '{', '\\', '+', ',', '|', '>'])
        || line.ends_with("\"\"\"")
        || line.ends_with("'''")
}

fn cut(
    content: &str,
    line: u32,
    around: u32,
    secret: impl Fn(u32) -> bool,
    mark: &str,
    mut whole: impl FnMut(String) -> String,
) -> Vec<SourceLine> {
    let first = line.saturating_sub(around).max(1);
    let last = line.saturating_add(around);
    let mut in_key = false;
    let mut carried = false;
    let mut lines = Vec::new();
    for (number, text) in (1_u32..).zip(content.lines()) {
        if number > last {
            break;
        }
        // A private key is hidden from its first line to its last.
        let opens = text.contains("-----BEGIN") && text.contains("PRIVATE KEY");
        let closes = in_key && text.contains("-----END");
        in_key |= opens;
        let key = in_key;
        if closes || (opens && text.contains("-----END")) {
            in_key = false;
        }
        let found = secret(number);
        let after = carried;
        carried = found && goes_on(text);
        if number < first {
            continue;
        }
        let shown = if found {
            named(text, mark)
        } else if after {
            mark.to_owned()
        } else if key || encoded(text) {
            HIDDEN.to_owned()
        } else {
            redact(text)
        };
        lines.push(SourceLine {
            number,
            text: sanitize_short(&whole(shown.replace('\t', "    ")), MAX_CHARS),
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(content: &str, line: u32, secret: &[u32]) -> Vec<String> {
        let found = |number| secret.contains(&number);
        cut(content, line, 2, found, HIDDEN, |text| text)
            .into_iter()
            .map(|l| format!("{} {}", l.number, l.text))
            .collect()
    }

    #[test]
    fn only_the_lines_around_are_shown_and_made_safe() {
        let content = "a\nb\n\tc\u{1b}[2J\nd\ne\nf\ng\n";
        assert_eq!(
            shown(content, 3, &[]),
            ["1 a", "2 b", "3     c\\u{1b}[2J", "4 d", "5 e"]
        );
        assert_eq!(shown(content, 7, &[]), ["5 e", "6 f", "7 g"]);
        assert!(shown(content, 40, &[]).is_empty());
        assert!(shown("", 1, &[]).is_empty());
    }

    #[test]
    fn nothing_outside_the_folder_is_read() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("mine"), "private").unwrap();
        let folder = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("own"), "one").unwrap();
        std::os::unix::fs::symlink(outside.path().join("mine"), folder.path().join("file"))
            .unwrap();
        std::os::unix::fs::symlink(outside.path(), folder.path().join("dir")).unwrap();
        let engine = Engine::new(data.path().to_path_buf(), Vec::new());
        let read =
            |file: &str| engine.excerpt(folder.path(), &RelPath::from_bytes(file.as_bytes()), 1, 2);
        assert_eq!(read("own").unwrap().lines[0].text, "one");
        let up = format!("../{}/mine", outside.path().file_name().unwrap().display());
        for file in ["file", "dir/mine", up.as_str(), "..", "/etc/hostname", ""] {
            assert!(read(file).is_err(), "{file}");
        }
        // Another folder put in the place of the one that was opened.
        let link = data.path().join("opened");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        assert!(
            engine
                .excerpt(&link, &RelPath::from_bytes("mine"), 1, 2)
                .is_err()
        );
    }

    #[test]
    fn a_secret_is_never_shown() {
        // Built here so that no scanner takes this file for a leak.
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let content =
            format!("const x = 1\nconst key = \"{token}\"\nuse({token})\nshort: hunter2\nplain\n");
        let lines = shown(&content, 2, &[4]).join("\n");
        assert!(!lines.contains(&token), "{lines}");
        assert!(lines.contains("const key ="), "{lines}");
        assert_eq!(shown("pw: hunter2\n", 1, &[1]), [format!("1 pw: {HIDDEN}")]);
        assert_eq!(shown("hunter2\n", 1, &[1]), [format!("1 {HIDDEN}")]);

        let body = "QUJD".repeat(12) + "1";
        let key = format!(
            "-----BEGIN {0}-----\nshort\n{body}\n-----END {0}-----\nafter\n",
            "PRIVATE KEY"
        );
        let lines = shown(&key, 3, &[]).join("\n");
        assert!(
            !lines.contains(&body) && !lines.contains("short"),
            "{lines}"
        );
        assert!(lines.contains("5 after"), "{lines}");
        assert_eq!(shown(&body, 1, &[]), [format!("1 {HIDDEN}")]);
    }

    #[test]
    fn what_comes_before_a_sign_is_kept_only_when_it_is_a_name() {
        for line in [
            "login(\"hunter2\", mode=1)",
            "if \"hunter2\" == given",
            "aHVudGVyMmh1bnRlcjI=",
            "aHVudGVyMmh1bnRlcg==",
            "connect(hunter2, to: host)",
            "\"BlueMoon77\": true",
            "module.exports = BlueMoon77",
            "hunter2hunter2hunter2hunter2 = 1",
        ] {
            assert_eq!(shown(line, 1, &[1]), [format!("1 {HIDDEN}")], "{line}");
        }
        for (line, kept) in [
            ("const api_key = 'hunter2'", "const api_key ="),
            ("  \"password\": \"hunter2\",", "  \"password\":"),
            ("- db.pass: hunter2", "- db.pass:"),
        ] {
            let out = shown(line, 1, &[1]).join("");
            assert!(!out.contains("hunter2"), "{out}");
            assert!(out.contains(kept.trim_end_matches([':', '='])), "{out}");
        }
        // The value on the line after its name is hidden as well.
        let lines = shown("password =\n  \"hunter2\"\nplain\n", 1, &[1]);
        assert_eq!(lines[1], format!("2 {HIDDEN}"));
        assert_eq!(lines[2], "3 plain");
    }

    #[test]
    fn a_file_that_changed_since_its_secret_was_found_shows_no_value() {
        let before = "x = 1\nshort hunter2\n";
        let after = "new line\nx = 1\nshort hunter2\n";
        let was = |content: &str| [(2, Some(hex(&Sha256::digest(content))))];
        // A line number as large as a report can say costs nothing.
        assert!(lines_of(b"a\n", u32::MAX, 3, &[(u32::MAX, None)]).is_empty());
        let shown = |content: &str, secret: &[(u32, Option<String>)]| {
            lines_of(content.as_bytes(), 2, 2, secret)
                .into_iter()
                .map(|l| l.text + "\n")
                .collect::<String>()
        };
        // Unchanged: only the line of the secret is cut.
        let same = shown(before, &was(before));
        assert!(
            same.contains("x = 1") && !same.contains("hunter2"),
            "{same}"
        );
        // The secret is now on the line below the one remembered.
        for secret in [&was(before), &[(2, None)]] {
            let moved = shown(after, secret);
            assert!(!moved.contains("hunter2"), "{moved}");
            assert!(moved.contains(HIDDEN_CHANGED), "{moved}");
        }
        assert!(shown(after, &[]).contains("hunter2"));
    }
}
