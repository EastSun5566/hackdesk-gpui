//! From one source line to the text that is drawn, and back.
//!
//! On the line with the cursor (the "active" line), the source is shown as typed, with its
//! Markdown punctuation dimmed. On every other line the punctuation found by the analysis is
//! hidden, or replaced (`-` becomes `•`).
//!
//! Because the drawn text differs from the source, every `DisplayLine` keeps a list of `Piece`s
//! that map source bytes to display bytes. The editor uses it both ways:
//!
//! - `to_display`: where to draw the cursor or a selection for a source offset.
//! - `to_source`: which source offset a click on the drawn text means.
//!
//! All offsets here are byte offsets relative to the start of the line.

use crate::hfm::MarkKind;
use crate::{Analysis, Inline, LineInfo};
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
    /// `==mark==`: a highlighter's background.
    pub highlight: bool,
    /// `++insert++`, `<u>`.
    pub underline: bool,
    /// Text that is metadata rather than content: raw HTML tags, fence and container options.
    pub muted: bool,
    /// `||spoiler||` away from the cursor: blacked out, as hackmd.io does.
    pub spoiler: bool,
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
    pub fn build(source: &str, n: usize, line: Range<usize>, analysis: &Analysis, active: bool) -> Self {
        let text = &source[line.clone()];
        let info = analysis.lines[n];
        let local = |r: &Range<usize>| r.start.max(line.start) - line.start..r.end.min(line.end) - line.start;

        // Syntax on this line, merged where ranges overlap. Touching ranges stay apart, so a
        // replacement next to hidden syntax (`> ` then `[!TIP]`) is still drawn.
        let mut syntax: Vec<(Range<usize>, Option<&'static str>)> = Vec::new();
        for s in analysis.syntax_on(n) {
            let r = local(&s.range);
            match syntax.last_mut() {
                Some((last, _)) if r.start < last.end => last.end = last.end.max(r.end),
                _ => syntax.push((r, s.replace)),
            }
        }
        let spans: Vec<(Range<usize>, Inline)> =
            analysis.spans_on(n).map(|s| (local(&s.range), s.style)).collect();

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
                        let mut style = style_at(&spans, a, active);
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

    pub(crate) fn push(&mut self, text: &str, style: Style) {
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

fn style_at(spans: &[(Range<usize>, Inline)], at: usize, active: bool) -> Style {
    let mut s = Style::default();
    for (_, inline) in spans.iter().filter(|(r, _)| r.contains(&at)) {
        match inline {
            Inline::Strong => s.strong = true,
            Inline::Emphasis => s.emphasis = true,
            Inline::Strikethrough => s.strikethrough = true,
            Inline::Code => s.code = true,
            Inline::Link => s.link = true,
            Inline::ListMarker => s.marker = true,
            Inline::Hfm(kind) => apply_mark(&mut s, *kind, active),
        }
    }
    s
}

/// How a HackMD mark looks, following HackDesk's editor theme. Size and baseline changes
/// (sub- and superscript, `<small>`) are left out: a line is shaped at one size.
fn apply_mark(s: &mut Style, kind: MarkKind, active: bool) {
    use MarkKind::*;
    match kind {
        Mark => s.highlight = true,
        Insert | HtmlU => s.underline = true,
        Strong | HtmlSummary => s.strong = true,
        Emphasis => s.emphasis = true,
        Strike => s.strikethrough = true,
        HtmlKbd => s.code = true,
        RawHtml => (s.code, s.muted) = (true, true),
        InlineMath => (s.marker, s.emphasis, s.underline) = (true, true, true),
        Ruby | FootnoteRef | FootnoteDef | AbbrDef | ReferenceDef | ReferenceLink | InlineFootnote
        | Autolink | DefinitionLine => s.marker = true,
        FenceMeta | ContainerMeta => (s.muted, s.emphasis) = (true, true),
        InlineSpoiler => s.spoiler = !active,
        Subscript | Superscript | Emoji | HtmlAbbr | HtmlQ | HtmlSmall | HtmlSpan => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyze, line_ranges};

    fn line(text: &str, n: usize, active: bool) -> DisplayLine {
        let a = analyze(text);
        let r = line_ranges(text)[n].clone();
        DisplayLine::build(text, n, r, &a, active)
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

    /// The style of the display text that `needle` is part of.
    fn style_of(d: &DisplayLine, needle: &str) -> Style {
        let at = d.text.find(needle).expect("needle is drawn");
        let mut end = 0;
        d.runs
            .iter()
            .find(|(len, _)| {
                end += len;
                end > at
            })
            .unwrap()
            .1
    }

    #[test]
    fn hackmd_delimiters_hide_away_from_the_cursor() {
        let text = "==hi== ++in++ <kbd>K</kbd> a<br>b";
        let d = line(text, 0, false);
        assert_eq!(d.text, "hi in K a↵b");
        assert!(style_of(&d, "hi").highlight);
        assert!(style_of(&d, "in").underline);
        assert!(style_of(&d, "K").code);
        let d = line(text, 0, true);
        assert_eq!(d.text, text);
        assert!(style_of(&d, "<kbd>").muted);
    }

    #[test]
    fn emoji_shortcodes_show_the_emoji_away_from_the_cursor() {
        let d = line("so :tada: at 10:30:45", 0, false);
        assert_eq!(d.text, "so 🎉 at 10:30:45");
        assert_eq!(d.to_source(d.text.find(" at").unwrap()), 9);
        assert_eq!(line("so :tada:", 0, true).text, "so :tada:");
    }

    #[test]
    fn a_spoiler_is_blacked_out_until_its_line_is_active() {
        assert!(style_of(&line("a ||secret||", 0, false), "secret").spoiler);
        assert!(!style_of(&line("a ||secret||", 0, true), "secret").spoiler);
    }

    #[test]
    fn hackmd_marks_take_the_theme_colours() {
        let d = line("see https://hackmd.io and $x$", 0, false);
        assert!(style_of(&d, "https").marker);
        assert!(!style_of(&d, "https").link);
        let math = style_of(&d, "x");
        assert!(math.marker && math.emphasis && math.underline);
    }

    #[test]
    fn code_keeps_its_text_but_a_fence_shows_its_options() {
        let text = "```js {title=\"a\"}\n==x== :tada:\n```";
        let code = line(text, 1, false);
        assert_eq!(code.text, "==x== :tada:");
        assert!(!style_of(&code, "x").highlight);
        let fence = line(text, 0, true);
        let meta = style_of(&fence, "{title");
        assert!(meta.muted && meta.emphasis);
        // Other marks on a fence line are not drawn: the info string is not Markdown.
        assert_eq!(line("```js :tada:\n```", 0, false).text, "```js :tada:");
    }

    #[test]
    fn an_alert_marker_becomes_its_title() {
        assert_eq!(line("> [!TIP]\n> text", 0, false).text, "Tip");
        assert_eq!(line("> [!warning] Mind it\n> text", 0, false).text, "Mind it");
        assert_eq!(line("> [!TIP]\n> text", 0, true).text, "> [!TIP]");
    }

    #[test]
    fn container_markers_hide_unless_still_being_typed() {
        let text = ":::info Title\nbody\n:::";
        assert_eq!(line(text, 0, false).text, "");
        assert_eq!(line(text, 2, false).text, "");
        assert_eq!(line(":::info\nbody", 0, false).text, ":::info");
        assert_eq!(line(":::spoiler Answer\nbody\n:::", 0, false).text, "▸ Answer");
        assert_eq!(line(":::spoiler Answer {state=\"open\"}\nbody\n:::", 0, false).text, "▾ Answer");
        assert_eq!(line(":::spoiler\nbody\n:::", 0, false).text, "▸ Details");
    }

    #[test]
    fn panel_lines_know_their_block() {
        let a = analyze("intro\n:::danger\nbody\n:::\n\n> [!NOTE]\n> a");
        let kinds: Vec<_> = a.lines.iter().map(|l| l.panel.map(|p| (p.variant, p.first, p.last))).collect();
        let danger = Some(("danger", 1, 3));
        let note = Some(("note", 5, 6));
        assert_eq!(kinds, [None, danger, danger, danger, None, note, note]);
        // Tables are drawn as tables, not panels.
        assert!(analyze("| a | b |\n| --- | --- |\n| 1 | 2 |").lines.iter().all(|l| l.panel.is_none()));
    }

    #[test]
    fn a_panels_markers_show_while_the_cursor_is_in_it() {
        let a = analyze(":::info\nbody\n:::\nafter");
        let shows = |n: usize, cursor: usize| a.lines[n].shows_source(n, cursor);
        // The cursor on "body" reveals the opener and closer, not other lines.
        assert!(shows(0, 1) && shows(2, 1) && shows(1, 1));
        assert!(!shows(0, 3) && !shows(2, 3));
        assert!(!a.lines[3].shows_source(3, 1));
    }
}
