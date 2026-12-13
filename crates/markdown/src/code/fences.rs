//! The fenced code blocks of a note: their labels, closing lines and HackMD line numbers.
//!
//! Ported from HackDesk's `code-fences.ts`. HackDesk reads the blocks from CodeMirror's syntax
//! tree; here they come from pulldown-cmark, which follows the same CommonMark rules.

use super::languages::{Numbering, fence_label, parse_fence_info};
use crate::hfm::FENCE_OPEN;
use crate::line_ranges;
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use std::collections::BTreeMap;

/// One fenced code block. Line numbers count from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeFence {
    pub start_line: usize,
    pub end_line: usize,
    /// The last line is a closing fence.
    pub closed: bool,
    /// What the block's header shows: `JavaScript`, `mermaid`, or empty.
    pub label: String,
    /// Display numbers for the content lines, when the fence asks for HackMD line numbers.
    pub numbering: Option<LineNumbers>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineNumbers {
    /// The first content line's number.
    pub first: u64,
    /// Digits in the largest number, so the gutter fits it.
    pub width: usize,
}

/// What a line of a fence is in the block's panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineRole {
    Header,
    Footer,
    Content { last: bool, number: Option<u64> },
}

/// Every fenced code block in the note, keyed by its opening line. Numbering needs the whole note:
/// `=+` continues from the previous numbered block anywhere above it, not only an adjacent one.
///
/// ```
/// use hackdesk_markdown::code::code_fences;
/// let fences = code_fences("```js=\na\n```\n```py=+\nb\n```");
/// assert_eq!(fences[&4].numbering.unwrap().first, 2);
/// ```
pub fn code_fences(text: &str) -> BTreeMap<usize, CodeFence> {
    let lines = line_ranges(text);
    let line_of = |offset: usize| lines.partition_point(|r| r.end < offset);
    let mut fences = BTreeMap::new();
    let mut next_number = 1;

    for (event, range) in Parser::new(text).into_offset_iter() {
        let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) = event else {
            continue;
        };
        let start = line_of(range.start);
        let end = line_of(range.end.saturating_sub(1).max(range.start));
        let start_text = &text[lines[start].clone()];
        let end_text = text[lines[end].clone()].trim();
        let info = match FENCE_OPEN.captures(start_text.trim_start()) {
            Ok(Some(found)) => {
                format!(
                    "{}{}",
                    found.get(2).map_or("", |m| m.as_str()),
                    found.get(3).map_or("", |m| m.as_str())
                )
            }
            _ => String::new(),
        };
        let is_closer = end_text.len() >= 3
            && (end_text.bytes().all(|b| b == b'`') || end_text.bytes().all(|b| b == b'~'));
        let closed = end > start && is_closer;
        let content_lines = (end - start - usize::from(closed)) as u64;

        let numbering = parse_fence_info(&info).numbering.map(|numbering| {
            let first = match numbering {
                Numbering::Start(n) => n,
                Numbering::Continue => next_number,
            };
            next_number = first + content_lines;
            LineNumbers { first, width: (first + content_lines.saturating_sub(1)).to_string().len() }
        });
        fences.insert(
            start + 1,
            CodeFence {
                start_line: start + 1,
                end_line: end + 1,
                closed,
                label: fence_label(&info),
                numbering,
            },
        );
    }
    fences
}

/// Every line that belongs to a fence, opener and closer included.
pub fn code_fence_lines<'a>(
    fences: impl IntoIterator<Item = &'a CodeFence>,
) -> std::collections::BTreeSet<usize> {
    fences.into_iter().flat_map(|f| f.start_line..=f.end_line).collect()
}

impl CodeFence {
    /// What `line` is in this block: its opener, its closer, or a content line with its number.
    pub fn line_role(&self, line: usize) -> LineRole {
        if line == self.start_line {
            return LineRole::Header;
        }
        if self.closed && line == self.end_line {
            return LineRole::Footer;
        }
        LineRole::Content {
            last: line == self.end_line,
            number: self.numbering.map(|n| n.first + (line - self.start_line - 1) as u64),
        }
    }
}
