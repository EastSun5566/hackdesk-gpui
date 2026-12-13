//! Blocks that span lines: `:::` containers, `> [!NOTE]` alerts, and tables.
//!
//! Ported from HackDesk's `hfm-block-ranges.ts`. Line numbers count from 1, as an editor shows
//! them; ranges are byte ranges within one line.

use super::{capture, is_match, regex};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// The alert types hackmd.io renders (GitHub's five, any case); other `[!word]` markers stay
/// quotes.
pub(crate) static ALERT_LINE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^ {0,3}>\s*\[!(note|tip|important|warning|caution)\]"));
/// As on hackmd.io: the name is case-sensitive and is the opener's first word (`:::info Title`,
/// not `:::INFO`).
pub(crate) static CONTAINER_LINE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^ {0,3}:::\s*(info|success|warning|danger|spoiler)(?=\s|$)"));
static TABLE_DELIMITER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Alert,
    Container,
    Table,
}

/// The `:::` line that closes a container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closer {
    pub line: usize,
    pub range: Range<usize>,
}

/// A block that spans lines. Line numbers count from 1, as editors show them; ranges are byte
/// offsets in their line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockRange {
    pub kind: BlockKind,
    /// `note`, `info`, …, lowercase; `table` for tables.
    pub variant: &'static str,
    pub start_line: usize,
    pub end_line: usize,
    pub opener_line: usize,
    /// The marker on the opener line: `:::info …`, `[!NOTE]`, or a table's whole header.
    pub opener: Range<usize>,
    pub closer: Option<Closer>,
    /// An alert's own title, the text after its marker, which replaces the default title.
    pub title: Option<Range<usize>>,
}

/// The canonical name in `names` that `found` is, ignoring case.
fn canonical(names: &[&'static str], found: &str) -> &'static str {
    names.iter().find(|n| n.eq_ignore_ascii_case(found)).copied().unwrap_or("")
}

const ALERTS: [&str; 5] = ["note", "tip", "important", "warning", "caution"];
const CONTAINERS: [&str; 5] = ["info", "success", "warning", "danger", "spoiler"];

/// The containers, alerts and tables of a note, tables first.
pub fn block_ranges(lines: &[&str]) -> Vec<BlockRange> {
    static CLOSER: LazyLock<Regex> = LazyLock::new(|| regex(r"^ {0,3}:{3,}\s*$"));
    let mut ranges = table_ranges(lines);
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        if let Some(found) = capture(&CONTAINER_LINE, line) {
            // A closer is a `:::` line of its own, not text that ends in `:::`. Without one the
            // container runs to the end of the note, as on hackmd.io.
            let closer =
                lines.iter().enumerate().skip(index + 1).find(|(_, l)| is_match(&CLOSER, l)).map(|(i, l)| {
                    Closer { line: i + 1, range: l.find(':').unwrap_or(0)..l.trim_end().len() }
                });
            ranges.push(BlockRange {
                kind: BlockKind::Container,
                variant: canonical(&CONTAINERS, &found[1]),
                start_line: number,
                end_line: closer.as_ref().map_or(lines.len(), |c| c.line),
                opener_line: number,
                opener: line.find(":::").unwrap_or(0)..line.trim_end().len(),
                closer,
                title: None,
            });
            continue;
        }
        let Some(found) = capture(&ALERT_LINE, line) else {
            continue;
        };
        let Some(marker) = alert_marker_range(line) else {
            continue;
        };
        let quoted = lines[index + 1..].iter().take_while(|l| l.trim_start().starts_with('>')).count();
        let title_to = line.trim_end().len();
        let title_from = title_to - line[marker.end..title_to].trim_start().len();
        ranges.push(BlockRange {
            kind: BlockKind::Alert,
            variant: canonical(&ALERTS, &found[1]),
            start_line: number,
            end_line: number + quoted,
            opener_line: number,
            opener: marker,
            closer: None,
            title: (title_to > title_from).then_some(title_from..title_to),
        });
    }
    ranges
}

/// The `[!…]` marker of an alert line.
pub fn alert_marker_range(text: &str) -> Option<Range<usize>> {
    let start = text.find("[!")?;
    let end =
        text[start + 2..].find(']').filter(|&n| n > 0 && !text[start + 2..start + 2 + n].contains('\n'))?;
    Some(start..start + 2 + end + 1)
}

fn table_ranges(lines: &[&str]) -> Vec<BlockRange> {
    let mut ranges = Vec::new();
    let mut index = 1;
    while index < lines.len() {
        if !is_match(&TABLE_DELIMITER, lines[index]) || !is_table_content(lines[index - 1]) {
            index += 1;
            continue;
        }
        let header = lines[index - 1];
        let mut start = index - 1;
        while start > 0 && is_table_content(lines[start - 1]) {
            start -= 1;
        }
        let mut end = index;
        while end + 1 < lines.len() && is_table_content(lines[end + 1]) {
            end += 1;
        }
        ranges.push(BlockRange {
            kind: BlockKind::Table,
            variant: "table",
            start_line: start + 1,
            end_line: end + 1,
            opener_line: start + 1,
            opener: 0..header.len(),
            closer: None,
            title: None,
        });
        index = end + 1;
    }
    ranges
}

fn is_table_content(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('|') && trimmed[1..].contains('|') && trimmed != "|"
}

/// A `:::spoiler Summary {state="open"}` opener line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpoilerOpener {
    /// `{state="open"}` and other attributes: the first `{…}` after `spoiler`, which is not
    /// summary text.
    pub params: Option<Range<usize>>,
    pub open: bool,
    /// The summary hackmd.io shows on the collapsed section, without its attributes.
    pub summary: Option<Range<usize>>,
    /// Where the summary may start: just after `spoiler`.
    pub keyword_end: usize,
}

/// Reads a spoiler opener line; `None` for any other line.
pub fn parse_spoiler_opener(text: &str) -> Option<SpoilerOpener> {
    static OPENER: LazyLock<Regex> = LazyLock::new(|| regex(r"^( {0,3}:::\s*spoiler)(?=\s|$)"));
    static PARAMS: LazyLock<Regex> = LazyLock::new(|| regex(r"\{[^}]*\}"));
    static OPEN: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"(?i)(?:^|[\s{])state\s*=\s*(["']?)open\1(?=[\s}])"#));
    let keyword_end = capture(&OPENER, text)?.get(1).expect("the keyword").end();
    let params = capture(&PARAMS, &text[keyword_end..])
        .map(|c| c.get(0).expect("the whole match").range())
        .map(|r| keyword_end + r.start..keyword_end + r.end);
    let open = params.as_ref().is_some_and(|p| is_match(&OPEN, &text[p.clone()]));
    // The summary is what is left on either side of the attributes, from its first word to its
    // last.
    let trimmed_end = text.trim_end().len();
    let before = match &params {
        Some(p) => &text[keyword_end..p.start],
        None => &text[keyword_end..trimmed_end],
    };
    let after = params.as_ref().map_or("", |p| &text[p.end..trimmed_end.max(p.end)]);
    let summary = if !before.trim().is_empty() || !after.trim().is_empty() {
        let from = if !before.trim().is_empty() {
            keyword_end + before.len() - before.trim_start().len()
        } else {
            let p = params.as_ref().expect("text after the attributes");
            p.end + after.len() - after.trim_start().len()
        };
        let to = if !after.trim().is_empty() { trimmed_end } else { keyword_end + before.trim_end().len() };
        Some(from..to)
    } else {
        None
    };
    Some(SpoilerOpener { params, open, summary, keyword_end })
}
