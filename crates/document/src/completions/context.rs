//! What a source needs to know about the cursor's place in the note.

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use std::ops::Range;

/// The cursor's line, split at the cursor.
pub(crate) struct Around<'a> {
    /// Counting from 1.
    pub number: usize,
    pub start: usize,
    pub end: usize,
    pub text: &'a str,
    pub before: &'a str,
    pub after: &'a str,
}

pub(crate) fn around(text: &str, pos: usize) -> Around<'_> {
    let start = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    let end = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
    Around {
        number: text[..pos].matches('\n').count() + 1,
        start,
        end,
        text: &text[start..end],
        before: &text[start..pos],
        after: &text[pos..end],
    }
}

/// The text of line `number`, counting from 1.
pub(crate) fn line(text: &str, number: usize) -> Option<&str> {
    text.split('\n').nth(number.checked_sub(1)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Code {
    Inline,
    Fenced,
    Indented,
}

/// Code spans and blocks, as byte ranges. A block ends at the end of its last line.
pub(crate) fn code_ranges(text: &str) -> Vec<(Range<usize>, Code)> {
    Parser::new(text)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Code(_) => Some((range, Code::Inline)),
            Event::Start(Tag::CodeBlock(kind)) => {
                let end = if text[..range.end].ends_with('\n') { range.end - 1 } else { range.end };
                let code =
                    if matches!(kind, CodeBlockKind::Fenced(_)) { Code::Fenced } else { Code::Indented };
                Some((range.start..end, code))
            }
            _ => None,
        })
        .collect()
}

/// The code that holds the text just before `pos`.
pub(crate) fn code_at(text: &str, pos: usize) -> Option<(Range<usize>, Code)> {
    code_ranges(text).into_iter().find(|(r, _)| r.start < pos && pos <= r.end)
}

/// Inside YAML front matter: after a `---` first line, up to the end of its closing line.
pub(crate) fn in_front_matter(text: &str, pos: usize) -> bool {
    if !text.starts_with("---") {
        return false;
    }
    let mut end = text.find('\n').unwrap_or(text.len());
    while end < text.len() {
        let start = end + 1;
        end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let line = &text[start..end];
        let marker = line.strip_prefix("---").or_else(|| line.strip_prefix("..."));
        if marker.is_some_and(|rest| rest.trim().is_empty()) {
            return pos <= end;
        }
    }
    false
}

/// Links are not completed, nor embeds shown, inside code or front matter.
pub(crate) fn in_code_or_front_matter(text: &str, pos: usize) -> bool {
    code_at(text, pos).is_some() || in_front_matter(text, pos)
}

/// Inside a code block; inline code does not count.
pub(crate) fn in_code_block(text: &str, pos: usize) -> bool {
    code_at(text, pos).is_some_and(|(_, code)| code != Code::Inline)
}

/// The leading part of `s` whose characters all pass `keep`.
pub(crate) fn take_while(s: &str, keep: impl Fn(char) -> bool) -> &str {
    &s[..s.find(|c| !keep(c)).unwrap_or(s.len())]
}

/// A word character as JavaScript's `\w` reads it: ASCII letters, digits and `_`.
pub(crate) fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
