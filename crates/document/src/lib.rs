//! The document: the Markdown source, the selection, and undo history. No GUI here.
//!
//! The source `String` is the only truth. Every edit replaces a byte range of it, so saving writes
//! back exactly what was typed. Offsets are UTF-8 byte offsets and always sit on grapheme
//! boundaries (an emoji or `é` is one step for the arrow keys).
//!
//! Undo keeps whole snapshots, as Quiet does: simple, and cheap enough for notes. Typing that
//! follows typing is merged into one undo step.

mod brackets;
pub mod completions;
pub mod images;

use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

#[derive(Debug, Default)]
pub struct Document {
    pub text: String,
    /// The selected bytes. Empty means a cursor. `reversed` puts the cursor at `start`.
    pub selection: Range<usize>,
    pub reversed: bool,
    /// Text the input method is still composing (underlined), if any.
    pub marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// True while the last edit was plain typing, so the next keystroke joins its undo step.
    typing: bool,
    /// Closing brackets that typing an opener added, by offset. Typing that closer moves over it.
    closers: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Other,
}

impl Document {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }

    pub fn cursor(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    /// Replace `range` with `new`, leave the cursor after it, and record an undo step.
    pub fn replace(&mut self, range: Range<usize>, new: &str, kind: EditKind) {
        let end = range.start + new.len();
        self.change(&[(range, new)], end..end, kind);
    }

    /// Makes `changes` as one undo step and selects `selection` (forward). Changes must not
    /// overlap; their ranges are offsets before any of them.
    pub(crate) fn change(
        &mut self,
        changes: &[(Range<usize>, &str)],
        selection: Range<usize>,
        kind: EditKind,
    ) {
        if !(kind == EditKind::Typing && self.typing) {
            self.undo.push(self.snapshot());
        }
        self.redo.clear();
        self.typing = kind == EditKind::Typing;
        let mut sorted: Vec<_> = changes.iter().collect();
        sorted.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        for (range, new) in sorted {
            self.text.replace_range(range.clone(), new);
            brackets::map_closers(&mut self.closers, range, new.len());
        }
        self.selection = selection;
        self.reversed = false;
        self.marked = None;
        self.keep_closers_on_cursor_line();
    }

    /// Type at the selection. A new line starts a new undo step.
    pub fn insert(&mut self, new: &str) {
        let kind = if new.contains('\n') { EditKind::Other } else { EditKind::Typing };
        self.replace(self.selection.clone(), new, kind);
    }

    /// Delete back. Between a bracket pair like `(|)`, delete both.
    pub fn backspace(&mut self) {
        if self.delete_bracket_pair() {
            return;
        }
        if self.selection.is_empty() {
            let start = self.previous_boundary(self.cursor());
            self.selection = start..self.cursor();
        }
        self.replace(self.selection.clone(), "", EditKind::Other);
    }

    pub fn delete(&mut self) {
        if self.selection.is_empty() {
            let end = self.next_boundary(self.cursor());
            self.selection = self.cursor()..end;
        }
        self.replace(self.selection.clone(), "", EditKind::Other);
    }

    /// Move the cursor to `offset`; with `extend`, move only the selection's moving end.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.typing = false;
        self.keep_closers_on_cursor_line_at(offset);
        if !extend {
            self.selection = offset..offset;
            self.reversed = false;
            return;
        }
        let anchor = if self.reversed { self.selection.end } else { self.selection.start };
        self.reversed = offset < anchor;
        self.selection = anchor.min(offset)..anchor.max(offset);
    }

    pub fn left(&mut self, extend: bool) {
        let to = if !extend && !self.selection.is_empty() {
            self.selection.start
        } else {
            self.previous_boundary(self.cursor())
        };
        self.move_to(to, extend);
    }

    pub fn right(&mut self, extend: bool) {
        let to = if !extend && !self.selection.is_empty() {
            self.selection.end
        } else {
            self.next_boundary(self.cursor())
        };
        self.move_to(to, extend);
    }

    /// Start and end of the source line holding the cursor.
    pub fn line_bounds(&self, offset: usize) -> Range<usize> {
        let start = self.text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[offset..].find('\n').map_or(self.text.len(), |i| offset + i);
        start..end
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.text.len();
        self.reversed = false;
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), selection: self.selection.clone() }
    }

    fn restore(&mut self, s: Snapshot) {
        self.closers.clear();
        self.text = s.text;
        self.selection = s.selection;
        self.reversed = false;
        self.marked = None;
        self.typing = false;
    }

    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    }

    pub fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..].graphemes(true).next().map_or(offset, |g| offset + g.len())
    }

    // UTF-16 conversions: the platform's input method speaks UTF-16 offsets.

    pub fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    pub fn from_utf16(&self, utf16: usize) -> usize {
        let mut count = 0;
        for (i, ch) in self.text.char_indices() {
            if count >= utf16 {
                return i;
            }
            count += ch.len_utf16();
        }
        self.text.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_one_undo_step() {
        let mut d = Document::new("");
        for c in ["a", "b", "c"] {
            d.insert(c);
        }
        d.insert("\n");
        d.insert("d");
        assert_eq!(d.text, "abc\nd");
        d.undo();
        assert_eq!(d.text, "abc\n");
        d.undo();
        assert_eq!(d.text, "abc");
        d.undo();
        assert_eq!(d.text, "");
        d.redo();
        assert_eq!(d.text, "abc");
    }

    #[test]
    fn arrows_step_over_graphemes() {
        let mut d = Document::new("a🙂é");
        d.move_to(0, false);
        d.right(false);
        d.right(false);
        assert_eq!(d.cursor(), "a🙂".len());
        d.backspace();
        assert_eq!(d.text, "aé");
    }

    #[test]
    fn extending_a_selection_backwards() {
        let mut d = Document::new("hello");
        d.move_to(3, false);
        d.left(true);
        d.left(true);
        assert_eq!(d.selection, 1..3);
        assert!(d.reversed);
        assert_eq!(d.cursor(), 1);
        d.right(true);
        assert_eq!(d.selection, 2..3);
    }

    #[test]
    fn utf16_offsets() {
        let d = Document::new("e🙂漢");
        assert_eq!(d.to_utf16(d.text.len()), 4);
        assert_eq!(d.from_utf16(3), "e🙂".len());
    }

    #[test]
    fn line_bounds() {
        let d = Document::new("one\ntwo\n");
        assert_eq!(d.line_bounds(5), 4..7);
        assert_eq!(d.line_bounds(8), 8..8);
    }
}
