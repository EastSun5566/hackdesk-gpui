//! Closing brackets while typing, as HackDesk's editor does with CodeMirror's `closeBrackets`:
//! typing `(` adds `)` after the cursor, typing `)` there moves over it, and Backspace between
//! `(` and `)` deletes both. `*`, `_`, `` ` ``, `'` and `"` pair the same way between non-word
//! characters, so `*word*` is quick to type and `snake_case` is left alone.
//!
//! Also ported: HackDesk's `emphasis-pairs.ts`. An emphasis mark followed by a space opens
//! nothing (`* ` starts a list item, `2 * 3` is arithmetic), so a space typed right after an
//! opener drops the closer that was added for it.

use crate::{Document, EditKind};
use std::ops::Range;

const BRACKETS: [char; 8] = ['(', '[', '{', '\'', '"', '*', '_', '`'];
/// A pair opens before these characters as well as before a space or the end of the line.
const CLOSE_BEFORE: &str = ")]}:;>";

fn closing(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '<' => '>',
        other => other,
    }
}

/// A word character as CodeMirror's categorizer reads it.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Moves tracked closers through an edit that replaced `range` with `inserted` bytes. A closer
/// that was deleted is forgotten; text inserted right at a closer pushes it along.
pub(crate) fn map_closers(closers: &mut Vec<usize>, range: &Range<usize>, inserted: usize) {
    closers.retain_mut(|p| {
        if range.contains(p) {
            return false;
        }
        if *p >= range.end {
            *p = *p - range.end + range.start + inserted;
        }
        true
    });
}

impl Document {
    fn line_bounds_at(&self, offset: usize) -> Range<usize> {
        let start = self.text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[offset..].find('\n').map_or(self.text.len(), |i| offset + i);
        start..end
    }

    pub(crate) fn keep_closers_on_cursor_line(&mut self) {
        self.keep_closers_on_cursor_line_at(self.cursor());
    }

    /// Forgets closers once the cursor leaves their line.
    pub(crate) fn keep_closers_on_cursor_line_at(&mut self, offset: usize) {
        let line = self.line_bounds_at(offset.min(self.text.len()));
        self.closers.retain(|p| line.start <= *p && *p <= line.end);
    }

    fn next_char(&self, pos: usize) -> Option<char> {
        self.text[pos..].chars().next()
    }

    fn previous_char(&self, pos: usize) -> Option<char> {
        self.text[..pos].chars().next_back()
    }

    /// Types `text` the way the keyboard does: a space after an emphasis opener, then bracket
    /// pairs, else a plain insert. IME text should use `insert`, as an editor composes it.
    pub fn type_text(&mut self, text: &str) {
        if !self.emphasis_space(text) && !self.insert_bracket(text) {
            self.insert(text);
        }
    }

    fn emphasis_space(&mut self, text: &str) -> bool {
        if text != " " || !self.selection.is_empty() {
            return false;
        }
        let pos = self.cursor();
        let line = self.line_bounds_at(pos);
        let (before, after) = (&self.text[line.start..pos], &self.text[pos..line.end]);
        let Some(mark) = before.chars().next_back().filter(|c| matches!(c, '*' | '_')) else {
            return false;
        };
        if !after.starts_with(mark) {
            return false;
        }
        // Only a closer at a word boundary is one that was added: `*|*` or `*|* more`, not `*|**`.
        if after.chars().nth(1).is_some_and(|c| !c.is_whitespace()) {
            return false;
        }
        // `**|**` is a bold pair being typed; its inner space belongs to the user.
        if before.chars().rev().nth(1) == Some(mark) {
            return false;
        }
        self.change(&[(pos..pos + 1, " ")], pos + 1..pos + 1, EditKind::Typing);
        true
    }

    fn insert_bracket(&mut self, text: &str) -> bool {
        let mut chars = text.chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            return false;
        };
        for open in BRACKETS {
            let close = closing(open);
            if typed == open {
                return if close == open { self.pair_same(open) } else { self.pair_open(open, close) };
            }
            if typed == close && self.closers.contains(&self.selection.start) {
                return self.move_over(close);
            }
        }
        false
    }

    /// Wraps the selection in `open` and `close`.
    fn wrap(&mut self, open: char, close: char) {
        let Range { start, end } = self.selection.clone();
        let reversed = self.reversed;
        let n = open.len_utf8();
        self.change(
            &[(start..start, &open.to_string()), (end..end, &close.to_string())],
            start + n..end + n,
            EditKind::Other,
        );
        self.reversed = reversed;
        self.closers.push(end + n);
    }

    fn add_pair(&mut self, open: char, close: char) {
        let pos = self.cursor();
        let n = open.len_utf8();
        self.change(&[(pos..pos, &format!("{open}{close}"))], pos + n..pos + n, EditKind::Typing);
        self.closers.push(pos + n);
    }

    fn pair_open(&mut self, open: char, close: char) -> bool {
        if !self.selection.is_empty() {
            self.wrap(open, close);
            return true;
        }
        let next = self.next_char(self.cursor());
        if next.is_none_or(|c| c.is_whitespace() || CLOSE_BEFORE.contains(c)) {
            self.add_pair(open, close);
            return true;
        }
        false
    }

    fn move_over(&mut self, close: char) -> bool {
        let pos = self.cursor();
        if !self.selection.is_empty() || self.next_char(pos) != Some(close) {
            return false;
        }
        let n = close.len_utf8();
        self.change(&[(pos..pos + n, &close.to_string())], pos + n..pos + n, EditKind::Typing);
        true
    }

    /// A mark that opens and closes with the same character, like `*` or `"`.
    fn pair_same(&mut self, mark: char) -> bool {
        if !self.selection.is_empty() {
            self.wrap(mark, mark);
            return true;
        }
        let pos = self.cursor();
        let next = self.next_char(pos);
        if next == Some(mark) {
            return self.closers.contains(&pos) && self.move_over(mark);
        }
        if next.is_none_or(|c| !is_word(c)) && self.previous_char(pos).is_none_or(|c| !is_word(c)) {
            self.add_pair(mark, mark);
            return true;
        }
        false
    }

    /// Between an opener and its closer, deletes both.
    pub(crate) fn delete_bracket_pair(&mut self) -> bool {
        let pos = self.cursor();
        if !self.selection.is_empty() {
            return false;
        }
        let (Some(before), Some(after)) = (self.previous_char(pos), self.next_char(pos)) else {
            return false;
        };
        if !BRACKETS.contains(&before) || closing(before) != after {
            return false;
        }
        let (b, a) = (before.len_utf8(), after.len_utf8());
        self.change(&[(pos - b..pos + a, "")], pos - b..pos - b, EditKind::Other);
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;

    fn typed(text: &str, keys: &str) -> String {
        let mut doc = Document::new(text);
        doc.selection = text.len()..text.len();
        for c in keys.chars() {
            doc.type_text(&c.to_string());
        }
        show(&doc)
    }

    fn show(doc: &Document) -> String {
        format!("{}|{}", &doc.text[..doc.cursor()], &doc.text[doc.cursor()..])
    }

    // emphasis-pairs.test.ts: "starts a list item with * and a space, with no closer left to delete"
    #[test]
    fn starts_a_list_item_with_no_closer_left() {
        assert_eq!(typed("", "* Item"), "* Item|");
    }

    // emphasis-pairs.test.ts: "pins the bug it fixes: without it, closeBrackets leaves a stray closer"
    #[test]
    fn without_it_a_stray_closer_is_left() {
        let mut doc = Document::new("");
        for c in "* Item".chars() {
            if !doc.insert_bracket(&c.to_string()) {
                doc.insert(&c.to_string());
            }
        }
        assert_eq!(show(&doc), "* Item|*");
    }

    // emphasis-pairs.test.ts: "still pairs * and _ around a word"
    #[test]
    fn still_pairs_marks_around_a_word() {
        let mut doc = Document::new("Some ");
        doc.selection = 5..5;
        for c in "*word".chars() {
            doc.type_text(&c.to_string());
        }
        assert_eq!(show(&doc), "Some *word|*");
        doc.type_text("*");
        assert_eq!(show(&doc), "Some *word*|");
        assert_eq!(typed("Some ", "_word"), "Some _word|_");
    }

    // emphasis-pairs.test.ts: "drops the closer for a spaced operator, in a quote and in a nested list"
    #[test]
    fn drops_the_closer_for_a_spaced_mark_in_a_quote_and_a_nested_list() {
        for (text, keys, expected) in [
            ("2 ", "* 3", "2 * 3|"),
            ("> ", "* Quoted item", "> * Quoted item|"),
            ("- Parent\n  ", "* Child", "- Parent\n  * Child|"),
            ("Snake ", "_ case", "Snake _ case|"),
        ] {
            assert_eq!(typed(text, keys), expected, "{keys}");
        }
    }

    // emphasis-pairs.test.ts: "leaves a space typed inside a bold pair or before more marks alone"
    #[test]
    fn leaves_a_space_inside_a_bold_pair_or_before_more_marks_alone() {
        let mut bold = Document::new("****");
        bold.selection = 2..2;
        bold.type_text(" ");
        assert_eq!(show(&bold), "** |**");
        let mut marks = Document::new("***");
        marks.selection = 1..1;
        marks.type_text(" ");
        assert_eq!(show(&marks), "* |**");
    }

    // Added in the port: CodeMirror's closeBrackets rules HackDesk relies on.
    #[test]
    fn pairs_brackets_moves_over_closers_and_deletes_pairs() {
        assert_eq!(typed("", "(a)"), "(a)|");
        // Before a word a bracket opens nothing.
        let mut doc = Document::new("word");
        doc.type_text("(");
        assert_eq!(show(&doc), "(|word");
        // A closer the user typed is not moved over.
        let mut typed_closer = Document::new(")");
        typed_closer.type_text(")");
        assert_eq!(show(&typed_closer), ")|)");
        // Inside a word, `_` stays single: snake_case.
        assert_eq!(typed("snake", "_case"), "snake_case|");
        let mut pair = Document::new("");
        pair.type_text("[");
        pair.backspace();
        assert_eq!(show(&pair), "|");
    }

    #[test]
    fn wraps_a_selection_and_forgets_closers_off_the_cursor_line() {
        let mut doc = Document::new("word");
        doc.selection = 0..4;
        doc.type_text("*");
        assert_eq!(doc.text, "*word*");
        assert_eq!(doc.selection, 1..5);

        let mut moved = Document::new("a\n");
        moved.selection = 1..1;
        moved.type_text("(");
        moved.move_to(moved.text.len(), false);
        moved.move_to(2, false);
        // Back on the line, the closer is no longer one that was added, so `)` is typed.
        moved.type_text(")");
        assert_eq!(show(&moved), "a()|)\n");
    }

    // Added in the port: mutation checks found these rules untested.
    #[test]
    fn forgets_a_closer_once_it_is_deleted() {
        let mut doc = Document::new(")");
        doc.selection = 0..0;
        doc.type_text("(");
        doc.delete();
        assert_eq!(show(&doc), "(|)");
        doc.type_text(")");
        assert_eq!(show(&doc), "()|)");
    }

    #[test]
    fn types_over_only_the_marks_it_added() {
        let mut doc = Document::new("*");
        doc.selection = 0..0;
        doc.type_text("*");
        assert_eq!(show(&doc), "*|*");
        let mut bold = Document::new("***");
        bold.selection = 2..2;
        bold.type_text(" ");
        assert_eq!(show(&bold), "** |*");
    }

    #[test]
    fn undo_forgets_added_closers() {
        let mut doc = Document::new("");
        doc.type_text("(");
        doc.undo();
        assert!(doc.closers.is_empty());
    }
}
