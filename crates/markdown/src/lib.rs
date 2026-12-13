//! Markdown analysis: what each source line is, and which source ranges are styled or hidden.
//!
//! The editor never turns Markdown into another document. It keeps the source text and asks this
//! module, after every edit, for three things:
//!
//! - `lines`: the block each source line belongs to (heading, quote, code, ...), which sets its
//!   font size and background.
//! - `spans`: inline styles over byte ranges of the source (bold, italic, link text, ...).
//! - `syntax`: byte ranges of Markdown punctuation (`**`, `# `, `](url)`, ...). [`display`] hides
//!   them on every line except the one with the cursor.
//!
//! The parser is pulldown-cmark. Its `into_offset_iter` gives each event the byte range it covers
//! in the source, which is the same approach Zed's `crates/markdown/src/parser.rs` takes.
//!
//! The rule for inline syntax is simple: for a tag such as `**bold**` or `[text](url)`, everything
//! between the tag's own range and the range of its children is syntax.

pub mod code;
pub mod display;
pub mod hfm;
pub mod index;
pub mod lists;
pub mod panels;
pub mod tables;

use hfm::{BlockKind, HiddenWidget, LineDecorations, MarkKind};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// What kind of block a source line belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Block {
    #[default]
    Paragraph,
    /// An ATX heading, `# ` to `###### `.
    Heading(u8),
    /// A line inside a fenced or indented code block.
    Code,
    /// The opening or closing line of a fenced code block (```` ```js ````).
    Fence,
}

/// Per-line facts. `quote_depth` is how many `>` the line is nested in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct LineInfo {
    pub block: Block,
    pub quote_depth: u8,
    /// The alert or container the line is in.
    pub panel: Option<Panel>,
}

impl LineInfo {
    /// Whether line `n` shows its source when the cursor is on `cursor_line`: its own line, or,
    /// for a panel's opener and closer, any line of the panel. HackDesk reveals them so.
    pub fn shows_source(&self, n: usize, cursor_line: usize) -> bool {
        n == cursor_line
            || self.panel.is_some_and(|p| {
                let n = n as u32;
                (p.first..=p.last).contains(&(cursor_line as u32)) && (n == p.opener || p.closer == Some(n))
            })
    }
}

/// An alert (`> [!NOTE]`) or container (`:::info`) block. Lines count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Panel {
    pub kind: BlockKind,
    /// `note`, `info`, …, lowercase.
    pub variant: &'static str,
    pub first: u32,
    pub last: u32,
    pub opener: u32,
    pub closer: Option<u32>,
}

/// An inline style. Several may overlap (bold inside a link).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inline {
    Strong,
    Emphasis,
    Strikethrough,
    Code,
    Link,
    /// A list marker such as `-` or `1.`; drawn in the accent colour, never hidden.
    ListMarker,
    /// HackMD's own marks, like `==mark==` or `<kbd>`.
    Hfm(MarkKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Inline,
}

/// A piece of syntax to hide on inactive lines. `replace` is shown instead, if any
/// (a bullet `•` for `-`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Syntax {
    pub range: Range<usize>,
    pub replace: Option<&'static str>,
}

/// What a rich block is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RichKind {
    Mermaid,
    Math,
}

/// A block drawn as a picture (see `rich.rs`): a ```` ```mermaid ```` fence, or `$$` math on
/// lines of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichBlock {
    pub kind: RichKind,
    /// The source lines it covers, fences and `$$` included.
    pub lines: Range<usize>,
    /// What to render: the text inside the fence or between the `$$`.
    pub source: String,
}

/// A GFM table, drawn as a grid while the cursor is outside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBlock {
    /// The source lines it covers, header and delimiter included.
    pub lines: Range<usize>,
    /// Each shown row's cells as absolute byte ranges, header first, delimiter left out. Rows are
    /// cut or padded to the header's width; a padded cell is an empty range at the row's end.
    pub rows: Vec<Vec<Range<usize>>>,
}

#[derive(Debug, Default)]
pub struct Analysis {
    /// One entry per source line (lines split on `\n`).
    pub lines: Vec<LineInfo>,
    pub spans: Vec<Span>,
    pub syntax: Vec<Syntax>,
    pub blocks: Vec<RichBlock>,
    pub tables: Vec<TableBlock>,
    /// For each line, the indices into `spans` and `syntax` that touch it, so a line can be
    /// built without scanning the whole document.
    pub line_spans: Vec<Vec<u32>>,
    pub line_syntax: Vec<Vec<u32>>,
}

impl Analysis {
    /// Spans that touch line `n`.
    pub fn spans_on(&self, n: usize) -> impl Iterator<Item = &Span> {
        self.line_spans.get(n).into_iter().flatten().map(|&i| &self.spans[i as usize])
    }

    /// Syntax that touches line `n`, in source order.
    pub fn syntax_on(&self, n: usize) -> impl Iterator<Item = &Syntax> {
        self.line_syntax.get(n).into_iter().flatten().map(|&i| &self.syntax[i as usize])
    }
}

/// For each line, the indices of the ranges that overlap it.
fn index_by_line<'a>(
    lines: &[Range<usize>],
    ranges: impl Iterator<Item = &'a Range<usize>>,
) -> Vec<Vec<u32>> {
    let mut index = vec![Vec::new(); lines.len()];
    for (i, r) in ranges.enumerate() {
        let first = lines.partition_point(|l| l.end < r.start);
        for (n, line) in lines.iter().enumerate().skip(first) {
            if n > first && line.start >= r.end {
                break;
            }
            if r.start < line.end && r.end > line.start {
                index[n].push(i as u32);
            }
        }
    }
    index
}

/// Byte ranges of each line, without the `\n`. A text ending in `\n` has an empty last line.
pub fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices('\n') {
        ranges.push(start..i);
        start = i + 1;
    }
    ranges.push(start..text.len());
    ranges
}

/// An open tag while walking events: where it started and the span of its children so far.
struct Open {
    tag_range: Range<usize>,
    children: Option<Range<usize>>,
    style: Option<Inline>,
}

/// HackMD's decorations of the lines seen in the last analysis, by line text. An edit changes
/// few lines, so the next analysis finds most of them here. HackDesk's `hfm-document-index.ts`
/// caches the same way.
#[derive(Default)]
pub struct LineCache {
    lines: HashMap<String, Rc<LineDecorations>>,
    hits: usize,
}

impl LineCache {
    /// Lines found in the cache instead of being recognized again, since it was made.
    pub fn hits(&self) -> usize {
        self.hits
    }
}

pub fn analyze(text: &str) -> Analysis {
    analyze_cached(text, &mut LineCache::default())
}

/// `analyze`, reusing HackMD's decorations of lines that did not change since the last call.
pub fn analyze_cached(text: &str, cache: &mut LineCache) -> Analysis {
    let line_ranges = line_ranges(text);
    let mut out = Analysis { lines: vec![LineInfo::default(); line_ranges.len()], ..Default::default() };
    let line_of = |offset: usize| line_ranges.partition_point(|r| r.end < offset);

    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_TABLES;
    let mut stack: Vec<Open> = Vec::new();

    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        // Every event is a child of the innermost open tag: widen that tag's children range.
        if !matches!(event, Event::End(_))
            && let Some(open) = stack.last_mut()
        {
            let c = open.children.get_or_insert(range.clone());
            c.start = c.start.min(range.start);
            c.end = c.end.max(range.end);
        }

        match event {
            Event::Start(tag) => {
                let style = match &tag {
                    Tag::Strong => Some(Inline::Strong),
                    Tag::Emphasis => Some(Inline::Emphasis),
                    Tag::Strikethrough => Some(Inline::Strikethrough),
                    Tag::Link { .. } => Some(Inline::Link),
                    _ => None,
                };
                match &tag {
                    Tag::Heading { level, .. } => {
                        let first = line_of(range.start);
                        out.lines[first].block = Block::Heading(heading_number(*level));
                        // Hide the `#`s and the spaces after them.
                        let line = &text[line_ranges[first].clone()];
                        let indent = line.len() - line.trim_start().len();
                        let hashes = line[indent..].bytes().take_while(|b| *b == b'#').count();
                        let spaces = line[indent + hashes..].bytes().take_while(|b| *b == b' ').count();
                        if hashes > 0 {
                            let start = line_ranges[first].start;
                            out.syntax.push(Syntax {
                                range: start..start + indent + hashes + spaces,
                                replace: None,
                            });
                        }
                    }
                    Tag::CodeBlock(kind) => {
                        let first = line_of(range.start);
                        // The range ends after the closing fence's newline; step back into it.
                        let last = line_of(range.end.saturating_sub(1).max(range.start));
                        for info in &mut out.lines[first..=last] {
                            info.block = Block::Code;
                        }
                        if let pulldown_cmark::CodeBlockKind::Fenced(info) = kind {
                            out.lines[first].block = Block::Fence;
                            let closed = last > first && is_fence(&text[line_ranges[last].clone()]);
                            if closed {
                                out.lines[last].block = Block::Fence;
                            }
                            if info.split_whitespace().next() == Some("mermaid") {
                                let inner = first + 1..if closed { last } else { last + 1 };
                                let source = match (inner.start < inner.end)
                                    .then(|| line_ranges[inner.start].start..line_ranges[inner.end - 1].end)
                                {
                                    Some(r) => text[r].to_string(),
                                    None => String::new(),
                                };
                                out.blocks.push(RichBlock {
                                    kind: RichKind::Mermaid,
                                    lines: first..last + 1,
                                    source,
                                });
                            }
                        }
                    }
                    Tag::Table(_) => {
                        let first = line_of(range.start);
                        let last = line_of(range.end.saturating_sub(1).max(range.start));
                        out.tables.push(table_block(text, &line_ranges, first..last + 1));
                    }
                    Tag::BlockQuote(_) => {
                        let first = line_of(range.start);
                        let last = line_of(range.end.saturating_sub(1).max(range.start));
                        for (n, info) in out.lines[first..=last].iter_mut().enumerate() {
                            info.quote_depth += 1;
                            let line = line_ranges[first + n].clone();
                            if let Some(marker) = quote_marker(text, line, info.quote_depth) {
                                out.syntax.push(Syntax { range: marker, replace: None });
                            }
                        }
                    }
                    Tag::Item => {
                        // The item's range may start with the indentation before its marker.
                        let item = &text[range.clone()];
                        let start = range.start + item.len() - item.trim_start_matches(' ').len();
                        let marker = list_marker(&text[start..range.end]);
                        if marker > 0 {
                            let marker_range = start..start + marker;
                            let bullet = matches!(text.as_bytes()[start], b'-' | b'*' | b'+');
                            if bullet {
                                out.syntax
                                    .push(Syntax { range: marker_range.clone(), replace: Some("• ") });
                            }
                            out.spans.push(Span { range: marker_range, style: Inline::ListMarker });
                        }
                    }
                    _ => {}
                }
                stack.push(Open { tag_range: range, children: None, style });
            }
            Event::End(_) => {
                let Some(open) = stack.pop() else { continue };
                let Some(style) = open.style else { continue };
                let tag = open.tag_range;
                // `[](url)` has no children: the whole tag is syntax.
                let content = open.children.unwrap_or(tag.start..tag.start);
                if tag.start < content.start {
                    out.syntax.push(Syntax { range: tag.start..content.start, replace: None });
                }
                if content.end < tag.end {
                    out.syntax.push(Syntax { range: content.end..tag.end, replace: None });
                }
                out.spans.push(Span { range: content, style });
                // Propagate this tag's whole range up as a child of its parent.
                if let Some(parent) = stack.last_mut() {
                    let c = parent.children.get_or_insert(tag.clone());
                    c.start = c.start.min(tag.start);
                    c.end = c.end.max(tag.end);
                }
            }
            Event::DisplayMath(tex) => {
                // A picture only when the `$$…$$` has its lines to itself.
                let first = line_of(range.start);
                let last = line_of(range.end);
                let alone = text[line_ranges[first].start..range.start].trim().is_empty()
                    && text[range.end..line_ranges[last].end].trim().is_empty();
                if alone {
                    out.blocks.push(RichBlock {
                        kind: RichKind::Math,
                        lines: first..last + 1,
                        source: tex.trim().to_string(),
                    });
                }
            }
            Event::Code(_) => {
                // Inline code has no children: count the backticks on each side.
                let ticks = text[range.clone()].bytes().take_while(|b| *b == b'`').count();
                let inner = range.start + ticks..range.end - ticks;
                out.syntax.push(Syntax { range: range.start..inner.start, replace: None });
                out.syntax.push(Syntax { range: inner.end..range.end, replace: None });
                out.spans.push(Span { range: inner, style: Inline::Code });
            }
            _ => {}
        }
    }

    hackmd_syntax(text, &line_ranges, cache, &mut out);
    hackmd_panels(text, &line_ranges, &mut out);
    out.syntax.sort_by_key(|s| s.range.start);
    out.line_spans = index_by_line(&line_ranges, out.spans.iter().map(|s| &s.range));
    out.line_syntax = index_by_line(&line_ranges, out.syntax.iter().map(|s| &s.range));
    out
}

/// Adds HackMD's own syntax, line by line: its marks as spans, its delimiters as syntax, and
/// emoji shortcodes as syntax shown as the emoji. Code lines are left alone, except a fence's
/// options.
fn hackmd_syntax(text: &str, line_ranges: &[Range<usize>], cache: &mut LineCache, out: &mut Analysis) {
    // Lines not seen in this text drop out of the cache.
    let mut old = std::mem::take(&mut cache.lines);
    for (n, line) in line_ranges.iter().enumerate() {
        let block = out.lines[n].block;
        if block == Block::Code {
            continue;
        }
        let source = &text[line.clone()];
        let found = match cache.lines.get(source) {
            Some(found) => {
                cache.hits += 1;
                found.clone()
            }
            None => {
                let found = match old.remove(source) {
                    Some(found) => {
                        cache.hits += 1;
                        found
                    }
                    None => Rc::new(hfm::line_decorations(source)),
                };
                cache.lines.insert(source.to_owned(), found.clone());
                found
            }
        };
        let at = |r: &Range<usize>| line.start + r.start..line.start + r.end;
        for mark in &found.marks {
            if block == Block::Fence && mark.kind != MarkKind::FenceMeta {
                continue;
            }
            if mark.kind == MarkKind::Emoji {
                let name = &source[mark.range.start + 1..mark.range.end - 1];
                if let Some(emoji) = emojis::get_by_shortcode(name) {
                    out.syntax.push(Syntax { range: at(&mark.range), replace: Some(emoji.as_str()) });
                }
                continue;
            }
            out.spans.push(Span { range: at(&mark.range), style: Inline::Hfm(mark.kind) });
        }
        if block == Block::Fence {
            continue;
        }
        for hidden in &found.hidden {
            let replace = hidden.widget.map(|w| match w {
                HiddenWidget::LineBreak => "↵",
                HiddenWidget::Disclosure => "▸ ",
            });
            out.syntax.push(Syntax { range: at(&hidden.range), replace });
        }
    }
}

/// Marks the lines of alerts and containers, and hides their markers: an alert's `[!NOTE]`
/// becomes its title, a container's `:::info` and closing `:::` hide, a spoiler's `:::spoiler`
/// becomes a disclosure mark. A container still being typed, with no closer, keeps its opener.
fn hackmd_panels(text: &str, line_ranges: &[Range<usize>], out: &mut Analysis) {
    let lines: Vec<&str> = line_ranges.iter().map(|r| &text[r.clone()]).collect();
    for block in hfm::block_ranges(&lines) {
        if block.kind == BlockKind::Table {
            continue;
        }
        // `block_ranges` counts lines from 1.
        let panel = Panel {
            kind: block.kind,
            variant: block.variant,
            first: block.start_line as u32 - 1,
            last: block.end_line as u32 - 1,
            opener: block.opener_line as u32 - 1,
            closer: block.closer.as_ref().map(|c| c.line as u32 - 1),
        };
        for info in &mut out.lines[panel.first as usize..=panel.last as usize] {
            info.panel = Some(panel);
        }
        let at = |line: u32, r: &Range<usize>| {
            let start = line_ranges[line as usize].start;
            start + r.start..start + r.end
        };
        let opener = &block.opener;
        let line = lines[panel.opener as usize];
        let hidden = match block.kind {
            BlockKind::Alert => vec![match &block.title {
                // A title of its own replaces the default one.
                Some(title) => (opener.start..title.start, None),
                None => (opener.clone(), Some(alert_title(block.variant))),
            }],
            _ if block.closer.is_none() => continue,
            _ if block.variant == "spoiler" => spoiler_opener(line, opener.clone()),
            _ => vec![(opener.clone(), None)],
        };
        out.syntax
            .extend(hidden.into_iter().map(|(r, replace)| Syntax { range: at(panel.opener, &r), replace }));
        if let Some(closer) = &block.closer {
            out.syntax.push(Syntax { range: at(closer.line as u32 - 1, &closer.range), replace: None });
        }
    }
}

/// What a spoiler opener hides, as HackDesk does: everything before its summary becomes a
/// disclosure mark, and its attributes hide. With no summary it reads "Details".
fn spoiler_opener(line: &str, opener: Range<usize>) -> Vec<(Range<usize>, Option<&'static str>)> {
    let Some(spoiler) = hfm::parse_spoiler_opener(line) else { return Vec::new() };
    let Some(summary) = spoiler.summary else {
        return vec![(opener, Some(if spoiler.open { "▾ Details" } else { "▸ Details" }))];
    };
    let mut hidden = vec![(opener.start..summary.start, Some(if spoiler.open { "▾ " } else { "▸ " }))];
    match spoiler.params {
        Some(params) if params.start >= summary.end => hidden.push((summary.end..opener.end, None)),
        Some(params) if params.start > summary.start => hidden.push((params, None)),
        _ => {}
    }
    hidden
}

/// The cells of the table on `lines`, cut or padded to the header's width.
fn table_block(text: &str, line_ranges: &[Range<usize>], lines: Range<usize>) -> TableBlock {
    let cells = |line: &Range<usize>| {
        tables::row_cell_ranges(&text[line.clone()])
            .into_iter()
            .map(|r| line.start + r.start..line.start + r.end)
            .collect::<Vec<_>>()
    };
    let header = cells(&line_ranges[lines.start]);
    let width = header.len();
    let mut rows = vec![header];
    for line in &line_ranges[lines.start + 2..lines.end] {
        let mut row = cells(line);
        row.resize(width, line.end..line.end);
        rows.push(row);
    }
    TableBlock { lines, rows }
}

/// An alert's default title, as hackmd.io shows it.
fn alert_title(variant: &str) -> &'static str {
    match variant {
        "tip" => "Tip",
        "important" => "Important",
        "warning" => "Warning",
        "caution" => "Caution",
        _ => "Note",
    }
}

fn heading_number(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// The range of the `depth`-th `>` (and one following space) on a line, if present.
fn quote_marker(text: &str, line: Range<usize>, depth: u8) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let mut i = line.start;
    let mut seen = 0;
    while i < line.end {
        match bytes[i] {
            b' ' | b'\t' => i += 1,
            b'>' => {
                seen += 1;
                let start = i;
                i += 1;
                if i < line.end && bytes[i] == b' ' {
                    i += 1;
                }
                if seen == depth {
                    return Some(start..i);
                }
            }
            _ => return None,
        }
    }
    None
}

/// Length of a list item's marker and the space after it (`- `, `1. `), or 0.
fn list_marker(item: &str) -> usize {
    let b = item.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let marker = match b.first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(_) if digits > 0 && matches!(b.get(digits), Some(b'.' | b')')) => digits + 1,
        _ => return 0,
    };
    if b.get(marker) == Some(&b' ') { marker + 1 } else { marker }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(text: &str) -> Vec<&str> {
        analyze(text).syntax.iter().map(|s| &text[s.range.clone()]).collect()
    }

    fn styled(text: &str, style: Inline) -> Vec<&str> {
        analyze(text).spans.iter().filter(|s| s.style == style).map(|s| &text[s.range.clone()]).collect()
    }

    #[test]
    fn inline_syntax_is_what_surrounds_the_content() {
        let t = "a **bold** _it_ ~~gone~~ `code` [link](https://hackmd.io)";
        assert_eq!(hidden(t), ["**", "**", "_", "_", "~~", "~~", "`", "`", "[", "](https://hackmd.io)"]);
        assert_eq!(styled(t, Inline::Strong), ["bold"]);
        assert_eq!(styled(t, Inline::Code), ["code"]);
        assert_eq!(styled(t, Inline::Link), ["link"]);
    }

    #[test]
    fn nested_inline_styles() {
        let t = "**bold _and italic_**";
        assert_eq!(hidden(t), ["**", "_", "_", "**"]);
        assert_eq!(styled(t, Inline::Strong), ["bold _and italic_"]);
    }

    #[test]
    fn headings_have_a_level_and_hide_their_hashes() {
        let t = "# One\ntext\n### Three";
        let a = analyze(t);
        let blocks: Vec<_> = a.lines.iter().map(|l| l.block).collect();
        assert_eq!(blocks, [Block::Heading(1), Block::Paragraph, Block::Heading(3)]);
        assert_eq!(hidden(t), ["# ", "### "]);
    }

    #[test]
    fn fenced_code_lines() {
        let t = "```js\nlet a = 1;\n```\nafter";
        let blocks: Vec<_> = analyze(t).lines.iter().map(|l| l.block).collect();
        assert_eq!(blocks, [Block::Fence, Block::Code, Block::Fence, Block::Paragraph]);
    }

    #[test]
    fn quotes_and_lists() {
        let t = "> quoted\n> > deeper\n\n- item\n1. one";
        let a = analyze(t);
        assert_eq!(a.lines[0].quote_depth, 1);
        assert_eq!(a.lines[1].quote_depth, 2);
        assert_eq!(hidden(t), ["> ", "> ", "> ", "- "]);
        assert_eq!(a.syntax.iter().find(|s| s.replace.is_some()).unwrap().replace, Some("• "));
        assert_eq!(styled(t, Inline::ListMarker), ["- ", "1. "]);
    }

    #[test]
    fn an_indented_top_level_item_still_gets_a_bullet() {
        assert_eq!(hidden("# H\n\n  - item"), ["# ", "- "]);
    }

    #[test]
    fn mermaid_and_display_math_blocks() {
        use RichKind as Kind;
        let t = "intro\n```mermaid\ngraph LR\n  A --> B\n```\n$$\nx^2\n$$\ninline $$y$$ stays text";
        let blocks = analyze(t).blocks;
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert_eq!((blocks[0].kind, blocks[0].lines.clone()), (Kind::Mermaid, 1..5));
        assert_eq!(blocks[0].source, "graph LR\n  A --> B");
        assert_eq!((blocks[1].kind, blocks[1].lines.clone()), (Kind::Math, 5..8));
        assert_eq!(blocks[1].source, "x^2");
    }

    #[test]
    fn cjk_offsets_are_byte_offsets() {
        let t = "中文**粗體**字";
        assert_eq!(styled(t, Inline::Strong), ["粗體"]);
        assert_eq!(hidden(t), ["**", "**"]);
    }

    #[test]
    fn the_line_cache_reuses_unchanged_lines_and_answers_the_same() {
        let before = "==a==\n:tada:\n\n==a==\nplain";
        let after = "==a==\n:tada: x\n\n==a==\nplain";
        let mut cache = LineCache::default();
        analyze_cached(before, &mut cache);
        let hits = cache.hits();
        let cached = analyze_cached(after, &mut cache);
        // Four of five lines are unchanged.
        assert_eq!(cache.hits() - hits, 4);
        let fresh = analyze(after);
        assert_eq!(cached.spans, fresh.spans);
        assert_eq!(cached.syntax, fresh.syntax);
        // The changed line's old decorations are gone.
        assert!(!cache.lines.contains_key(":tada:"));
    }

    #[test]
    fn tables_list_their_cells_header_first() {
        let text = "intro\n\n| A | B |\n| - | - |\n| 1 |\n| 2 | 3 | 4 |\n\n```\n| x | y |\n| - | - |\n```";
        let a = analyze(text);
        assert_eq!(a.tables.len(), 1, "a table in a code block is code");
        let table = &a.tables[0];
        assert_eq!(table.lines, 2..6);
        let cells: Vec<Vec<&str>> =
            table.rows.iter().map(|r| r.iter().map(|c| &text[c.clone()]).collect()).collect();
        assert_eq!(cells, [["A", "B"], ["1", ""], ["2", "3"]]);
        // The padded cell sits at the end of its row.
        assert_eq!(table.rows[1][1].start, text.find("| 1 |").unwrap() + 5);
    }
}
