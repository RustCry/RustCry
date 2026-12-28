//! The box where commands are typed: several lines, and nothing typed is lost.

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    text::Span,
};

/// The text being typed and where the cursor is in it.
#[derive(Default)]
pub struct Editor {
    text: Vec<char>,
    cursor: usize,
    /// What the last cut took, to put back.
    cut: Vec<char>,
}

/// The box as rows of a given width, with the row and column of the cursor.
pub struct Laid {
    pub rows: Vec<String>,
    pub cursor: (usize, usize),
}

impl Editor {
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces everything, with the cursor at the end.
    pub fn set(&mut self, text: &str) {
        self.text = text.chars().collect();
        self.cursor = self.text.len();
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, safe(c));
        self.cursor += 1;
    }

    /// Text from the clipboard. Line breaks are kept and never run anything.
    pub fn paste(&mut self, text: &str) {
        // Terminals send a pasted line break as a carriage return. The one at
        // the end of what was copied would only leave an empty line.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for c in text.trim_end_matches('\n').chars() {
            self.insert(c);
        }
    }

    /// Takes out the character before the cursor.
    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.text.remove(self.cursor);
        }
    }

    /// Takes out the character under the cursor.
    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.text.len());
    }

    fn word_start(&self) -> usize {
        let mut at = self.cursor;
        while at > 0 && self.text.get(at - 1).is_some_and(|c| c.is_whitespace()) {
            at -= 1;
        }
        while at > 0 && self.text.get(at - 1).is_some_and(|c| !c.is_whitespace()) {
            at -= 1;
        }
        at
    }

    pub fn word_left(&mut self) {
        self.cursor = self.word_start();
    }

    pub fn word_right(&mut self) {
        let end = self.text.len();
        let mut at = self.cursor;
        while at < end && self.text.get(at).is_some_and(|c| c.is_whitespace()) {
            at += 1;
        }
        while at < end && self.text.get(at).is_some_and(|c| !c.is_whitespace()) {
            at += 1;
        }
        self.cursor = at;
    }

    fn line_start(&self) -> usize {
        self.text
            .iter()
            .take(self.cursor)
            .rposition(|c| *c == '\n')
            .map_or(0, |at| at + 1)
    }

    fn line_end(&self) -> usize {
        self.text
            .iter()
            .skip(self.cursor)
            .position(|c| *c == '\n')
            .map_or(self.text.len(), |at| self.cursor + at)
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end();
    }

    /// One row up as shown in a box of this width, keeping the column. False
    /// when already on the first one.
    pub fn up(&mut self, width: usize) -> bool {
        self.vertical(width, true)
    }

    /// One row down. False when already on the last one.
    pub fn down(&mut self, width: usize) -> bool {
        self.vertical(width, false)
    }

    fn vertical(&mut self, width: usize, up: bool) -> bool {
        let places = self.places(width);
        let Some(&(row, column)) = places.get(self.cursor) else {
            return false;
        };
        let target = if up {
            row.checked_sub(1)
        } else {
            Some(row + 1)
        };
        let found = target.and_then(|target| {
            // The place on that row closest to the column, from the left.
            places
                .iter()
                .enumerate()
                .filter(|(_, (r, c))| *r == target && *c <= column)
                .map(|(at, _)| at)
                .next_back()
        });
        if let Some(at) = found {
            self.cursor = at;
        }
        found.is_some()
    }

    fn cut(&mut self, from: usize, to: usize) {
        if from < to {
            self.cut = self.text.drain(from..to).collect();
            self.cursor = from;
        }
    }

    pub fn cut_word(&mut self) {
        self.cut(self.word_start(), self.cursor);
    }

    pub fn cut_to_start(&mut self) {
        self.cut(self.line_start(), self.cursor);
    }

    pub fn cut_to_end(&mut self) {
        self.cut(self.cursor, self.line_end());
    }

    pub fn put_back(&mut self) {
        for c in self.cut.clone() {
            self.insert(c);
        }
    }

    /// Whether the text before the cursor ends with the sign that asks for a new
    /// line, which is then taken out.
    pub fn take_line_sign(&mut self) -> bool {
        let signed = self.cursor > 0 && self.text.get(self.cursor - 1) == Some(&'\\');
        if signed {
            self.backspace();
        }
        signed
    }

    /// The row and column where the cursor would be before each character and
    /// after the last one.
    fn places(&self, width: usize) -> Vec<(usize, usize)> {
        // One column stays free for the cursor at the end of a full row.
        let width = width.saturating_sub(1).max(2);
        let (mut row, mut used) = (0, 0);
        let mut places = Vec::with_capacity(self.text.len() + 1);
        for c in &self.text {
            let takes = if *c == '\n' { 0 } else { columns(*c) };
            if used + takes > width {
                (row, used) = (row + 1, 0);
            }
            places.push((row, used));
            if *c == '\n' {
                (row, used) = (row + 1, 0);
            } else {
                used += takes;
            }
        }
        places.push((row, used));
        places
    }

    /// Writes, cuts or moves for one key. False when the key means nothing to
    /// the box: an arrow past the first or last row, for one.
    pub fn key(&mut self, key: KeyEvent, width: usize) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            // Many terminals send Ctrl-H for the Backspace key.
            KeyCode::Char('h') if control && alt => self.cut_word(),
            KeyCode::Char('h') if control => self.backspace(),
            KeyCode::Char('w') if control => self.cut_word(),
            KeyCode::Char('u') if control => self.cut_to_start(),
            KeyCode::Char('k') if control => self.cut_to_end(),
            KeyCode::Char('y') if control => self.put_back(),
            KeyCode::Char('a') if control => self.home(),
            KeyCode::Char('e') if control => self.end(),
            KeyCode::Char('d') if control => self.delete(),
            KeyCode::Char('j') if control => self.insert('\n'),
            KeyCode::Char('b') if alt => self.word_left(),
            KeyCode::Char('f') if alt => self.word_right(),
            KeyCode::Char(c) if !control && !alt => self.insert(c),
            KeyCode::Backspace if control || alt => self.cut_word(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            KeyCode::Left if control => self.word_left(),
            KeyCode::Right if control => self.word_right(),
            KeyCode::Left => self.left(),
            KeyCode::Right => self.right(),
            KeyCode::Home => self.home(),
            KeyCode::End => self.end(),
            KeyCode::Up => return self.up(width),
            KeyCode::Down => return self.down(width),
            _ => return false,
        }
        true
    }

    /// Breaks the text to the width, by what each character takes on screen.
    pub fn laid(&self, width: usize) -> Laid {
        let places = self.places(width);
        let last = places.last().map_or(0, |(row, _)| *row);
        let mut rows = vec![String::new(); last + 1];
        for (c, (row, _)) in self.text.iter().zip(&places) {
            if let Some(line) = rows.get_mut(*row).filter(|_| *c != '\n') {
                line.push(*c);
            }
        }
        let cursor = places.get(self.cursor).copied().unwrap_or_default();
        Laid { rows, cursor }
    }

    /// Whether the cursor is after everything typed.
    pub fn at_end(&self) -> bool {
        self.cursor == self.text.len()
    }
}

/// How many columns a character takes.
fn columns(c: char) -> usize {
    Span::raw(c.to_string()).width()
}

/// Only what can be shown goes in: nothing typed or pasted commands the
/// terminal or hides what a line says.
fn safe(c: char) -> char {
    let text = c.to_string();
    if c == '\n' || rustcry_core::text::sanitize(&text) == text {
        c
    } else {
        ' '
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Editor {
        let mut editor = Editor::default();
        editor.paste(text);
        editor
    }

    #[test]
    fn words_and_lines_are_cut_and_put_back() {
        let mut editor = typed("/note one two");
        editor.cut_word();
        assert_eq!(editor.text(), "/note one ");
        editor.put_back();
        assert_eq!(editor.text(), "/note one two");
        editor.home();
        editor.word_right();
        editor.cut_to_end();
        assert_eq!(editor.text(), "/note");
        editor.cut_to_start();
        assert!(editor.is_empty());
        editor.backspace();
        editor.delete();
        editor.cut_word();
        assert!(editor.is_empty());
    }

    #[test]
    fn up_and_down_keep_the_column_and_say_when_there_is_no_line() {
        let mut editor = typed("abcd\nef\nghij");
        assert!(editor.up(40));
        assert!(editor.up(40));
        assert!(!editor.up(40));
        editor.insert('X');
        assert_eq!(editor.text(), "abXcd\nef\nghij");
        assert!(editor.down(40));
        assert!(editor.down(40));
        assert!(!editor.down(40));
        // A long line is moved through row by row, as it is shown.
        let mut long = typed("abcdefgh");
        assert!(long.up(5));
        assert!(!long.up(5));
        long.insert('X');
        assert_eq!(long.text(), "abcXdefgh");
    }

    #[test]
    fn rows_follow_what_each_character_takes() {
        let laid = typed("界界界").laid(6);
        assert_eq!(laid.rows, ["界界", "界"]);
        assert_eq!(laid.cursor, (1, 2));
        let mut editor = typed("ab\ncd");
        editor.home();
        assert_eq!(editor.laid(20).cursor, (1, 0));
        assert_eq!(typed("").laid(0).rows, [""]);
    }

    #[test]
    fn pasted_text_keeps_its_lines_and_nothing_else_that_commands() {
        assert_eq!(typed("a\r\nb\rc\u{1b}[2J\u{202e}").text(), "a\nb\nc [2J ");
    }
}
