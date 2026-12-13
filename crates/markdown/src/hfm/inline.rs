//! HackMD's inline marks in one line: `==mark==`, `++insert++`, `H~2~O`, `x^2^`, ruby, footnotes,
//! emoji, `||spoilers||` and the rest, plus the delimiters to hide away from the cursor.
//!
//! Ported from HackDesk's `hfm-inline-marks.ts`.

use super::blocks::{CONTAINER_LINE, parse_spoiler_opener};
use super::html::inline_html;
use super::line::FENCE_OPEN;
use super::math::find_inline_math;
use super::{Hidden, InlineMark, MarkKind, capture, captures, code_spans, is_match, overlaps, regex};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// HackMD's delimited marks (markdown-it-mark, -ins, -sub, -sup), with their delimiter length.
/// Sub and sup content has no unescaped whitespace, and a single `~` must not be half of a
/// `~~strikethrough~~`.
static DELIMITED: LazyLock<[(Regex, MarkKind, usize); 4]> = LazyLock::new(|| {
    [
        (regex(r"==(?!=)([^=\n]+?)=="), MarkKind::Mark, 2),
        (regex(r"\+\+(?!\+)([^+\n]+?)\+\+"), MarkKind::Insert, 2),
        (regex(r"(?<![~\\])~(?!~)((?:\\.|[^~\s\\])+)~(?!~)"), MarkKind::Subscript, 1),
        (regex(r"(?<![\[\\])\^(?![\[^])((?:\\.|[^^\s\\])+)\^"), MarkKind::Superscript, 1),
    ]
});

/// Simple marks: a pattern and what it marks.
static SIMPLE: LazyLock<Vec<(Regex, MarkKind)>> = LazyLock::new(|| {
    vec![
        (regex(r"\{[^{}\n|]+\|[^{}\n|]+\}"), MarkKind::Ruby),
        (regex(r"\[\^[-A-Za-z0-9_]+\]"), MarkKind::FootnoteRef),
        (regex(r"^\s*\[\^[-A-Za-z0-9_]+\]:"), MarkKind::FootnoteDef),
        (regex(r"^\*\[[^\]\n]+\]:"), MarkKind::AbbrDef),
        (regex(r"^\s*\[[^\]\n]+\]:\s+\S.+$"), MarkKind::ReferenceDef),
        (regex(r"!?\[[^\]\n]+\]\[[^\]\n]*\]"), MarkKind::ReferenceLink),
    ]
});

/// Marks for every non-empty match of `pattern` that does not overlap `skipped`.
fn marks_of(text: &str, pattern: &Regex, kind: MarkKind, skipped: &[Range<usize>]) -> Vec<InlineMark> {
    captures(pattern, text)
        .map(|c| c.get(0).expect("the whole match").range())
        .filter(|r| !r.is_empty() && !overlaps(r, skipped))
        .map(|r| InlineMark::new(kind, r))
        .collect()
}

/// `||hidden text||`, which hackmd.io blacks out until clicked. Like there, it runs from the first
/// `||` to the last one after it, and a backslash escapes a bar. Table rows are left alone: there
/// `||` is an empty cell.
fn inline_spoiler(text: &str, code: &[Range<usize>]) -> Option<Range<usize>> {
    static TABLE_ROW: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\|(?!\|).*\|\s*$"));
    static BARS: LazyLock<Regex> = LazyLock::new(|| regex(r"(?<!\\)\|\|"));
    if !text.contains("||") || is_match(&TABLE_ROW, text) {
        return None;
    }
    let bars: Vec<usize> = captures(&BARS, text)
        .map(|c| c.get(0).expect("the whole match").start())
        .filter(|&at| !overlaps(&(at..at + 2), code))
        .collect();
    let (&first, &last) = (bars.first()?, bars.last()?);
    (last >= first + 3).then_some(first..last + 2)
}

/// Options after a fence's language: ```` ```csvpreview {header="true"} ````.
fn fence_meta(text: &str) -> Option<InlineMark> {
    let found = capture(&FENCE_OPEN, text)?;
    let fence = found.get(1).expect("the fence").end();
    let language = found.get(2)?.as_str();
    let language_end = fence + text[fence..].find(language)? + language.len();
    let to = text.trim_end().len();
    (to > language_end).then(|| InlineMark::new(MarkKind::FenceMeta, language_end..to))
}

/// What follows a container's name. A spoiler's summary is content, so only its `{…}`
/// attributes count.
fn container_meta(text: &str) -> Option<InlineMark> {
    if let Some(spoiler) = parse_spoiler_opener(text) {
        return spoiler.params.map(|p| InlineMark::new(MarkKind::ContainerMeta, p));
    }
    let name_end = capture(&CONTAINER_LINE, text)?.get(0).expect("the whole match").end();
    let to = text.trim_end().len();
    (to > name_end).then(|| InlineMark::new(MarkKind::ContainerMeta, name_end..to))
}

/// The HackMD inline marks of one line, as byte ranges.
pub fn inline_marks(text: &str) -> Vec<InlineMark> {
    static FOOTNOTE: LazyLock<Regex> = LazyLock::new(|| regex(r"\^\[[^\]\n]+\]"));
    static AUTOLINK: LazyLock<Regex> = LazyLock::new(|| regex(r"(?<![A-Za-z0-9_])https?://[^\s<]+"));
    static RAW_HTML: LazyLock<Regex> = LazyLock::new(|| regex(r"</?[A-Za-z][^>\n]*>"));
    static EMOJI: LazyLock<Regex> = LazyLock::new(|| regex(r":[A-Za-z0-9_+-]+:"));
    static DEFINITIONS: LazyLock<[Regex; 2]> =
        LazyLock::new(|| [regex(r"^\s*:\s+.+$"), regex(r"^\s*~\s+.+$")]);

    let code = code_spans(text);
    let mut marks = Vec::new();
    marks.extend(inline_spoiler(text, &code).map(|r| InlineMark::new(MarkKind::InlineSpoiler, r)));
    marks.extend(fence_meta(text));
    marks.extend(container_meta(text));
    for (pattern, kind, _) in DELIMITED.iter() {
        marks.extend(marks_of(text, pattern, *kind, &code));
    }
    for (pattern, kind) in SIMPLE.iter() {
        marks.extend(marks_of(text, pattern, *kind, &[]));
    }
    marks.extend(find_inline_math(text).into_iter().map(|m| InlineMark::new(MarkKind::InlineMath, m.range)));
    marks.extend(marks_of(text, &FOOTNOTE, MarkKind::InlineFootnote, &[]));
    marks.extend(marks_of(text, &AUTOLINK, MarkKind::Autolink, &[]));
    marks.extend(marks_of(text, &RAW_HTML, MarkKind::RawHtml, &code));
    marks.extend(inline_html(text, &code).marks);
    // Only shortcodes that name an emoji: `10:30:45` and `:todo:` are text, on hackmd.io too.
    marks.extend(
        marks_of(text, &EMOJI, MarkKind::Emoji, &[])
            .into_iter()
            .filter(|m| emojis::get_by_shortcode(&text[m.range.start + 1..m.range.end - 1]).is_some()),
    );
    for pattern in DEFINITIONS.iter() {
        marks.extend(marks_of(text, pattern, MarkKind::DefinitionLine, &[]));
    }
    marks
}

/// The delimiters of HackMD's marks, which hide away from the cursor like `**` and `~~`, sorted
/// by position.
pub fn hidden_ranges(text: &str) -> Vec<Hidden> {
    let code = code_spans(text);
    let mut hidden = Vec::new();
    for (pattern, kind, delimiter) in DELIMITED.iter() {
        for mark in marks_of(text, pattern, *kind, &code) {
            let r = mark.range;
            hidden.push(Hidden::new(r.start..r.start + delimiter));
            hidden.push(Hidden::new(r.end - delimiter..r.end));
        }
    }
    if let Some(r) = inline_spoiler(text, &code) {
        hidden.push(Hidden::new(r.start..r.start + 2));
        hidden.push(Hidden::new(r.end - 2..r.end));
    }
    hidden.extend(inline_html(text, &code).hidden);
    hidden.sort_by_key(|h| h.range.start);
    hidden
}
