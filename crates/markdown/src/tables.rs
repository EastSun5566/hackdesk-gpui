//! Tables as rows of cells, for the table widget: read a table's lines into cells and write
//! edited cells back as Markdown.
//!
//! Ported from the model helpers in HackDesk's `hackmd-tables.ts`.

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
}
