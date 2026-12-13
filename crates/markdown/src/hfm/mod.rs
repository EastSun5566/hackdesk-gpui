//! HackMD-flavoured Markdown: the syntax hackmd.io adds to CommonMark, recognized line by line.
//!
//! Ported from HackDesk's `src/components/hackmd-live-preview/hfm-*.ts`, `inline-html.ts` and
//! `inline-math.ts`. hackmd.io is the reference: the same source must mean the same thing here.
//!
//! Everything works on one line (or a list of lines) of source and returns byte ranges into it,
//! so the editor can style or hide them in place. Nothing here builds HTML.

mod blocks;
mod html;
mod images;
mod inline;
mod line;
mod math;
mod tags;

pub use blocks::{
    BlockKind, BlockRange, Closer, SpoilerOpener, alert_marker_range, block_ranges, parse_spoiler_opener,
};
pub use html::{InlineHtml, inline_html, safe_style};
pub use images::{
    Image, ImageSize, SizeUnit, image_caption, parse_html_image, parse_image_line, parse_image_size,
    parse_markdown_image,
};
pub use inline::{hidden_ranges, inline_marks};
pub(crate) use line::FENCE_OPEN;
pub use line::{LineDecorations, LineKind, line_decorations};
pub use math::{InlineMath, find_inline_math};
pub use tags::{MetadataTag, TagName, find_metadata_tags};

use fancy_regex::{Captures, Regex};
use std::ops::Range;

/// What an inline mark styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkKind {
    /// `==mark==`, `<mark>`
    Mark,
    /// `++insert++`, `<ins>`
    Insert,
    /// `H~2~O`, `<sub>`
    Subscript,
    /// `x^2^`, `<sup>`
    Superscript,
    /// `{漢字|かんじ}`
    Ruby,
    /// `[^1]`
    FootnoteRef,
    /// `[^1]:` at the start of a line
    FootnoteDef,
    /// `*[HTML]:` at the start of a line
    AbbrDef,
    /// `[id]: url`
    ReferenceDef,
    /// `[text][id]`, `![alt][id]`
    ReferenceLink,
    /// `$x$` or `$$x$$` on one line
    InlineMath,
    /// `^[note]`
    InlineFootnote,
    /// A bare `https://…` address
    Autolink,
    /// Any HTML tag
    RawHtml,
    /// `:smile:`, only for names of real emoji
    Emoji,
    /// A definition list line, `: text` or `~ text`
    DefinitionLine,
    /// `||hidden text||`
    InlineSpoiler,
    /// Options after a fence's language: `{title="demo"}`
    FenceMeta,
    /// Attributes or a title after a container's name: `:::spoiler {state="open"}`
    ContainerMeta,
    /// `<b>`, `<strong>`
    Strong,
    /// `<i>`, `<em>`
    Emphasis,
    /// `<s>`, `<del>`, `<strike>`
    Strike,
    HtmlAbbr,
    HtmlKbd,
    HtmlQ,
    HtmlSmall,
    HtmlSpan,
    HtmlSummary,
    HtmlU,
}

/// A styled byte range of a line. `style` and `title` are the only HTML attributes carried over:
/// a plain colour, and an abbreviation's expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineMark {
    pub kind: MarkKind,
    pub range: Range<usize>,
    pub style: Option<String>,
    pub title: Option<String>,
}

impl InlineMark {
    pub(crate) fn new(kind: MarkKind, range: Range<usize>) -> Self {
        Self { kind, range, style: None, title: None }
    }
}

/// What is drawn in place of hidden source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenWidget {
    /// `<br>`, drawn as a return glyph.
    LineBreak,
    /// `<summary>`, drawn as a disclosure mark.
    Disclosure,
}

/// Source hidden away from the cursor, like `**`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hidden {
    pub range: Range<usize>,
    pub widget: Option<HiddenWidget>,
}

impl Hidden {
    pub(crate) fn new(range: Range<usize>) -> Self {
        Self { range, widget: None }
    }
}

/// The fence languages hackmd.io draws as diagrams or other rich blocks.
pub const RICH_FENCE_LANGUAGES: [&str; 9] =
    ["csvpreview", "sequence", "flow", "graphviz", "mermaid", "abc", "plantuml", "vega", "fretboard"];

pub(crate) fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// Every match of `pattern` in `text`. A match the engine gives up on (too much backtracking)
/// ends the list.
pub(crate) fn captures<'t>(pattern: &'t Regex, text: &'t str) -> impl Iterator<Item = Captures<'t>> + 't {
    pattern.captures_iter(text).map_while(Result::ok)
}

/// The first match of `pattern` in `text`.
pub(crate) fn capture<'t>(pattern: &Regex, text: &'t str) -> Option<Captures<'t>> {
    pattern.captures(text).ok().flatten()
}

pub(crate) fn is_match(pattern: &Regex, text: &str) -> bool {
    pattern.is_match(text).unwrap_or(false)
}

/// Whether `range` overlaps any of `skipped`.
pub(crate) fn overlaps(range: &Range<usize>, skipped: &[Range<usize>]) -> bool {
    skipped.iter().any(|s| range.start < s.end && range.end > s.start)
}

/// Inline code spans, whose contents are literal: no HackMD mark starts inside one.
pub fn code_spans(text: &str) -> Vec<Range<usize>> {
    static CODE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| regex(r"(`+)(?!`)[\s\S]*?(?<!`)\1(?!`)"));
    captures(&CODE, text).map(|c| c.get(0).expect("the whole match").range()).collect()
}

/// The lines of `text`, without their line breaks, as an editor numbers them.
pub fn lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect()
}

#[cfg(test)]
mod tests;
