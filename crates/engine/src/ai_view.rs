//! How a file that holds values looks to the AI: everything about how it is
//! made, and none of the values. Each view keeps one line for each line of the
//! file, so that a line number means the same in both.

/// What stands where values were.
pub const VALUE: &str = "…";

/// Longest name kept before a value.
const MAX_NAME: usize = 64;

/// A file of names and values, such as `.env`: the names stay. A line shows
/// something only when it is plainly `name` and a value.
pub fn settings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut open: Option<Open> = None;
    for line in text.lines() {
        // The line that ends an indented block is a setting of its own.
        if matches!(open, Some(Open::Indent(indent))
            if !line.trim().is_empty() && indentation(line) <= indent)
        {
            open = None;
        }
        if let Some(value) = &open {
            if value.ends_on(line) {
                open = None;
            }
            out.push_str(VALUE);
        } else if line.trim_start().starts_with(['#', ';']) {
            out.push('#');
            out.push_str(VALUE);
        } else if !line.trim().is_empty() {
            open = setting(line, &mut out);
        }
        out.push('\n');
    }
    out
}

/// A value that goes on over the next lines, and what ends it.
enum Open {
    /// A closing quote, not escaped.
    Quote(String),
    /// A line that is this word alone: `<<EOT`.
    Word(String),
    /// The end of a PEM block.
    Pem,
    /// Lines indented further than this: a YAML `|` or `>` block.
    Indent(usize),
}

impl Open {
    fn ends_on(&self, line: &str) -> bool {
        match self {
            Self::Quote(quote) => closes(line, quote),
            Self::Word(word) => line.trim() == word,
            Self::Pem => line.contains("-----END"),
            Self::Indent(_) => false,
        }
    }
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Whether `text` holds the quote that closes a value: one with no backslash
/// before it.
fn closes(text: &str, quote: &str) -> bool {
    text.match_indices(quote).any(|(at, _)| {
        let before = text.get(..at).unwrap_or_default();
        before.chars().rev().take_while(|c| *c == '\\').count() % 2 == 0
    })
}

/// Writes one setting, and says what its value goes on until.
fn setting(line: &str, out: &mut String) -> Option<Open> {
    if line.contains("-----BEGIN") {
        out.push_str(VALUE);
        return (!line.contains("-----END")).then_some(Open::Pem);
    }
    let Some((name, value)) = named(line) else {
        out.push_str(VALUE);
        // What follows a line that is not understood may still be its value.
        return goes_on(line, line.trim_start());
    };
    out.push_str(name);
    out.push_str(VALUE);
    goes_on(line, value)
}

fn goes_on(line: &str, value: &str) -> Option<Open> {
    if value.starts_with(['|', '>']) {
        return Some(Open::Indent(indentation(line)));
    }
    if let Some(word) = value.strip_prefix("<<") {
        let word = word.trim_start_matches(['-', '~', '\'', '"']);
        let word: String = word
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        return (!word.is_empty()).then_some(Open::Word(word));
    }
    ["\"\"\"", "'''", "\"", "'", "`"]
        .into_iter()
        .find(|quote| value.starts_with(quote))
        .filter(|quote| !closes(value.get(quote.len()..).unwrap_or_default(), quote))
        .map(|quote| Open::Quote(quote.to_owned()))
}

/// The part of the line up to its sign, and what comes after, when the line is
/// plainly a name and a value.
fn named(line: &str) -> Option<(&str, &str)> {
    let at = line.find(['=', ':'])?;
    let (name, rest) = line.split_at_checked(at + 1)?;
    let written = name.get(..at)?.trim();
    let bare = written.strip_prefix("export ").unwrap_or(written);
    let bare = bare.trim_start_matches(['-', ' ', '{', ',']);
    let quoted = ['"', '\'']
        .iter()
        .find_map(|q| bare.strip_prefix(*q)?.strip_suffix(*q));
    // A quote on one side only: the sign is inside a value.
    let bare = match quoted {
        Some(inner) => inner,
        None if bare.contains(['"', '\'']) => return None,
        None => bare,
    };
    // Without quotes, YAML asks for a space after `:`: `a:b` is one value.
    if line.get(at..)?.starts_with(':') && quoted.is_none() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let value = rest.trim_start();
    // In `abc==` the signs end a value and name nothing.
    let value_part = value.split(" #").next().unwrap_or_default().trim();
    if value_part.starts_with('=') || value_part.trim_matches([',', ' ']).is_empty() {
        return None;
    }
    is_name(bare).then_some((name, value))
}

/// Whether this reads as the name of a setting and not as a value: words, with
/// at most a couple of digits at the end of each.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name.split(['_', '.', '-', '/']).all(|word| {
            let letters = word.trim_end_matches(|c: char| c.is_ascii_digit());
            let digits = word.len() - letters.len();
            let turns = letters
                .chars()
                .zip(letters.chars().skip(1))
                .filter(|(a, b)| a.is_ascii_lowercase() != b.is_ascii_lowercase())
                .count();
            word.len() <= 24
                && letters.chars().all(|c| c.is_ascii_alphabetic())
                && (digits <= 2 || (letters.is_empty() && digits <= 4))
                && turns <= 3
        })
}

/// Texts that say who may do what, and are not anyone's data.
const STRUCTURE: [&str; 24] = [
    "admin",
    "administrator",
    "user",
    "users",
    "member",
    "owner",
    "guest",
    "moderator",
    "authenticated",
    "anon",
    "anonymous",
    "public",
    "private",
    "service_role",
    "true",
    "false",
    "role",
    "email",
    "sub",
    "select",
    "insert",
    "update",
    "delete",
    "active",
];

/// A file of queries: tables, permissions, rules and functions stay; values do
/// not. A text in quotes is shown only when it is known to be structure, so
/// that what is not understood is hidden and not shown.
pub fn queries(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut hide = vec![false; chars.len()];
    // Databases differ on whether a backslash escapes a quote and whether `#`
    // starts a comment: what any reading would hide is hidden.
    for backslash in [false, true] {
        for hash in [false, true] {
            for (flag, found) in hide.iter_mut().zip(hidden(&chars, backslash, hash)) {
                *flag |= found;
            }
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut hiding = false;
    for (c, hide) in chars.iter().zip(hide) {
        if *c == '\n' {
            out.push('\n');
            hiding = false;
        } else if !hide || (!hiding && c.is_whitespace()) {
            out.push(*c);
            hiding = false;
        } else if !hiding {
            out.push_str(VALUE);
            hiding = true;
        }
    }
    out
}

/// Where the lexer is.
#[derive(Clone, Copy, PartialEq)]
enum Inside {
    Code,
    LineComment,
    BlockComment,
    /// A quote, and where its content starts.
    Quote(char, usize),
}

/// What is known of the statement being read.
#[derive(Default)]
struct Statement {
    first: String,
    last: String,
    /// A rule of who may see which rows: its texts are the rule.
    policy: bool,
    copy_stdin: bool,
    /// From here on the statement holds values.
    values: bool,
    /// What comes next, or what is left, is a password.
    password: bool,
}

/// Words that start a statement that carries data, even with no `;` before.
const DATA_VERBS: [&str; 5] = ["insert", "update", "delete", "replace", "merge"];

impl Statement {
    fn word(&mut self, word: &str, starts_line: bool) {
        // The first statement in the body of a trigger has no `;` before it.
        let starts = starts_line || self.last == "begin";
        if starts && (word == "delimiter" || !self.values && DATA_VERBS.contains(&word)) {
            *self = Self::default();
        }
        word.clone_into(&mut self.last);
        if self.first.is_empty() {
            word.clone_into(&mut self.first);
            return;
        }
        let first = self.first.as_str();
        self.policy |= word == "policy" && matches!(first, "create" | "alter");
        self.password |= matches!(word, "password" | "identified" | "connection");
        self.copy_stdin |= first == "copy" && word == "stdin";
        let adds = matches!(first, "insert" | "replace" | "merge" | "with");
        self.values |= match word {
            "values" | "value" | "set" => adds || first == "update",
            "where" => adds || matches!(first, "update" | "delete" | "select"),
            "select" => adds,
            _ => false,
        };
    }

    /// Whether a text in quotes is structure.
    fn keeps(&self, content: &str, before: &str) -> bool {
        !self.values
            && !self.password
            && (content.is_empty()
                || self.policy
                || before.ends_with("->")
                || before.ends_with("->>")
                || STRUCTURE.contains(&content.to_ascii_lowercase().as_str()))
    }
}

/// Which characters are values, in one reading of the text.
fn hidden(chars: &[char], backslash: bool, hash: bool) -> Vec<bool> {
    let mut out = vec![false; chars.len()];
    let mut inside = Inside::Code;
    let mut statement = Statement::default();
    // The bodies of code being read, and the `DELIMITER` of MySQL.
    let mut bodies: Vec<Vec<char>> = Vec::new();
    let mut delimiter: Option<Vec<char>> = None;
    let mut word = String::new();
    // Whether only space came before on this line, then before the word.
    let (mut fresh, mut word_starts_line) = (true, false);
    let mut at = 0;
    let hide = |out: &mut Vec<bool>, from: usize, to: usize| {
        for flag in out.iter_mut().take(to).skip(from) {
            *flag = true;
        }
    };
    while let Some(&c) = chars.get(at) {
        let next = chars.get(at + 1).copied();
        let mut step = 1;
        match inside {
            Inside::Code => {
                if c.is_ascii_alphanumeric() || c == '_' {
                    if word.is_empty() {
                        word_starts_line = fresh;
                    }
                    word.push(c.to_ascii_lowercase());
                } else if !word.is_empty() {
                    if word_starts_line && word == "delimiter" {
                        delimiter = None;
                    }
                    statement.word(&word, word_starts_line);
                    word.clear();
                }
                match c {
                    '-' if next == Some('-') => {
                        inside = Inside::LineComment;
                        step = 2;
                    }
                    '#' if hash => inside = Inside::LineComment,
                    '/' if next == Some('*') => {
                        inside = Inside::BlockComment;
                        step = 2;
                    }
                    '\'' | '"' | '`' => inside = Inside::Quote(c, at + 1),
                    // A command of `psql`, which ends with its line.
                    '\\' if fresh => {
                        at = command(chars, at, &mut out);
                        statement = Statement::default();
                        continue;
                    }
                    '$' => {
                        let rest = chars.get(at..).unwrap_or_default();
                        if let Some(tag) = dollar_tag(rest) {
                            // The body of a function or of `do` is code, not
                            // a text.
                            let body = !statement.values
                                && !statement.password
                                && (statement.last == "as" || statement.first == "do");
                            step = tag.len();
                            if bodies.last().is_some_and(|open| open == tag)
                                || delimiter.as_deref() == Some(tag)
                            {
                                if delimiter.is_none() {
                                    bodies.pop();
                                }
                                statement = Statement::default();
                            } else if statement.first == "delimiter" {
                                delimiter = Some(tag.to_vec());
                                statement = Statement::default();
                            } else if let Some(end) = closing(rest, tag) {
                                if body {
                                    bodies.push(tag.to_vec());
                                    statement = Statement::default();
                                } else {
                                    let content: String =
                                        rest.iter().take(end).skip(tag.len()).collect();
                                    if !statement.keeps(&content, "") {
                                        hide(&mut out, at + tag.len(), at + end);
                                    }
                                    step = end + tag.len();
                                }
                            } else if statement.values || statement.password {
                                hide(&mut out, at + tag.len(), chars.len());
                            } else {
                                statement = Statement::default();
                            }
                        }
                    }
                    '(' if matches!(statement.first.as_str(), "select" | "call" | "perform") => {
                        statement.values = true;
                    }
                    ';' => {
                        let rows = statement.copy_stdin;
                        statement = Statement::default();
                        if rows {
                            at = hide_rows(chars, at + 1, &mut out);
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            Inside::LineComment => {
                if c == '\n' {
                    inside = Inside::Code;
                } else {
                    hide(&mut out, at, at + 1);
                }
            }
            Inside::BlockComment => {
                if c == '*' && next == Some('/') {
                    inside = Inside::Code;
                    step = 2;
                } else {
                    hide(&mut out, at, at + 1);
                }
            }
            Inside::Quote(quote, from) => {
                if backslash && c == '\\' {
                    step = 2;
                } else if c == quote {
                    inside = Inside::Code;
                    let content: String = chars.iter().take(at).skip(from).collect();
                    let mut before: Vec<char> = chars
                        .get(..from - 1)
                        .unwrap_or_default()
                        .iter()
                        .rev()
                        .skip_while(|c| c.is_whitespace())
                        .take(8)
                        .copied()
                        .collect();
                    before.reverse();
                    let before: String = before.iter().collect::<String>().to_ascii_lowercase();
                    // A name in quotes after `default` is a function when
                    // `(` or `.` follows.
                    let value_of_column =
                        before.ends_with("default") && !matches!(next, Some('(' | '.'));
                    let keep = match quote {
                        '\'' => statement.keeps(&content, &before),
                        // Names of things, unless given to something.
                        '"' => {
                            statement.policy
                                || !(before.ends_with('=') || statement.password || value_of_column)
                        }
                        _ => true,
                    };
                    if !keep {
                        hide(&mut out, from, at);
                    }
                }
            }
        }
        // A statement of data hides all it says, comments too.
        if statement.values && !(inside == Inside::Code && c == ';') {
            hide(&mut out, at, at + step);
        }
        fresh = c == '\n' || (fresh && c.is_whitespace());
        at += step;
    }
    // A text that never ends hides all that follows.
    if let Inside::Quote(_, from) = inside {
        hide(&mut out, from, chars.len());
    }
    out
}

/// `$$` or `$name$` at the start of `rest`.
fn dollar_tag(rest: &[char]) -> Option<&[char]> {
    let name = rest
        .iter()
        .skip(1)
        .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
        .count();
    (rest.get(name + 1) == Some(&'$')).then(|| rest.get(..name + 2))?
}

/// Where the closing `tag` starts, after the opening one.
fn closing(rest: &[char], tag: &[char]) -> Option<usize> {
    (tag.len()..rest.len()).find(|at| rest.get(*at..*at + tag.len()) == Some(tag))
}

/// A line such as `\set name value` or `\copy t from stdin`, and where the
/// reading goes on after it.
fn command(chars: &[char], from: usize, out: &mut [bool]) -> usize {
    let end = line_end(chars, from);
    let line: String = chars.iter().take(end).skip(from).collect();
    let mut words = line.split_whitespace();
    let command = words.next().unwrap_or_default().to_ascii_lowercase();
    if command == "\\set" {
        let name = words.next().unwrap_or_default();
        let kept = line.find(name).map_or(0, |at| at + name.len());
        let kept = line.get(..kept).unwrap_or_default().chars().count();
        for flag in out.iter_mut().take(end).skip(from + kept) {
            *flag = true;
        }
    }
    if command == "\\copy" && line.to_ascii_lowercase().contains("stdin") {
        return hide_rows(chars, end, out);
    }
    end
}

fn line_end(chars: &[char], from: usize) -> usize {
    chars
        .iter()
        .skip(from)
        .position(|c| *c == '\n')
        .map_or(chars.len(), |n| from + n)
}

/// Hides the rows that follow `COPY ... FROM stdin`, up to the line `\.`, and
/// says where they end.
fn hide_rows(chars: &[char], from: usize, out: &mut [bool]) -> usize {
    // The rest of the line of the statement itself is not a row.
    let mut at = line_end(chars, from);
    while at < chars.len() {
        at += 1;
        let end = line_end(chars, at);
        if chars.get(at..end) == Some(&['\\', '.']) {
            return end;
        }
        for flag in out.iter_mut().take(end).skip(at) {
            *flag = true;
        }
        at = end;
    }
    chars.len()
}

/// Words that only a line of column names holds.
const COLUMNS: [&str; 16] = [
    "id",
    "name",
    "email",
    "user",
    "username",
    "password",
    "nome",
    "senha",
    "phone",
    "city",
    "role",
    "date",
    "created_at",
    "address",
    "total",
    "status",
];

/// A sheet of data: the names of the columns stay, the rows do not.
pub fn sheet(text: &str) -> String {
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).lines();
    let mut out = String::new();
    if let Some(first) = lines.next() {
        let fields: Vec<String> = first
            .split([',', ';', '\t'])
            .map(|f| f.trim().trim_matches('"').to_ascii_lowercase())
            .collect();
        // Shown only when it can hardly be a row: a known column among
        // words with no digit and no address.
        let names = !first.contains('\r')
            && fields.iter().any(|f| COLUMNS.contains(&f.as_str()))
            && fields.iter().all(|f| {
                f.chars()
                    .all(|c| c.is_ascii_alphabetic() || " _-".contains(c))
            });
        out.push_str(if names { first } else { VALUE });
        out.push('\n');
    }
    for _ in lines {
        out.push_str(VALUE);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_their_names_and_no_value() {
        let text = "# old: hunter2\nDATABASE_URL=postgres://u:hunter2@db.example.com/x\n\
                    export API_KEY='hunter2'\n\n[server]\nKEY=\"first hunter2\nsecond hunter2==\n\"\n\
                    hunter2==\nmachine example.com password hunter2\n\
                    password: hunter2\n-----BEGIN KEY-----\nhunter2=1\n-----END KEY-----\nPORT=8080";
        let shown = settings(text);
        assert!(!shown.contains("hunter2"), "{shown}");
        for kept in [
            "DATABASE_URL=…",
            "export API_KEY=…",
            "KEY=…",
            "password:…",
            "PORT=…",
        ] {
            assert!(shown.contains(kept), "{kept} in {shown}");
        }
        assert_eq!(shown.lines().count(), text.lines().count());
    }

    #[test]
    fn a_value_written_in_an_unusual_way_is_still_hidden() {
        // Each of these once let a value through.
        for text in [
            "api_keys = [\n  \"aHVudGVyMg==\",\n  \"aHVudGVyMi1wcm9k=\"\n]\n",
            "tokens:\n  - aHVudGVyMg== # prod\n",
            "api_keys = {\n  \"hunter2-9f8a7b\" = \"billing\"\n}\n",
            "passwords:\n  - hunter2:Xy\n",
            "extra: |\n  Hunter2:prod\n  admin: hunter2\nafter: 1\n",
            "script = <<EOT\nhunter2=1\nEOT\n",
            "CREDS=\"{\\\"user\\\":\\\"bot\\\",\nhunter2: x}\"\n",
        ] {
            let shown = settings(text);
            for part in ["hunter2", "Hunter2", "aHVudGVy"] {
                assert!(!shown.contains(part), "{text} -> {shown}");
            }
            assert_eq!(shown.lines().count(), text.lines().count());
        }
        assert!(settings("extra: |\n  x\nafter: 1\n").contains("after:…"));
    }

    #[test]
    fn queries_keep_how_the_base_is_made() {
        let structure = "create table clients (id int, email text, role text default 'user');\n\
                         alter table clients enable row level security;\n\
                         create policy own on clients for update using (auth.uid() = id);\n\
                         create policy team on \"public\".\"clients\" using (bucket_id = 'avatars');\n\
                         grant select on clients to anon;\n\
                         create function f() returns text security definer set search_path = ''\n\
                         as $$ begin return auth.jwt() ->> 'tenant'; end $$ language plpgsql;\n";
        assert_eq!(queries(structure), structure);

        // Bodies over several lines, one after another, and those of MySQL.
        for structure in [
            "create function a() returns int language sql as $$\n  select 1\n$$;\n\
             create policy p on t using (true);\n\
             create function b() returns int language sql as $function$\n  select 2\n$function$;\n",
            "DELIMITER $$\nCREATE PROCEDURE p() BEGIN\n  SELECT id FROM t;\nEND$$\nDELIMITER ;\n",
            "create table \"t\" (\"id\" uuid default \"extensions\".\"uuid\"());\n\
             grant all on table \"t\" to \"anon\";\n",
        ] {
            assert_eq!(queries(structure), structure);
        }
    }

    #[test]
    fn queries_keep_no_value() {
        // Most of these once let a value through.
        for data in [
            "insert into clients (email, password)\nvalues ('ana@example.com', 'hunter2; x'),\n('r', 'hunter2');",
            "update clients set password = 'hunter2' where email = 'ana@example.com';",
            "select add_user('ana', 'hunter2');",
            "with x as (select 1) insert into clients values (7, 'it''s hunter2');",
            "insert into t (a) select 'hunter2';",
            "insert into p values ('C:\\', 'hunter2');",
            "insert into p values ('a\\'; hunter2');",
            "do $$ begin insert into clients values ('hunter2'); end $$;\ninsert into t values ('hunter2');",
            "copy clients (email, password) from stdin;\nana@example.com\thunter2\n\\.\ncreate table a (b int);",
            "CREATE USER app WITH PASSWORD 'hunter2';\nALTER ROLE app LOGIN PASSWORD 'SCRAM$4096:hunter2';",
            "CREATE USER 'app'@'%' IDENTIFIED BY 'hunter2';\nSET PASSWORD FOR 'app'@'x' = \"hunter2\";",
            "CREATE TRIGGER h AFTER INSERT ON o EXECUTE FUNCTION http_request('https://example.com', '{\"k\":\"hunter2\"}');",
            "ALTER DATABASE postgres SET \"app.settings.key\" TO 'hunter2';",
            "SET @admin_password = 'hunter2';\nSET @other = \"hunter2\";",
            "# seed data\nINSERT INTO users VALUES ('ana@example.com', 'hunter2');",
            "INSERT INTO r VALUES (1);\n# the admin's account\nINSERT INTO users VALUES ('a', 'hunter2');",
            "-- insert into users values ('ana@example.com', 'hunter2');\n/* hunter2 */",
            "\\set ON_ERROR_STOP on\n\\set pw hunter2\nINSERT INTO users VALUES ('a', 'hunter2');",
            "\\copy users (email, password) from stdin csv\nana@example.com,hunter2\n\\.",
            "DELIMITER $$\nDROP PROCEDURE IF EXISTS p$$\nEND$$\nDELIMITER ;\nINSERT INTO u VALUES ('hunter2');",
            "SET IDENTITY_INSERT users ON\nINSERT INTO users (p) VALUES ('hunter2')\nGO",
            "do $$\ndeclare\n  pw text := 'hunter2';\nbegin\n  insert into u (p) values (pw);\nend $$;",
            "do $$ begin execute 'alter role app password ''hunter2'''; end $$;",
            "create table s (id int, api_key text default 'hunter2');",
            "create table seed as select 'ana@example.com' as email, 'hunter2' as password;",
            "create view v as select * from users where email = 'ana@example.com';",
            "CREATE USER MAPPING FOR p SERVER r OPTIONS (user 'app', password 'hunter2');",
            "CREATE SUBSCRIPTION s CONNECTION 'host=db.example.com password=hunter2' PUBLICATION p;",
            "INSERT INTO users (password) VALUE ('hunter2');",
            "select 'hunter2' as token;\ninsert into t values ($$hunter2$$);",
            "create policy p on t using (true); alter role a password 'hunter2';",
            "insert into t values ('hunter2\nmore hunter2\n",
            "insert into posts (body) values ($$first\nhunter2\n$$);",
            "insert into posts values ($$never ends\nhunter2",
            "create table s (k text default \"hunter2\");",
        ] {
            let shown = queries(data);
            assert!(
                !shown.contains("hunter2") && !shown.contains("@example.com"),
                "{data}\n->\n{shown}"
            );
            assert_eq!(shown.lines().count(), data.lines().count(), "{data}");
        }
        let shown = queries("insert into clients (email, password)\nvalues ('a', 'b');");
        assert!(
            shown.starts_with("insert into clients (email, password)\nvalues"),
            "{shown}"
        );
    }

    #[test]
    fn a_large_file_is_read_in_little_time() {
        let text =
            "insert into t values ('hunter2', \"b\");\ncreate table a (b text);\n".repeat(16_000);
        let start = std::time::Instant::now();
        assert!(!queries(&text).contains("hunter2"));
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }

    #[test]
    fn a_sheet_keeps_the_names_of_its_columns_and_no_row() {
        assert_eq!(sheet("name,email\nAna,a@example.com\n"), "name,email\n…\n");
        for rows in [
            "1,a@example.com\n2,b\n",
            "admin,hunter2\nbob,hunter3\n",
            "\u{feff}1,Ana Silva,hunter2\n",
            "user,password\radmin,hunter2\r",
        ] {
            let shown = sheet(rows);
            assert!(
                !shown.contains("hunter2") && !shown.contains("Ana"),
                "{shown}"
            );
        }
    }
}
