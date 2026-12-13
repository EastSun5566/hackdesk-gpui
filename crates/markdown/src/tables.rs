//! Tables as rows of cells, for the table widget: read a table's lines into cells and write
//! edited cells back as Markdown.
//!
//! Ported from the model helpers in HackDesk's `hackmd-tables.ts`.

use crate::display::{DisplayLine, Piece, Style};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// A table's cells. Cells keep their Markdown, escaped pipes included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub header: Vec<String>,
    /// The delimiter row's cells as written (`:---`, `---:`). A missing or empty cell is written
    /// as `---`.
    pub delimiter: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Splits a table row into trimmed cells. Outer pipes are optional, empty cells stay, and an
/// escaped `\|` is part of its cell.
///
/// ```
/// use hackdesk_markdown::tables::split_row_cells;
/// assert_eq!(split_row_cells("| a |  | b \\| c |"), ["a", "", "b \\| c"]);
/// ```
pub fn split_row_cells(line: &str) -> Vec<String> {
    let mut source = line.trim();
    source = source.strip_prefix('|').unwrap_or(source);
    source = source.strip_suffix('|').unwrap_or(source);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek().is_some() => {
                cell.push(c);
                cell.extend(chars.next());
            }
            '|' => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            _ => cell.push(c),
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

/// The byte ranges of a row's cells, trimmed, split as `split_row_cells` splits them.
///
/// ```
/// use hackdesk_markdown::tables::row_cell_ranges;
/// assert_eq!(row_cell_ranges("| a |  | b \\| c |"), [2..3, 7..7, 9..15]);
/// ```
pub fn row_cell_ranges(line: &str) -> Vec<Range<usize>> {
    let mut from = line.len() - line.trim_start().len();
    let mut to = line.trim_end().len();
    if line[from..to].starts_with('|') {
        from += 1;
    }
    if to > from && line[from..to].ends_with('|') {
        to -= 1;
    }
    let trim = |r: Range<usize>| {
        let cell = &line[r.clone()];
        let start = r.start + cell.len() - cell.trim_start().len();
        start..start.max(r.start + cell.trim_end().len())
    };
    let mut cells = Vec::new();
    let mut start = from;
    let mut chars = line[from..to].char_indices().map(|(i, c)| (from + i, c));
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '|' => {
                cells.push(trim(start..i));
                start = i + 1;
            }
            _ => {}
        }
    }
    cells.push(trim(start..to));
    cells
}

/// How a cell's Markdown is drawn in the table widget, as HackDesk draws it: inline code, links,
/// bold, strikethrough and italic, with their markers hidden. A link shows its text.
///
/// ```
/// use hackdesk_markdown::tables::cell_line;
/// assert_eq!(cell_line("**a** [docs](https://x.io)").text, "a docs");
/// ```
pub fn cell_line(raw: &str) -> DisplayLine {
    let mut out = DisplayLine::default();
    let keep = |out: &mut DisplayLine, range: Range<usize>, style: Style| {
        let start = out.text.len();
        out.push(&raw[range.clone()], style);
        out.pieces.push(Piece { source: range, display: start..out.text.len() });
    };
    let hide = |out: &mut DisplayLine, range: Range<usize>| {
        let at = out.text.len();
        out.pieces.push(Piece { source: range, display: at..at });
    };
    let mut cursor = 0;
    while let Some(token) = next_cell_token(raw, cursor) {
        if token.start > cursor {
            keep(&mut out, cursor..token.start, Style::default());
        }
        hide(&mut out, token.start..token.text.start);
        keep(&mut out, token.text.clone(), token.style);
        hide(&mut out, token.text.end..token.end);
        cursor = token.end;
    }
    if cursor < raw.len() {
        keep(&mut out, cursor..raw.len(), Style::default());
    }
    out
}

struct CellToken {
    start: usize,
    end: usize,
    text: Range<usize>,
    style: Style,
}

/// The earliest inline token at or after `from`. On a tie the first pattern wins.
fn next_cell_token(raw: &str, from: usize) -> Option<CellToken> {
    static PATTERNS: LazyLock<[(Regex, Style); 5]> = LazyLock::new(|| {
        let r = |p: &str| Regex::new(p).expect("valid pattern");
        [
            (r(r"`([^`\n]+)`"), Style { code: true, ..Style::default() }),
            (r(r"\[([^\]\n]+)\]\(([^)\s]+)\)"), Style { link: true, ..Style::default() }),
            (r(r"\*\*([^*\n]+)\*\*"), Style { strong: true, ..Style::default() }),
            (r(r"~~([^~\n]+)~~"), Style { strikethrough: true, ..Style::default() }),
            // Italic text is the second group: the first is the character before the `*`.
            (r(r"(^|[^*])\*([^*\n]+)\*(?!\*)"), Style { emphasis: true, ..Style::default() }),
        ]
    });
    let mut best: Option<CellToken> = None;
    for (pattern, style) in PATTERNS.iter() {
        let Ok(Some(found)) = pattern.captures_from_pos(raw, from) else { continue };
        let whole = found.get(0).expect("the whole match");
        let text = found.get(if style.emphasis { 2 } else { 1 }).expect("the text group");
        let start =
            if style.emphasis { found.get(1).map_or(whole.start(), |p| p.end()) } else { whole.start() };
        if best.as_ref().is_none_or(|b| start < b.start) {
            best = Some(CellToken { start, end: whole.end(), text: text.range(), style: *style });
        }
    }
    best
}

/// Reads a table's lines, header first. `None` without a header and a delimiter row.
pub fn parse_table(lines: &[&str]) -> Option<Table> {
    let [header, delimiter, rows @ ..] = lines else {
        return None;
    };
    Some(Table {
        header: split_row_cells(header),
        delimiter: split_row_cells(delimiter),
        rows: rows.iter().map(|r| split_row_cells(r)).collect(),
    })
}

/// Writes a table as Markdown. Body rows wider than the header keep their extra cells: the widget
/// does not show them, but the note keeps them.
pub fn serialize_table(table: &Table) -> String {
    let row = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let mut lines = vec![
        row(table.header.iter().map(|c| escape_cell(c)).collect()),
        row((0..table.header.len())
            .map(|i| table.delimiter.get(i).filter(|d| !d.is_empty()).map_or("---", |d| d).to_owned())
            .collect()),
    ];
    for cells in &table.rows {
        let width = table.header.len().max(cells.len());
        lines.push(row((0..width).map(|i| escape_cell(cells.get(i).map_or("", |c| c))).collect()));
    }
    lines.join("\n")
}

/// The widget shows header-width rows without the delimiter. An edit puts the shown cells over the
/// table's current source, which keeps column alignment and cells beyond the header.
pub fn merge_shown_cells(source: Option<&Table>, shown: Table) -> Table {
    let Some(source) = source else {
        return shown;
    };
    let rows = shown
        .rows
        .into_iter()
        .enumerate()
        .map(|(i, mut row)| {
            if let Some(extra) = source.rows.get(i).and_then(|r| r.get(row.len()..)) {
                row.extend_from_slice(extra);
            }
            row
        })
        .collect();
    Table { header: shown.header, delimiter: source.delimiter.clone(), rows }
}

/// A cell on one line, with its pipes escaped.
fn escape_cell(text: &str) -> String {
    let text = text.replace("\r\n", " ").replace('\n', " ");
    let mut out = String::with_capacity(text.len());
    let mut previous = None;
    for c in text.chars() {
        if c == '|' && previous != Some('\\') {
            out.push('\\');
        }
        out.push(c);
        previous = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| c.to_string()).collect()
    }

    // hackmd-tables.test.ts: "keeps empty cells and escaped pipes when splitting rows"
    #[test]
    fn keeps_empty_cells_and_escaped_pipes_when_splitting_rows() {
        assert_eq!(split_row_cells(r"| A |  | escaped \| pipe |"), ["A", "", r"escaped \| pipe"]);
    }

    // hackmd-tables.test.ts: "serializes uneven rows without dropping columns"
    #[test]
    fn serializes_uneven_rows_without_dropping_columns() {
        let table = Table {
            header: strings(&["Name", "Value", "Notes"]),
            delimiter: vec![],
            rows: vec![strings(&["Alpha", "1"]), strings(&["Beta", "2", "has | pipe"])],
        };
        assert_eq!(
            serialize_table(&table),
            [
                "| Name | Value | Notes |",
                "| --- | --- | --- |",
                "| Alpha | 1 |  |",
                r"| Beta | 2 | has \| pipe |"
            ]
            .join("\n")
        );
    }

    // hackmd-tables.test.ts: "keeps the delimiter cells as written"
    #[test]
    fn keeps_the_delimiter_cells_as_written() {
        let table = Table {
            header: strings(&["Left", "Center", "Right", "Plain"]),
            delimiter: strings(&[":---", ":---:", "---:", ""]),
            rows: vec![strings(&["a", "b", "c", "d"])],
        };
        assert_eq!(
            serialize_table(&table),
            ["| Left | Center | Right | Plain |", "| :--- | :---: | ---: | --- |", "| a | b | c | d |"]
                .join("\n")
        );
    }

    // hackmd-tables.test.ts: "keeps body cells beyond the header width"
    #[test]
    fn keeps_body_cells_beyond_the_header_width() {
        let table = Table {
            header: strings(&["A", "B"]),
            delimiter: vec![],
            rows: vec![strings(&["1", "2", "3", "surplus has | pipe"])],
        };
        assert_eq!(
            serialize_table(&table),
            ["| A | B |", "| --- | --- |", r"| 1 | 2 | 3 | surplus has \| pipe |"].join("\n")
        );
    }

    // Added in the port: an edit round-trips through the source table.
    #[test]
    fn merges_shown_cells_over_the_source() {
        let source = parse_table(&["| A | B |", "| :- | -: |", "| 1 | 2 | extra |"]).unwrap();
        let shown = Table {
            header: strings(&["A", "B"]),
            delimiter: vec![],
            rows: vec![strings(&["one\ntwo", "2"])],
        };
        assert_eq!(
            serialize_table(&merge_shown_cells(Some(&source), shown)),
            ["| A | B |", "| :- | -: |", "| one two | 2 | extra |"].join("\n")
        );
        assert_eq!(parse_table(&["| A |"]), None);
    }

    /// The drawn text of each styled run of a cell.
    fn styled(raw: &str, pick: fn(&Style) -> bool) -> Vec<String> {
        let line = cell_line(raw);
        let mut at = 0;
        let mut found = Vec::new();
        for (len, style) in &line.runs {
            if pick(style) {
                found.push(line.text[at..at + len].to_string());
            }
            at += len;
        }
        found
    }

    // MarkdownEditor.test.tsx: "renders table cell inline markdown without changing the source"
    #[test]
    fn renders_table_cell_inline_markdown_without_changing_the_source() {
        let raw = "**strong** *em* ~~gone~~ `code` [docs](https://example.com/docs)";
        assert_eq!(styled(raw, |s| s.strong), ["strong"]);
        assert_eq!(styled(raw, |s| s.emphasis), ["em"]);
        assert_eq!(styled(raw, |s| s.strikethrough), ["gone"]);
        assert_eq!(styled(raw, |s| s.code), ["code"]);
        assert_eq!(styled(raw, |s| s.link), ["docs"]);
        assert_eq!(cell_line(raw).text, "strong em gone code docs");
    }

    // Added in the port: every drawn offset maps back into the cell's source.
    #[test]
    fn a_cell_maps_drawn_offsets_to_its_source() {
        let line = cell_line("a **b** c");
        assert_eq!(line.text, "a b c");
        assert_eq!(line.to_source(3), 5); // after "b"
        assert_eq!(line.to_source(5), 9);
        assert_eq!(line.to_display(4), 2);
        // `**` inside a word, and a lone `*`, stay text.
        assert_eq!(cell_line("2 * 3 = 6").text, "2 * 3 = 6");
        assert_eq!(cell_line("x*y*z").text, "xyz");
    }

    #[test]
    fn cell_ranges_follow_the_row_splitting() {
        let line = r"  a | b \| c |";
        let cells: Vec<_> = row_cell_ranges(line).into_iter().map(|r| &line[r]).collect();
        assert_eq!(cells, ["a", r"b \| c"]);
        assert_eq!(row_cell_ranges("|x|").first(), Some(&(1..2)));
        assert_eq!(row_cell_ranges("|").first(), Some(&(1..1)));
    }
}
