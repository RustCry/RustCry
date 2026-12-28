//! Text that comes from the analysed project or from a tool.
//!
//! Such text can carry terminal escape sequences or invisible characters that
//! change what a person reads. It must pass through [`sanitize`] before it is
//! shown.

use std::{collections::BTreeMap, fmt::Write as _};

/// Makes `input` safe to print: control, bidirectional and invisible
/// characters are replaced by a visible escape.
pub fn sanitize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if is_hidden(c) {
            // Writing to a String cannot fail.
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// Like [`sanitize`], and also cuts the text after `max` characters.
pub fn sanitize_short(input: &str, max: usize) -> String {
    let mut chars = input.chars();
    let head: String = chars.by_ref().take(max).collect();
    let mut out = sanitize(&head);
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00ad}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

/// The same JSON with what could move a terminal about written as `\uXXXX`:
/// JSON only asks that of the first control characters. What it says is the
/// same.
#[must_use]
pub fn json_safe(json: String) -> String {
    let hidden = |c: char| c != '\n' && is_hidden(c);
    if !json.chars().any(hidden) {
        return json;
    }
    let mut out = String::with_capacity(json.len() + 16);
    for c in json.chars() {
        if hidden(c) {
            let mut units = [0_u16; 2];
            for unit in c.encode_utf16(&mut units) {
                // Writing to a String cannot fail.
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

const MARK: &str = "[redacted]";

/// Starts of well known credential formats.
const PREFIXES: [&str; 24] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "xoxs-",
    "AKIA",
    "ASIA",
    "AIza",
    "npm_",
    "pypi-",
    "eyJ",
    "SG.",
    "shpat_",
    "dop_v1_",
];

/// Names after which the next value is a credential.
const SECRET_NAMES: [&str; 11] = [
    "token",
    "secret",
    "password",
    "passwd",
    "apikey",
    "api-key",
    "api_key",
    "access-key",
    "access_key",
    "private_key",
    "passphrase",
];

/// Whole words that announce a credential.
const SECRET_WORDS: [&str; 5] = ["auth", "authorization", "bearer", "pwd", "pass"];

/// Replaces what looks like a credential in text that will be shown or kept.
///
/// It is a filter, not a proof: it can miss a secret and it can hide something
/// harmless. Data that may hold a secret should not be kept in the first place.
pub fn redact(text: &str) -> String {
    hide_credentials(text, false)
}

/// The same for sentences written by a person or an AI. There the word after
/// `password` or `token` is most often just the next word, so it is hidden only
/// after `=` or `:`, in quotes, or when it has a digit or a sign that words do
/// not have.
pub fn redact_prose(text: &str) -> String {
    hide_credentials(text, true)
}

fn hide_credentials(text: &str, prose: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut piece = String::new();
    let mut expecting = false;
    // Where the host of the last URL started, while still inside it.
    let mut host = None;
    let mut chars = text.chars();
    loop {
        let here = chars.as_str();
        if expecting
            && piece.is_empty()
            && starts_a_value(&out, here)
            // The user and password of a URL have a rule of their own.
            && !(host.is_some() && out.ends_with(':') && is_user_info(here))
            && let Some(rest) = hidden_value(here)
            && (follows_sign(&out) || !is_common_word(here, rest))
            && (!prose
                || follows_sign(&out)
                || reads_as_value(here.get(..here.len() - rest.len()).unwrap_or_default()))
        {
            out.push_str(MARK);
            chars = rest.chars();
            expecting = false;
            continue;
        }
        match chars.next() {
            Some(c) if !is_separator(c) => piece.push(c),
            separator => {
                flush(
                    &mut out,
                    &mut piece,
                    &mut expecting,
                    separator,
                    &mut host,
                    prose,
                );
                if let Some(c @ ('"' | '\'')) = separator
                    && expecting
                    // A quote right after the name closes it, not the value.
                    && out.ends_with([' ', '\t', '=', ':', ','])
                    && let Some(rest) = hidden_quote(chars.as_str(), c)
                {
                    out.push(c);
                    out.push_str(MARK);
                    chars = rest.chars();
                    expecting = false;
                    continue;
                }
                if let Some(c) = separator {
                    // A value only follows its name across these, and across
                    // the comma of a list such as `["--password", "value"]`.
                    let listed = c == ',' && out.ends_with(['"', '\'']);
                    if !listed && !matches!(c, '=' | ':' | ' ' | '"' | '\'' | '\t') {
                        expecting = false;
                    }
                    out.push(c);
                    if c == '/' && out.ends_with("://") {
                        host = Some(out.len());
                    } else if matches!(c, '/' | ' ') {
                        host = None;
                    }
                } else {
                    break;
                }
            }
        }
    }
    out
}

/// Words that follow `token` or `password` in a sentence and are no one's
/// credential. Only after a space: after `=` or `:` anything is a value.
const COMMON_WORDS: [&str; 24] = [
    "used",
    "with",
    "from",
    "that",
    "this",
    "when",
    "must",
    "should",
    "will",
    "expires",
    "expired",
    "file",
    "field",
    "value",
    "name",
    "type",
    "check",
    "input",
    "reset",
    "manager",
    "validation",
    "header",
    "usado",
    "para",
];

fn is_common_word(here: &str, rest: &str) -> bool {
    let word = here
        .get(..here.len() - rest.len())
        .unwrap_or_default()
        .trim_end_matches(['.', ',', ';', ':', '?', '!']);
    COMMON_WORDS.contains(&word)
}

/// Whether `out` ends as `name=` does, or as a header that names the kind of
/// value, such as `Authorization: Bearer`.
fn follows_sign(out: &str) -> bool {
    const AROUND: [char; 4] = [' ', '\t', '"', '\''];
    let mut before = out.trim_end_matches(AROUND);
    for kind in ["bearer", "basic"] {
        let start = before.len().saturating_sub(kind.len());
        if before
            .get(start..)
            .is_some_and(|end| end.eq_ignore_ascii_case(kind))
        {
            before = before
                .get(..start)
                .unwrap_or_default()
                .trim_end_matches(AROUND);
        }
    }
    before.ends_with(['=', ':']) || before.ends_with("=>")
}

/// Whether a word of a sentence has what a value has and a word does not.
fn reads_as_value(word: &str) -> bool {
    word.trim_matches([
        '.', '?', '!', '…', '(', ')', '[', ']', '{', '}', '<', '>', '`', '*',
    ])
    .chars()
    .any(|c| !(c.is_alphabetic() || "-_./'’".contains(c)))
}

/// Whether `here` is where the value of a name such as `password=` begins.
fn starts_a_value(out: &str, here: &str) -> bool {
    let Some(first) = here.chars().next() else {
        return false;
    };
    if matches!(
        first,
        '=' | ':' | ' ' | '\t' | '\n' | '\r' | '"' | '\'' | '(' | '{' | '<'
    ) || (first == '>' && out.ends_with('='))
        // `name://` is the start of an address, not of a value.
        || (here.starts_with("//") && out.ends_with(':'))
    {
        return false;
    }
    let before = out.trim_end_matches([' ', '\t']);
    let kind = |word: &str| {
        before
            .get(before.len().saturating_sub(word.len())..)
            .is_some_and(|end| end.eq_ignore_ascii_case(word))
    };
    before.ends_with(['=', ':']) || before.ends_with("=>") || kind("bearer") || kind("basic")
}

/// Whether what starts here is followed by `@` before the path of a URL.
fn is_user_info(here: &str) -> bool {
    here.split(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\''))
        .next()
        .is_some_and(|authority| authority.contains('@'))
}

/// What follows the whole of an unquoted value, when it is to be hidden. A
/// password can hold `@`, `/`, `&` or `;`, so none of them ends it by itself.
fn hidden_value(here: &str) -> Option<&str> {
    if let Some(rest) = here.strip_prefix(MARK) {
        return Some(rest);
    }
    // A list is not one value: its words are looked at one by one.
    if here.starts_with('[') {
        return None;
    }
    let value = here.get(..value_end(here))?;
    let lower = value.to_ascii_lowercase();
    let only_says_what = lower == "basic" || lower == "token" || SECRET_WORDS.contains(&&*lower);
    let elsewhere = is_reference(value) || value.starts_with("$(") || value.starts_with("${");
    if value.len() < 4 || only_says_what || elsewhere {
        return None;
    }
    here.get(value.len()..)
}

/// Where an unquoted value ends: at a space, at the quote that closes it, or
/// before the next `name=` of a list.
fn value_end(here: &str) -> usize {
    let mut end = here.len();
    for (at, c) in here.char_indices() {
        let after = || here.get(at + c.len_utf8()..).unwrap_or_default();
        let closing = matches!(c, '"' | '\'')
            && (after().starts_with(MARK)
                || after().chars().next().is_none_or(|next| {
                    next.is_whitespace() || matches!(next, ',' | ';' | ')' | ']' | '}' | '&')
                }));
        if c.is_whitespace() || closing || (matches!(c, '&' | ';' | ',') && names_next(after())) {
            end = at;
            break;
        }
    }
    // Punctuation that closes the sentence or the call around the value.
    let mut value = here.get(..end).unwrap_or_default();
    // How many more of each bracket are closed than opened.
    let mut extra = [('(', ')'), ('[', ']'), ('{', '}')].map(|(open, close)| {
        let count = |wanted| value.chars().filter(|c| *c == wanted).count();
        (close, count(close).saturating_sub(count(open)))
    });
    while let Some(last) = value.chars().next_back() {
        let closes_around = extra
            .iter_mut()
            .find(|(close, left)| *close == last && *left > 0)
            .map(|(_, left)| *left -= 1)
            .is_some();
        if !(closes_around || matches!(last, ',' | ';' | ':')) {
            break;
        }
        value = value
            .get(..value.len() - last.len_utf8())
            .unwrap_or_default();
    }
    value.len()
}

/// Whether what comes now is `name=` or `"name":`.
fn names_next(rest: &str) -> bool {
    let rest = rest.trim_start_matches([' ', '"', '\'']);
    let name = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .unwrap_or(rest.len());
    let after = rest.get(name..).unwrap_or_default();
    name > 0
        && after
            .trim_start_matches(['"', '\''])
            .starts_with(['=', ':'])
}

/// The labels given to personal data, so that the same value gets the same
/// one for as long as they are kept, and different values are told apart.
#[derive(Debug, Default)]
pub struct Labels {
    given: BTreeMap<String, usize>,
    /// How many of each kind were given, so that a new one costs the same
    /// however many there are.
    kinds: BTreeMap<&'static str, usize>,
}

impl Labels {
    fn label(&mut self, kind: &'static str, value: &str) -> String {
        let kinds = &mut self.kinds;
        let number = *self
            .given
            .entry(format!("{kind} {value}"))
            .or_insert_with(|| {
                let count = kinds.entry(kind).or_default();
                *count += 1;
                *count
            });
        format!("[{kind}_{number}]")
    }
}

/// Masks what points at a person: email addresses, telephone numbers written
/// with a country code, Brazilian taxpayer numbers and payment cards. Names and
/// free text are not recognised.
pub fn mask_personal(text: &str, labels: &mut Labels) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        let rest = chars.get(at..).unwrap_or_default();
        let starts_word = at
            .checked_sub(1)
            .and_then(|before| chars.get(before))
            .is_none_or(|before| !before.is_alphanumeric());
        if c == '@'
            && let Some(domain) = domain_length(chars.get(at + 1..).unwrap_or_default())
        {
            // In bytes: a name can have accents, written as one sign or two.
            let local: usize = out
                .chars()
                .rev()
                .take_while(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '\u{300}'..='\u{36f}')
                        || "._%+-".contains(*c)
                })
                .map(char::len_utf8)
                .sum();
            if local > 0 {
                let mut address = out.split_off(out.len() - local);
                address.extend(chars.iter().skip(at).take(1 + domain));
                out.push_str(&labels.label("email", &address.to_lowercase()));
                at += 1 + domain;
                continue;
            }
        }
        if starts_word && let Some((length, kind)) = personal_number(rest) {
            let digits: String = rest
                .iter()
                .take(length)
                .filter(|c| c.is_ascii_digit())
                .collect();
            out.push_str(&labels.label(kind, &digits));
            at += length;
            continue;
        }
        out.push(c);
        at += 1;
    }
    out
}

/// Length of a domain such as `mail.example.com` at the start of `rest`.
fn domain_length(rest: &[char]) -> Option<usize> {
    let mut length = rest
        .iter()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '.' | '-'))
        .count();
    while length > 0 && matches!(rest.get(length - 1), Some('.' | '-')) {
        length -= 1;
    }
    let domain: String = rest.get(..length)?.iter().collect();
    let (name, ending) = domain.rsplit_once('.')?;
    let letters = ending.chars().count();
    (!name.is_empty() && letters >= 2 && ending.chars().all(char::is_alphabetic)).then_some(length)
}

/// More characters than any number that is masked is written with.
const MOST_WRITTEN: usize = 64;

/// A telephone, taxpayer or card number at the start of `rest`, with what to
/// write in its place.
fn personal_number(rest: &[char]) -> Option<(usize, &'static str)> {
    let digit = |c: &char| c.is_ascii_digit();
    let phone = rest.first() == Some(&'+') && rest.get(1).is_some_and(digit);
    if !phone && !rest.first().is_some_and(digit) {
        return None;
    }
    // The digits and what people write between them, ending on a digit.
    let length = rest
        .iter()
        .enumerate()
        .skip(usize::from(phone))
        // A long line of digits and spaces is looked at once, not from every
        // word to its end.
        .take(MOST_WRITTEN)
        .take_while(|(_, c)| c.is_ascii_digit() || " -./()".contains(**c))
        .filter(|(_, c)| c.is_ascii_digit())
        .last()
        .map(|(at, _)| at + 1)?;
    let written: String = rest.get(..length)?.iter().collect();
    let digits: Vec<u32> = written.chars().filter_map(|c| c.to_digit(10)).collect();
    // `d` stands for a digit, anything else for itself.
    let shaped = |shape: &str| {
        shape.chars().count() == written.chars().count()
            && shape
                .chars()
                .zip(written.chars())
                .all(|(s, c)| if s == 'd' { c.is_ascii_digit() } else { s == c })
    };
    if phone {
        return (8..=15)
            .contains(&digits.len())
            .then_some((length, "phone"));
    }
    if shaped("ddd.ddd.ddd-dd") || shaped("dd.ddd.ddd/dddd-dd") {
        return Some((length, "number"));
    }
    // Cards start with 2 to 6, which leaves out times counted in milliseconds.
    let card = (13..=19).contains(&digits.len())
        && written
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-'))
        && digits.first().is_some_and(|d| (2..=6).contains(d))
        && luhn(&digits);
    card.then_some((length, "number"))
}

/// The sum that every payment card number satisfies.
fn luhn(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(at, d)| match (at % 2, d * 2) {
            (0, _) => *d,
            (_, double) if double > 9 => double - 9,
            (_, double) => double,
        })
        .sum();
    sum.is_multiple_of(10)
}

/// What follows a value in quotes, from its closing quote or the end of its
/// line, when the whole of it is to be hidden: a value can have spaces.
fn hidden_quote(rest: &str, quote: char) -> Option<&str> {
    if rest.starts_with([quote, '\n']) || rest.is_empty() {
        return None;
    }
    // `$NAME` alone says where the value is, and is not one. A password may
    // start with the same sign.
    let inside = rest.split([quote, '\n']).next().unwrap_or_default();
    if is_reference(inside) {
        return None;
    }
    let mut escaped = false;
    for (at, c) in rest.char_indices() {
        if c == '\n' || (c == quote && !escaped) {
            return rest.get(at..);
        }
        escaped = c == '\\' && !escaped;
    }
    Some("")
}

/// `$NAME`, `${...}` or `$(...)`, and nothing else.
fn is_reference(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('$') else {
        return false;
    };
    let enclosed = |open, close| {
        rest.strip_prefix(open)
            .is_some_and(|r| r.find(close) == r.len().checked_sub(1))
    };
    enclosed('{', '}')
        || enclosed('(', ')')
        || (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// Whether a part of a name such as `DB_PASS` or `--db-pass` is a word that
/// announces a credential.
fn has_secret_word(lower: &str, flag: bool) -> bool {
    lower
        .split(|c| c == '_' || (flag && c == '-'))
        .any(|part| SECRET_WORDS.contains(&part))
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '=' | ':' | '?' | '&' | '/' | ',' | ';' | '"' | '\'' | '@' | '(' | ')'
        )
}

fn flush(
    out: &mut String,
    piece: &mut String,
    expecting: &mut bool,
    separator: Option<char>,
    host: &mut Option<usize>,
    prose: bool,
) {
    if piece.is_empty() {
        return;
    }
    let lower = piece.trim_start_matches('-').to_ascii_lowercase();
    // `credential = x` holds one; `credential.helper = store` names a program.
    let names_secret = SECRET_NAMES.iter().any(|n| lower.contains(n))
        || has_secret_word(&lower, piece.starts_with('-'))
        || lower.ends_with("credential")
        || lower.ends_with("credentials");
    // The part before `@` in a URL is a user and password.
    let user_info = host.filter(|_| separator == Some('@'));
    // After `=` or `:` comes a value, whatever words it has in it.
    let assigned = out
        .trim_end_matches(['"', '\'', ' ', '\t'])
        .ends_with(['=', ':']);
    // `Basic` and `Bearer` say what kind of value follows.
    let kind = lower == "basic" || SECRET_WORDS.contains(&lower.as_str());
    let value = *expecting
        && !kind
        && (assigned || !names_secret)
        && !piece.starts_with(['-', '$'])
        && piece.len() >= 4
        && (follows_sign(out) || !COMMON_WORDS.contains(&lower.trim_end_matches(['.', '?', '!'])))
        && (!prose || follows_sign(out) || reads_as_value(piece));
    if let Some(start) = user_info {
        // Also hide the user name that came before the password.
        out.truncate(start);
        out.push_str(MARK);
        *expecting = false;
    } else if value || looks_secret(piece) {
        out.push_str(MARK);
        *expecting = false;
    } else {
        out.push_str(piece);
        if piece.starts_with('$') {
            // The value is a reference to somewhere else: nothing follows.
            *expecting = false;
        } else if names_secret {
            *expecting = true;
        } else if !matches!(lower.as_str(), "basic") {
            *expecting = false;
        }
    }
    piece.clear();
}

fn looks_secret(piece: &str) -> bool {
    if piece.len() >= 12 && PREFIXES.iter().any(|p| piece.starts_with(p)) {
        return true;
    }
    let token = piece
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-+.".contains(c));
    let has = |test: fn(&char) -> bool| piece.chars().any(|c| test(&c));
    let digit = has(char::is_ascii_digit);
    let mixed = digit && has(char::is_ascii_lowercase) && has(char::is_ascii_uppercase);
    let hex =
        piece.chars().all(|c| c.is_ascii_hexdigit()) && digit && has(char::is_ascii_alphabetic);
    token && ((piece.len() >= 20 && mixed) || (piece.len() >= 32 && hex))
}

/// Lower case hexadecimal form of a digest.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Where a settings file is wrong, without repeating what is written there: an
/// error that quotes the line can quote a password. Only the name of a missing
/// field is kept, because it is one of ours.
pub fn toml_place(source: &str, at: Option<std::ops::Range<usize>>, message: &str) -> String {
    let what = if message.starts_with("missing field") {
        message
    } else {
        "not as expected"
    };
    let Some(before) = at.and_then(|range| source.get(..range.start)) else {
        return what.to_owned();
    };
    let line = before.matches('\n').count() + 1;
    let column = before.chars().rev().take_while(|c| *c != '\n').count() + 1;
    format!("{what} at line {line}, column {column}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_sentence_after_a_secret_name_is_not_taken_for_its_value() {
        for text in [
            "// Token used by the deploy script.",
            "the password must be long; the secret manager holds it",
        ] {
            assert_eq!(redact(text), text);
        }
        // After a sign or with anything else, it is still hidden.
        for text in [
            "password=used",
            "token: from",
            "--password hunter2",
            "token abc123def",
        ] {
            assert_ne!(redact(text), text, "{text}");
        }
    }

    #[test]
    fn escapes_terminal_sequences_and_bidi() {
        assert_eq!(sanitize("a\u{1b}[31mb"), "a\\u{1b}[31mb");
        assert_eq!(sanitize("x\u{202e}y"), "x\\u{202e}y");
        assert_eq!(sanitize("line\nbreak"), "line\\u{a}break");
        assert_eq!(sanitize("ação ✓"), "ação ✓");
    }

    #[test]
    fn json_keeps_what_it_says_and_loses_what_moves_the_screen() {
        let name = "a\u{202e}b\u{9b}c\u{e0001}d\u{7f}e";
        let json = format!("[\n  \"{name}\"\n]");
        let safe = json_safe(json);
        assert!(!safe.chars().any(|c| c != '\n' && is_hidden(c)), "{safe}");
        assert_eq!(safe, "[\n  \"a\\u202eb\\u009bc\\udb40\\udc01d\\u007fe\"\n]");
    }

    #[test]
    fn short_marks_the_cut() {
        assert_eq!(sanitize_short("abcdef", 3), "abc…");
        assert_eq!(sanitize_short("abc", 3), "abc");
    }

    proptest! {
        #[test]
        fn output_never_holds_control_characters(s in any::<String>()) {
            prop_assert!(!sanitize(&s).chars().any(is_hidden));
        }
    }

    #[test]
    fn a_value_that_names_a_secret_is_still_a_value() {
        for (line, gone) in [
            (r#"password = "MySecret77""#, "MySecret77"),
            ("token: my-token-value", "my-token-value"),
            ("Authorization: Basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
            (r#"{"auth": "open-sesame"}"#, "open-sesame"),
            ("credential = 'violet-hill'", "violet-hill"),
        ] {
            let shown = redact(line);
            assert!(!shown.contains(gone), "{shown}");
        }
        assert_eq!(
            redact(r#""password": "made-up""#),
            r#""password": "[redacted]""#
        );
    }

    #[test]
    fn passwords_in_settings_of_commands_are_hidden_whole() {
        for (line, gone) in [
            ("DB_PASS=made-up-1 node seed.js", "made-up-1"),
            ("MYSQL_PWD=made-up-2 mysql shop", "made-up-2"),
            ("redis --redis-auth made-up-3", "made-up-3"),
            (r#"run --password "correct horse battery""#, "horse"),
            (r#"run --password "correct horse battery""#, "battery"),
            ("SMTP_PASS='two words' send", "words"),
            (r#"{"db_pass": "a b c-made-up"}"#, "made-up"),
            (r#"token = "with \" quote made-up""#, "made-up"),
            (r#"DB_PASS="$made up words""#, "words"),
        ] {
            let shown = redact(line);
            assert!(!shown.contains(gone), "{line} -> {shown}");
            assert_eq!(redact(&shown), shown, "idempotent");
        }
        for plain in [
            "node src/auth.js server",
            "npm run auth-server start",
            r#"echo "Enter password" > out"#,
            r#"--password "$DB_PASS" --now"#,
            r#"--password "${DB_PASS}" --now"#,
        ] {
            assert_eq!(redact(plain), plain);
        }
    }

    #[test]
    fn a_long_run_of_at_signs_is_read_once() {
        let text = "a@".repeat(2_000_000);
        assert_eq!(redact(&text).len(), text.len());
        assert_eq!(
            redact("x https://u:made-up-pass@example.com/a@b"),
            "x https://[redacted]@example.com/a@b"
        );
    }

    #[test]
    fn no_piece_of_a_password_with_signs_in_it_is_left() {
        // The parts are made up, and put together here so that no scanner
        // takes this file for a leak.
        for sign in ["@", "/", "&", ";", ",", "?", "(x)", "'", "==", "#"] {
            let value = ["abc", "K7", "wxyz"].join(sign);
            for line in [
                format!("DB_PASSWORD={value}"),
                format!("password: {value}"),
                format!("export AWS_SECRET_ACCESS_KEY={value} && run"),
                format!("Authorization: Bearer {value}"),
                format!("first\nsecret = {value}\nlast"),
            ] {
                let shown = redact(&line);
                for part in ["abc", "K7", "wxyz"] {
                    assert!(!shown.contains(part), "{line} -> {shown}");
                }
                assert_eq!(redact(&shown), shown, "{line}");
            }
        }
        assert_eq!(redact("DB_PASSWORD=p@ssword"), "DB_PASSWORD=[redacted]");
    }

    #[test]
    fn what_stands_around_a_password_stays() {
        for (line, kept) in [
            (
                "/x?access_token=made-up-value&page=2",
                "/x?access_token=[redacted]&page=2",
            ),
            (
                "Password=ab;cd;Server=db.example.com",
                "Password=[redacted];Server=db.example.com",
            ),
            (
                "call(password=made-up-value) # why",
                "call(password=[redacted]) # why",
            ),
            (
                r#"{"token": 12345, "port": 80}"#,
                r#"{"token": [redacted], "port": 80}"#,
            ),
            (
                "git clone https://x-access-token:made-up@example.com/r.git",
                "git clone https://[redacted]@example.com/r.git",
            ),
            (
                "first\npassword = made-up\nlast",
                "first\npassword = [redacted]\nlast",
            ),
        ] {
            assert_eq!(redact(line), kept, "{line}");
        }
    }

    #[test]
    fn what_points_at_a_person_is_masked() {
        // Made-up: an example domain, zeros and the card number used in tests.
        let masked = |line: &str| mask_personal(line, &mut Labels::default());
        for (line, kept) in [
            ("to: ana.silva+x@mail.example.com.", "to: [email_1]."),
            ("tel +351 900 000 000 now", "tel [phone_1] now"),
            ("cpf 000.000.000-00,", "cpf [number_1],"),
            ("cnpj 00.000.000/0000-00", "cnpj [number_1]"),
            ("card 4111 1111 1111 1111 ok", "card [number_1] ok"),
        ] {
            assert_eq!(masked(line), kept, "{line}");
        }
        for plain in [
            "npm i left-pad@1.3.0 @scope/name",
            "a = b + 123456789",
            "version 10.20.30, port 8080, at 1700000000000",
            "git@host",
        ] {
            assert_eq!(masked(plain), plain);
        }
        // The same person keeps one label, and another gets another.
        let mut labels = Labels::default();
        assert_eq!(
            mask_personal("a@example.com b@example.com A@example.com", &mut labels),
            "[email_1] [email_2] [email_1]"
        );
        assert_eq!(mask_personal("b@example.com", &mut labels), "[email_2]");
    }

    #[test]
    fn sentences_about_passwords_keep_their_words() {
        for plain in [
            "does the login check the password correctly?",
            "Verifica se o token expira",
            "Is my password stored safely?",
            "a api_key está exposta?",
            "to check whether the password reset is safe",
            "how are bearer tokens kept, and does basic auth send the password?",
            "where is the secret hash/salt made?",
        ] {
            assert_eq!(redact_prose(plain), plain);
        }
        for (line, gone) in [
            (
                "the password is in DB_PASSWORD=violet, is that bad?",
                "violet",
            ),
            ("token: my-token-value", "my-token-value"),
            (r#"is the password "correct horse" safe?"#, "horse"),
            ("I set the password hunter22 yesterday", "hunter22"),
            ("Authorization: Bearer abcdefgh", "abcdefgh"),
            ("run --token a1b2c3d4 now", "a1b2c3d4"),
        ] {
            let shown = redact_prose(line);
            assert!(!shown.contains(gone), "{line} -> {shown}");
            assert_eq!(redact_prose(&shown), shown, "{line}");
        }
        let token = format!("ghp_{}", "a1B2".repeat(9));
        assert_eq!(
            redact_prose(&format!("is {token} live?")),
            "is [redacted] live?"
        );
    }

    #[test]
    fn many_addresses_and_long_lines_of_digits_are_read_once() {
        let mut labels = Labels::default();
        let many: String = (0..100_000)
            .map(|n| format!("u{n}@example.com\n"))
            .collect();
        let masked = mask_personal(&many, &mut labels);
        assert!(masked.ends_with("[email_100000]\n"));
        let digits = "1 ".repeat(500_000);
        assert_eq!(mask_personal(&digits, &mut labels), digits);
    }

    #[test]
    fn an_address_with_accents_is_masked_whole() {
        let masked = |line: &str| mask_personal(line, &mut Labels::default());
        for line in ["de joão@example.com!", "de joa\u{303}o@example.com!"] {
            assert_eq!(masked(line), "de [email_1]!", "{line}");
        }
    }

    #[test]
    fn a_password_in_a_list_of_words_is_hidden() {
        let shown = redact(r#"["server","--password","made-up-value"]"#);
        assert!(!shown.contains("made-up-value"), "{shown}");
        assert!(shown.contains("server") && shown.contains("--password"));
        let spaced = redact(r#"CMD ["x", "--token", "made-up-value"]"#);
        assert!(!spaced.contains("made-up-value"), "{spaced}");
    }

    #[test]
    fn credentials_are_hidden_and_commands_stay_readable() {
        let token = format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4");
        for text in [
            format!("--api-key={token}"),
            format!("run --token {token} now"),
            "srv --password hunter22".to_owned(),
            format!(
                "curl -H 'Authorization: Bearer {}' https://example.com",
                ["abcd", "1234", "efgh"].concat()
            ),
            "https://example.com/mcp?access_token=plainvalue123".to_owned(),
            "git clone https://user:hunter22@example.com/r.git".to_owned(),
            format!("x {token}"),
        ] {
            let out = redact(&text);
            for secret in [token.as_str(), "hunter22", "abcd1234efgh", "plainvalue123"] {
                assert!(!out.contains(secret), "{text} -> {out}");
            }
            assert!(out.contains(MARK), "{out}");
            assert_eq!(redact(&out), out, "idempotent");
        }
        for plain in [
            "core.fsmonitor = ./run.sh",
            "sh ../scripts/setup-2.sh --all",
            "npm run build && node dist/index.js",
            "credential.helper = store",
            "docker run -e API_KEY=$API_KEY example.com/img:1.2",
            "core.sshCommand = ssh -i ~/.ssh/id_ed25519",
        ] {
            assert_eq!(redact(plain), plain);
        }
    }

    proptest! {
        #[test]
        fn redaction_is_stable_and_never_panics(text in any::<String>()) {
            let once = redact(&text);
            prop_assert_eq!(redact(&once), once);
            let prose = redact_prose(&text);
            prop_assert_eq!(redact_prose(&prose), prose);
        }

        // Random text almost never names a secret, so this puts together the
        // pieces the filter looks at.
        #[test]
        fn redaction_of_settings_is_stable(
            pieces in proptest::collection::vec(
                proptest::sample::select(vec![
                    "password", "token", "pass", "bearer", "basic", "=", ":", "=>", " ",
                    "\n", "@", "/", "//", "://", "&", ";", ",", "?", "\"", "'", "(", ")",
                    "[", "]", "{", "}", "<", "$", "${", "$(", "-", "--", "#", "ab",
                    "abcdef", "A1b2", "[redacted]",
                ]),
                0..24,
            )
        ) {
            let once = redact(&pieces.concat());
            prop_assert_eq!(redact(&once), once);
            let prose = redact_prose(&pieces.concat());
            prop_assert_eq!(redact_prose(&prose), prose);
        }
    }
}
