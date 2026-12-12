//! From one source line to the text that is drawn, and back.
//!
//! On the line with the cursor (the "active" line), the source is shown as typed, with its
//! Markdown punctuation dimmed. On every other line the punctuation found by `markdown.rs` is
//! hidden, or replaced (`-` becomes `•`).
//!
//! Because the drawn text differs from the source, every `DisplayLine` keeps a list of `Piece`s
//! that map source bytes to display bytes. The editor uses it both ways:
//!
//! - `to_display`: where to draw the cursor or a selection for a source offset.
//! - `to_source`: which source offset a click on the drawn text means.
//!
//! All offsets here are byte offsets relative to the start of the line.

use crate::markdown::{Analysis, Inline, LineInfo};
use std::ops::Range;

/// The look of a run of display text. `editor.rs` turns it into a GPUI `TextRun`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub strikethrough: bool,
    pub code: bool,
    pub link: bool,
    pub marker: bool,
    /// Markdown punctuation shown on the active line.
    pub syntax: bool,
}

/// A stretch of the source and the display text it became. Kept text has equal lengths, hidden
/// text has an empty `display`, replaced text has a `display` of another length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub source: Range<usize>,
    pub display: Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct DisplayLine {
    pub text: String,
    /// Consecutive runs that cover `text`: (byte length, style).
    pub runs: Vec<(usize, Style)>,
    pub pieces: Vec<Piece>,
    pub info: LineInfo,
}

impl DisplayLine {
    /// Build the display line for source line `line` (absolute byte range in `source`).
    pub fn build(
        source: &str,
        line: Range<usize>,
        info: LineInfo,
        analysis: &Analysis,
        active: bool,
    ) -> Self {
        let text = &source[line.clone()];
        let local = |r: &Range<usize>| r.start.max(line.start) - line.start..r.end.min(line.end) - line.start;
        let touches = |r: &Range<usize>| r.start < line.end && r.end > line.start;

        // Syntax on this line, merged where ranges overlap.
        let mut syntax: Vec<(Range<usize>, Option<&'static str>)> = Vec::new();
        for s in analysis.syntax.iter().filter(|s| touches(&s.range)) {
            let r = local(&s.range);
            match syntax.last_mut() {
                Some((last, _)) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => syntax.push((r, s.replace)),
            }
        }
        let spans: Vec<(Range<usize>, Inline)> =
            analysis.spans.iter().filter(|s| touches(&s.range)).map(|s| (local(&s.range), s.style)).collect();

        // Split the line into kept / hidden / replaced pieces of source.
        enum Kind {
            Keep { syntax: bool },
            Hide,
            Replace(&'static str),
        }
        let mut parts: Vec<(Range<usize>, Kind)> = Vec::new();
        let mut at = 0;
        for (range, replace) in &syntax {
            if at < range.start {
                parts.push((at..range.start, Kind::Keep { syntax: false }));
            }
            let kind = match (active, replace) {
                (true, _) => Kind::Keep { syntax: true },
                (false, Some(r)) => Kind::Replace(r),
                (false, None) => Kind::Hide,
            };
            parts.push((range.clone(), kind));
            at = range.end;
        }
        if at < text.len() {
            parts.push((at..text.len(), Kind::Keep { syntax: false }));
        }

        // Where styles may change inside kept text.
        let mut cuts: Vec<usize> = spans.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
        cuts.sort_unstable();
        cuts.dedup();

        let mut out = DisplayLine { info, ..Default::default() };
        for (range, kind) in parts {
            let start = out.text.len();
            match kind {
                Kind::Keep { syntax } => {
                    let mut a = range.start;
                    for b in
                        cuts.iter().copied().filter(|c| *c > range.start && *c < range.end).chain([range.end])
                    {
                        let mut style = style_at(&spans, a);
                        style.syntax = syntax;
                        out.push(&text[a..b], style);
                        a = b;
                    }
                }
                Kind::Hide => {}
                Kind::Replace(with) => out.push(with, Style { marker: true, ..Default::default() }),
            }
            out.pieces.push(Piece { source: range, display: start..out.text.len() });
        }
        out
    }

    fn push(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some((len, last)) if *last == style => *len += text.len(),
            _ => self.runs.push((text.len(), style)),
        }
    }

    /// The display offset where source offset `source` is drawn. Hidden source maps to the
    /// display position where it would have been.
    pub fn to_display(&self, source: usize) -> usize {
        for p in &self.pieces {
            if p.is_kept() && p.source.start <= source && source <= p.source.end {
                return p.display.start + (source - p.source.start);
            }
            if p.source.start <= source && source < p.source.end {
                // Inside hidden or replaced source: before it, or after it.
                return if source == p.source.start { p.display.start } else { p.display.end };
            }
        }
        self.text.len()
    }

    /// The source offset for display offset `display` (from a click).
    pub fn to_source(&self, display: usize) -> usize {
        for p in &self.pieces {
            if p.is_kept() && p.display.start <= display && display <= p.display.end {
                return p.source.start + (display - p.display.start);
            }
            if !p.display.is_empty() && p.display.start <= display && display <= p.display.end {
                // On a replacement such as `•`: before it, or after the source it replaced.
                return if display == p.display.start { p.source.start } else { p.source.end };
            }
        }
        self.pieces.last().map_or(0, |p| p.source.end)
    }
}

impl Piece {
    fn is_kept(&self) -> bool {
        self.display.len() == self.source.len()
    }
}

fn style_at(spans: &[(Range<usize>, Inline)], at: usize) -> Style {
    let mut s = Style::default();
    for (_, inline) in spans.iter().filter(|(r, _)| r.contains(&at)) {
        match inline {
            Inline::Strong => s.strong = true,
            Inline::Emphasis => s.emphasis = true,
            Inline::Strikethrough => s.strikethrough = true,
            Inline::Code => s.code = true,
            Inline::Link => s.link = true,
            Inline::ListMarker => s.marker = true,
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{analyze, line_ranges};

    fn line(text: &str, n: usize, active: bool) -> DisplayLine {
        let a = analyze(text);
        let r = line_ranges(text)[n].clone();
        DisplayLine::build(text, r, a.lines[n], &a, active)
    }

    #[test]
    fn inactive_line_hides_syntax_and_maps_offsets() {
        let d = line("a **bold** b", 0, false);
        assert_eq!(d.text, "a bold b");
        // Display "b|old" (offset 3) is source "**b|old" (offset 5).
        assert_eq!(d.to_source(3), 5);
        assert_eq!(d.to_display(5), 3);
        // The hidden `**` before "bold" maps to the start of "bold".
        assert_eq!(d.to_display(2), 2);
        assert_eq!(d.to_display(3), 2);
        // The end of the line maps to the end of the source.
        assert_eq!(d.to_source(d.text.len()), 12);
    }

    #[test]
    fn active_line_shows_source_with_dimmed_syntax() {
        let d = line("a **bold** b", 0, true);
        assert_eq!(d.text, "a **bold** b");
        let syntax: Vec<_> = d.runs.iter().map(|(len, s)| (*len, s.syntax, s.strong)).collect();
        assert_eq!(
            syntax,
            [(2, false, false), (2, true, false), (4, false, true), (2, true, false), (2, false, false)]
        );
        for i in 0..=d.text.len() {
            assert_eq!(d.to_source(i), i);
            assert_eq!(d.to_display(i), i);
        }
    }

    #[test]
    fn headings_link_and_bullets() {
        assert_eq!(line("## Title", 0, false).text, "Title");
        assert_eq!(line("see [HackMD](https://hackmd.io).", 0, false).text, "see HackMD.");
        let bullet = line("- item", 0, false);
        assert_eq!(bullet.text, "• item");
        // A click right after the bullet lands after the `- ` source marker.
        assert_eq!(bullet.to_source("• ".len()), 2);
    }

    #[test]
    fn cjk_and_emoji() {
        let d = line("中文**粗體**🙂", 0, false);
        assert_eq!(d.text, "中文粗體🙂");
        let after_bold_display = "中文粗體".len();
        let after_bold_source = "中文**粗體".len();
        assert_eq!(d.to_source(after_bold_display), after_bold_source);
        assert_eq!(d.to_display("中文**粗".len()), "中文粗".len());
    }

    #[test]
    fn runs_cover_the_text() {
        let d = line("**a** _b_ `c` [d](e) ~~f~~", 0, false);
        assert_eq!(d.text, "a b c d f");
        assert_eq!(d.runs.iter().map(|(l, _)| l).sum::<usize>(), d.text.len());
    }
}
