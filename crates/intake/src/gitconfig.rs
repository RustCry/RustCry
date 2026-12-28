//! A tolerant reader of git configuration files.
//!
//! It accepts what git accepts, including a key on the same line as its section
//! header, so that a setting cannot hide from the check by its layout.

/// One setting, with the section and key in lower case, such as
/// `core.fsmonitor` or `filter.Name.clean`.
pub(crate) struct Setting {
    pub key: String,
    pub value: String,
}

pub(crate) fn parse(text: &str) -> Vec<Setting> {
    let mut settings = Vec::new();
    let mut section = String::new();
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).lines();
    while let Some(line) = lines.next() {
        let mut rest = line.trim_start();
        // Git takes several on one line; the last one holds what follows.
        while let Some(header) = rest.strip_prefix('[') {
            let (name, after) = read_header(header);
            section = name;
            rest = after.trim_start();
        }
        if rest.is_empty() || rest.starts_with(['#', ';']) {
            continue;
        }
        let (key, raw) = match rest.split_once('=') {
            Some((key, raw)) => (key, Some(raw)),
            None => (rest, None),
        };
        let key = key.trim().to_ascii_lowercase();
        let value = match raw {
            Some(raw) => read_value(raw, &mut lines),
            None => "true".to_owned(),
        };
        if !section.is_empty() {
            settings.push(Setting {
                key: format!("{section}.{key}"),
                value,
            });
        }
    }
    settings
}

/// The most kept of the name of a section or subsection.
const NAME_BYTES: usize = 200;

/// Reads `name "sub"]`, returning the section and the text after `]`.
fn read_header(header: &str) -> (String, &str) {
    // The name of a subsection is repeated in every key under it: kept short,
    // or a small file takes all the memory there is.
    let mut name = String::new();
    let mut sub = String::new();
    let mut quoted = false;
    let mut has_sub = false;
    let mut chars = header.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has_sub = true;
            }
            '\\' if quoted => {
                let next = chars.next().map(|(_, c)| c);
                sub.extend(next.filter(|_| sub.len() < NAME_BYTES));
            }
            ']' if !quoted => {
                let after = header.get(at + 1..).unwrap_or_default();
                let section: String = name
                    .trim()
                    .chars()
                    .take(NAME_BYTES)
                    .collect::<String>()
                    .to_ascii_lowercase();
                return (
                    if has_sub {
                        format!("{section}.{sub}")
                    } else {
                        section
                    },
                    after,
                );
            }
            c if quoted => {
                if sub.len() < NAME_BYTES {
                    sub.push(c);
                }
            }
            c => name.push(c),
        }
    }
    (String::new(), "")
}

/// Reads a value, joining continued lines and removing quotes and comments.
fn read_value<'a>(raw: &'a str, lines: &mut impl Iterator<Item = &'a str>) -> String {
    let mut value = String::new();
    let mut quoted = false;
    let mut current = raw.trim_start();
    loop {
        let mut continued = false;
        let mut chars = current.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => quoted = !quoted,
                '\\' => match chars.next() {
                    Some('n') => value.push('\n'),
                    Some('t') => value.push('\t'),
                    Some(other) => value.push(other),
                    None => continued = true,
                },
                '#' | ';' if !quoted => break,
                c => value.push(c),
            }
        }
        // The next line is only taken when this one asks for it.
        if !continued {
            break;
        }
        let Some(next) = lines.next() else { break };
        current = next;
    }
    value.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn pairs(text: &str) -> Vec<(String, String)> {
        parse(text).into_iter().map(|s| (s.key, s.value)).collect()
    }

    fn pair(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn key_on_the_header_line() {
        assert_eq!(
            pairs("[core] FSMonitor = ./x"),
            [pair("core.fsmonitor", "./x")]
        );
    }

    #[test]
    fn several_headers_on_a_line_and_very_long_names() {
        assert_eq!(
            pairs("[x][core] hooksPath = evil\n[a] [core] fsmonitor = ./run.sh"),
            [
                pair("core.hookspath", "evil"),
                pair("core.fsmonitor", "./run.sh")
            ]
        );
        let long = format!("[filter \"{}\"]\n clean = x\n", "n".repeat(100_000));
        let found = pairs(&long);
        assert!(found[0].0.len() < 300 && found[0].0.ends_with(".clean"));
    }

    #[test]
    fn subsections_quotes_comments_and_continuation() {
        let text = "[filter \"A.b\"]\n  clean = \"sh -c 'x # y'\" # note\n  smudge = one \\\ntwo\n  required\n";
        assert_eq!(
            pairs(text),
            [
                pair("filter.A.b.clean", "sh -c 'x # y'"),
                pair("filter.A.b.smudge", "one two"),
                pair("filter.A.b.required", "true"),
            ]
        );
    }

    proptest! {
        #[test]
        fn never_panics(s in any::<String>()) {
            let _ = parse(&s);
        }
    }
}
