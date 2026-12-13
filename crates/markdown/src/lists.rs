//! List markers as the live preview shows them: ordered lists numbered the way they render, and
//! bullets that change shape with depth.
//!
//! Ported from HackDesk's `list-markers.ts` and `getBulletStyle` in `task-list-widgets.ts`.

use std::ops::Range;

/// How an ordered list marker shows when its line is not being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderedMarker {
    /// Line number, counting from 1.
    pub line: usize,
    /// The marker in the note, like `1.`, as byte offsets in the whole text.
    pub range: Range<usize>,
    /// The number it renders as, with its delimiter: `2.` for the second `1.`.
    pub display: String,
    /// Indent columns, a tab counting 4.
    pub indent: usize,
    /// Nesting level: two columns of indent each.
    pub depth: usize,
}

/// `1. ` or `1) ` after any indent: (indent, digits, delimiter).
fn ordered_marker(line: &str) -> Option<(&str, &str, char)> {
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    let digits_len = body.bytes().take_while(u8::is_ascii_digit).count();
    let delimiter = body[digits_len..].chars().next().filter(|c| matches!(c, '.' | ')'))?;
    let after = &body[digits_len + 1..];
    (digits_len > 0 && after.starts_with(char::is_whitespace))
        .then(|| (indent, &body[..digits_len], delimiter))
}

fn indent_columns(indent: &str) -> usize {
    indent.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// The ordered list markers of a note with the numbers they render as. HackMD numbers a list from
/// its first marker, so `57.` `1.` `1.` shows as 57, 58, 59. A blank line or unindented text ends
/// the list; each depth counts on its own.
pub fn ordered_markers(text: &str) -> Vec<OrderedMarker> {
    let mut markers = Vec::new();
    // The last number at each depth, `None` where no list at that depth is open.
    let mut levels: Vec<Option<u64>> = Vec::new();
    let mut line_start = 0;
    for (index, line) in text.split('\n').enumerate() {
        let start = line_start;
        line_start += line.len() + 1;
        let Some((indent, digits, delimiter)) = ordered_marker(line) else {
            let continues = !line.trim().is_empty() && line.starts_with(char::is_whitespace);
            if !continues {
                levels.clear();
            }
            continue;
        };
        let columns = indent_columns(indent);
        let depth = columns / 2;
        levels.resize(depth + 1, None);
        let value = match levels[depth] {
            Some(previous) => previous + 1,
            None => digits.parse().unwrap_or(u64::MAX),
        };
        levels[depth] = Some(value);
        let from = start + indent.len();
        markers.push(OrderedMarker {
            line: index + 1,
            range: from..from + digits.len() + 1,
            display: format!("{value}{delimiter}"),
            indent: columns,
            depth,
        });
    }
    markers
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulletStyle {
    Disc,
    Circle,
    Square,
}

/// The bullet for a list depth: disc, circle, square, then again, like nested HTML lists.
pub fn bullet_style(depth: usize) -> BulletStyle {
    [BulletStyle::Disc, BulletStyle::Circle, BulletStyle::Square][depth % 3]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn displays(lines: &[&str]) -> Vec<String> {
        ordered_markers(&lines.join("\n")).into_iter().map(|m| m.display).collect()
    }

    // list-markers.test.ts: "renders repeated one markers as sequential display numbers"
    #[test]
    fn renders_repeated_one_markers_as_sequential_numbers() {
        assert_eq!(displays(&["1. First", "1. Second", "1. Third"]), ["1.", "2.", "3."]);
    }

    // list-markers.test.ts: "continues numbering from the first explicit offset"
    #[test]
    fn continues_numbering_from_the_first_explicit_offset() {
        assert_eq!(displays(&["57. foo", "1. bar", "1. baz"]), ["57.", "58.", "59."]);
    }

    // list-markers.test.ts: "resets numbering after a blank line and tracks nested levels separately"
    #[test]
    fn resets_after_a_blank_line_and_tracks_nested_levels_separately() {
        assert_eq!(
            displays(&["1. Parent", "  1. Child", "  1. Child again", "1. Parent again", "", "1. Reset"]),
            ["1.", "1.", "2.", "2.", "1."]
        );
    }

    // list-markers.test.ts: "resets numbering after ordinary text but preserves indented continuations"
    #[test]
    fn resets_after_ordinary_text_but_keeps_indented_continuations() {
        assert_eq!(
            displays(&["1. First", "  continued paragraph", "1. Second", "plain paragraph", "1. Reset"]),
            ["1.", "2.", "1."]
        );
    }

    // list-markers.test.ts: "ignores bullets and task markers while tracking ordered levels"
    #[test]
    fn ignores_bullets_and_task_markers_while_tracking_ordered_levels() {
        assert_eq!(
            displays(&[
                "- Bullet",
                "1. Ordered",
                "- [ ] Task",
                "1. Ordered again",
                "  1. Nested",
                "  - Bullet child",
                "  1. Nested again",
            ]),
            ["1.", "1.", "1.", "2."]
        );
    }

    // list-markers.test.ts: "cycle disc, circle, square by list depth like nested HTML lists"
    #[test]
    fn bullets_cycle_disc_circle_square_by_depth() {
        let styles: Vec<_> = (0..5).map(bullet_style).collect();
        use BulletStyle::*;
        assert_eq!(styles, [Disc, Circle, Square, Disc, Circle]);
    }

    // Added in the port: offsets, delimiters and tabs.
    #[test]
    fn reports_where_each_marker_is() {
        let markers = ordered_markers("a\n\n\t3) x");
        assert_eq!(markers.len(), 1);
        let m = &markers[0];
        assert_eq!((m.line, m.range.clone(), m.display.as_str(), m.indent, m.depth), (3, 4..6, "3)", 4, 2));
        assert!(ordered_markers("1.x\n1.").is_empty());
    }
}
