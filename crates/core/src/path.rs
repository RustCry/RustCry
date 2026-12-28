//! Paths inside an analysed project.

use serde::{Serialize, Serializer};
use std::fmt::Write as _;

/// A path relative to the project root, kept as raw bytes with `/` separators.
///
/// File names are not always valid UTF-8, and a lossy conversion would make two
/// different files look the same.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(Vec<u8>);

impl RelPath {
    /// The project root itself.
    pub fn root() -> Self {
        Self::default()
    }

    /// Builds a path from raw bytes.
    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    /// The child `name` of this directory.
    pub fn join(&self, name: &[u8]) -> Self {
        let mut bytes = self.0.clone();
        if !bytes.is_empty() {
            bytes.push(b'/');
        }
        bytes.extend_from_slice(name);
        Self(bytes)
    }

    /// The raw bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The last component.
    pub fn name(&self) -> &[u8] {
        self.0.rsplit(|b| *b == b'/').next().unwrap_or_default()
    }

    /// An unambiguous text form: valid UTF-8 is kept, a backslash becomes
    /// `\\` and every other byte becomes `\xNN`.
    pub fn escaped(&self) -> String {
        let mut out = String::with_capacity(self.0.len());
        for chunk in self.0.utf8_chunks() {
            for c in chunk.valid().chars() {
                if c == '\\' {
                    out.push('\\');
                }
                out.push(c);
            }
            for byte in chunk.invalid() {
                // Writing to a String cannot fail.
                let _ = write!(out, "\\x{byte:02x}");
            }
        }
        out
    }

    /// The form to print on a terminal.
    pub fn display(&self) -> String {
        crate::text::sanitize(&self.escaped())
    }
}

impl Serialize for RelPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.escaped())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn invalid_bytes_stay_distinct() {
        let a = RelPath::from_bytes(vec![b'f', 0xff]);
        let b = RelPath::from_bytes(vec![b'f', 0xfe]);
        assert_ne!(a.escaped(), b.escaped());
        assert_eq!(a.escaped(), "f\\xff");
    }

    proptest! {
        // Short names made of what an escape is written with: random bytes
        // would hardly ever make two that could be taken for each other.
        #[test]
        fn different_paths_have_different_text(
            a in proptest::collection::vec(proptest::sample::select(&b"a\\xf\xfe\xff"[..]), 0..6),
            b in proptest::collection::vec(proptest::sample::select(&b"a\\xf\xfe\xff"[..]), 0..6),
        ) {
            let (x, y) = (RelPath::from_bytes(a.clone()), RelPath::from_bytes(b.clone()));
            prop_assert_eq!(x.escaped() == y.escaped(), a == b);
        }
    }
}
