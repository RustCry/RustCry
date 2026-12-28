//! JSON with comments and trailing commas, as editors write it.

/// Removes comments and trailing commas. Text inside strings is kept. The
/// result is then parsed by `serde_json`, which limits nesting depth.
pub(crate) fn strip(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input
        .strip_prefix('\u{feff}')
        .unwrap_or(input)
        .chars()
        .peekable();
    let mut in_string = false;
    // Position of a comma that may turn out to be a trailing one.
    let mut comma: Option<usize> = None;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            // Editors end a line comment at either line break.
            '/' if chars.peek() == Some(&'/') => {
                while chars.next_if(|c| *c != '\n' && *c != '\r').is_some() {}
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
                out.push(' ');
            }
            ',' => {
                comma = Some(out.len());
                out.push(',');
            }
            '}' | ']' => {
                if let Some(at) = comma.take() {
                    out.replace_range(at..=at, " ");
                }
                out.push(c);
            }
            c => {
                if !c.is_whitespace() {
                    comma = None;
                }
                in_string = c == '"';
                out.push(c);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::{Value, json};

    fn parse(s: &str) -> Value {
        serde_json::from_str(&strip(s)).expect(s)
    }

    #[test]
    fn comments_and_trailing_commas() {
        let text = "\u{feff}{ // one\n \"a\": [1, 2, /* two */ ], \"b\": \"x // y, ]\", }";
        assert_eq!(parse(text), json!({"a": [1, 2], "b": "x // y, ]"}));
    }

    #[test]
    fn a_lone_carriage_return_ends_a_comment() {
        assert_eq!(
            parse("{//\r\"tasks\":[1],\n\"v\":2}"),
            json!({"tasks": [1], "v": 2})
        );
    }

    #[test]
    fn escaped_quote_does_not_end_the_string() {
        assert_eq!(parse(r#"{"a": "q\"//x",}"#), json!({"a": "q\"//x"}));
    }

    proptest! {
        #[test]
        fn never_panics(s in any::<String>()) {
            let _ = serde_json::from_str::<Value>(&strip(&s));
        }

        #[test]
        fn leaves_plain_json_unchanged(a in any::<String>(), n in any::<i32>()) {
            let value = json!({"a": a, "n": [n, n]});
            let text = serde_json::to_string(&value)?;
            prop_assert_eq!(parse(&text), value);
        }
    }
}
