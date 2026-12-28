//! Where a result is, in a way that survives lines added elsewhere.
//!
//! A line is told by what it says, not by its number. Only keyed fingerprints
//! leave here: the lines may hold the very secret that was found.

use rustcry_core::{finding::Anchor, text::hex};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Lines with something on them, on each side, taken as the code around a line.
const AROUND: usize = 3;

/// A file ready to say where its lines are.
pub(crate) struct Lines<'a> {
    /// Each line with its indentation and without what trails it. Spaces inside
    /// are kept: in a text they mean something.
    lines: Vec<&'a [u8]>,
    /// Which one of its equals each line is, and how many there are.
    twins: Vec<(u32, u32)>,
}

impl<'a> Lines<'a> {
    pub(crate) fn of(content: &'a [u8]) -> Self {
        let lines: Vec<&[u8]> = content
            .split(|b| *b == b'\n')
            .map(<[u8]>::trim_ascii_end)
            .collect();
        let mut total: BTreeMap<&[u8], u32> = BTreeMap::new();
        let ordinals: Vec<u32> = lines
            .iter()
            .map(|line| {
                let seen = total.entry(line.trim_ascii_start()).or_default();
                *seen += 1;
                *seen
            })
            .collect();
        let twins = lines
            .iter()
            .zip(ordinals)
            .map(|(line, ordinal)| {
                let equals = total.get(line.trim_ascii_start()).copied();
                (ordinal, equals.unwrap_or(1))
            })
            .collect();
        Self { lines, twins }
    }

    /// A keyed fingerprint of the lines from `first` to `last`, counted from 1,
    /// to tell whether a block is as it was.
    pub(crate) fn block(&self, first: u32, last: u32, key: &[u8]) -> String {
        let from = usize::try_from(first)
            .unwrap_or(usize::MAX)
            .saturating_sub(1);
        let to = usize::try_from(last).unwrap_or(usize::MAX);
        let lines: Vec<&[u8]> = self.lines.iter().take(to).skip(from).copied().collect();
        hex(&keyed(key, b"block", &lines))
            .chars()
            .take(32)
            .collect()
    }

    /// The anchor of a line, counted from 1. An empty line has none.
    pub(crate) fn anchor(&self, line: u32, key: &[u8]) -> Option<Anchor> {
        let at = usize::try_from(line).ok()?.checked_sub(1)?;
        // The name ignores indentation, so that indenting again keeps it; the
        // code around keeps it, so that a decision is looked at again.
        let text = self.lines.get(at)?.trim_ascii_start();
        if text.is_empty() {
            return None;
        }
        let (ordinal, total) = *self.twins.get(at)?;

        let place = keyed(key, b"place", &[text, &ordinal.to_le_bytes()]);
        let number = place
            .iter()
            .take(8)
            .fold(0_u64, |n, byte| n << 8 | u64::from(*byte));
        // Below zero, so that it is never taken for a line number.
        let place = -i64::try_from(number >> 1).unwrap_or(i64::MAX - 1) - 1;

        let filled = |l: &&&[u8]| !l.is_empty();
        let (before, after) = self.lines.split_at_checked(at)?;
        let mut around: Vec<&[u8]> = before
            .iter()
            .rev()
            .filter(filled)
            .take(AROUND)
            .copied()
            .collect();
        around.reverse();
        around.extend(after.iter().filter(filled).take(AROUND + 1).copied());
        // A copy of the line appearing elsewhere makes it ambiguous which one
        // was meant, so that changes it too.
        let count = total.to_le_bytes();
        around.push(&count);
        let around = hex(&keyed(key, b"around", &around))
            .chars()
            .take(32)
            .collect();
        Some(Anchor { place, around })
    }
}

fn keyed(key: &[u8], what: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut hasher = Sha256::new();
    for part in [key, what].iter().chain(parts) {
        // Each part with its length, so that no two lists read the same.
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher.finalize().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(content: &str, line: u32) -> Anchor {
        Lines::of(content.as_bytes()).anchor(line, b"k").unwrap()
    }

    #[test]
    fn an_anchor_follows_the_line_and_the_code_around_it() {
        let code = "a\nb\nc\nd\neval(x)\ne\nf\ng\nh\n";
        let first = at(code, 5);
        assert!(first.place < 0);

        // Moved down: the same.
        assert_eq!(at(&format!("new\n\n{code}"), 7), first);
        // Indented again: the same line, to be looked at again.
        let indented = at(&code.replace("eval(x)", "    eval(x)"), 5);
        assert_eq!(indented.place, first.place);
        assert_ne!(indented.around, first.around);
        // Spaces inside a line can be part of a text.
        assert_ne!(
            at(&code.replace("eval(x)", "eval( x)"), 5).place,
            first.place
        );
        // Changed far away: the same.
        assert_eq!(at(&code.replace('h', "other"), 5), first);
        // Changed near it: the same line, in other code.
        let near = at(&code.replace('d', "other"), 5);
        assert_eq!(near.place, first.place);
        assert_ne!(near.around, first.around);
        // The line itself changed: another place.
        assert_ne!(
            at(&code.replace("eval(x)", "eval(y)"), 5).place,
            first.place
        );
        // A second copy is another place, and makes the first one ambiguous.
        let twice = format!("{code}eval(x)\n");
        assert_eq!(at(&twice, 5).place, first.place);
        assert_ne!(at(&twice, 5).around, first.around);
        assert_ne!(at(&twice, 10).place, first.place);
    }

    #[test]
    fn what_has_no_content_has_no_anchor_and_the_key_decides_the_rest() {
        let lines = Lines::of(b"a\n \nb");
        assert!(lines.anchor(0, b"k").is_none());
        assert!(lines.anchor(2, b"k").is_none());
        assert!(lines.anchor(9, b"k").is_none());
        assert_ne!(lines.anchor(1, b"k"), lines.anchor(1, b"other"));
    }
}
