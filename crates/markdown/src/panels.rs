//! Blocks drawn as panels, and the gaps around them.
//!
//! Ported from HackDesk's `block-spacing.ts`. Code fences, `:::` containers, front matter, and
//! blockquotes and alerts with their bar are panels. Markdown lets a panel start right under a
//! heading, a paragraph or another panel, so the editor adds a small gap on each side that touches
//! a non-blank line. A blank line already gives that space.

use crate::hfm::BlockKind;
use crate::index::{DocumentIndex, front_matter_lines, line_of, line_starts};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// The lines of every panel, in order. Line numbers count from 1.
pub fn panel_lines(text: &str, index: &DocumentIndex) -> Vec<RangeInclusive<usize>> {
    let starts = line_starts(text);
    let front_matter = front_matter_lines(text);
    let after_front_matter = |line: usize| front_matter.as_ref().is_none_or(|f| line > *f.end());
    let mut panels: Vec<_> = front_matter.clone().into_iter().collect();
    let mut fenced = BTreeSet::new();
    let mut quote_depth = 0;

    for (event, range) in Parser::new(text).into_offset_iter() {
        let lines =
            || line_of(&starts, range.start)..=line_of(&starts, range.end.saturating_sub(1).max(range.start));
        match event {
            Event::Start(Tag::BlockQuote(_)) => {
                // Blocks nested in a quote share its bar; only the outermost quote is spaced.
                if quote_depth == 0 && after_front_matter(*lines().start()) {
                    panels.push(lines());
                }
                quote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => quote_depth -= 1,
            Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(_)))
                if quote_depth == 0 && after_front_matter(*lines().start()) =>
            {
                fenced.extend(lines());
                panels.push(lines());
            }
            _ => {}
        }
    }
    // A `:::` example inside a code fence is code, not a container.
    panels.extend(
        index
            .blocks
            .iter()
            .filter(|b| b.kind == BlockKind::Container && !fenced.contains(&b.start_line))
            .map(|b| b.start_line..=b.end_line),
    );
    panels.sort_by_key(|p| *p.start());
    panels
}

/// Where gaps go: lines with a gap above them, and lines with a gap below them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelGaps {
    pub above: Vec<usize>,
    pub below: Vec<usize>,
}

/// The gaps that space panels from the lines they touch. Two touching panels get one gap, not two.
pub fn panel_gaps(text: &str, index: &DocumentIndex) -> PanelGaps {
    let lines: Vec<&str> = text.split('\n').collect();
    let blank = |line: usize| lines[line - 1].trim().is_empty();
    let panels = panel_lines(text, index);
    let mut above = BTreeSet::new();
    let mut below = BTreeSet::new();
    for (i, panel) in panels.iter().enumerate() {
        let (start, end) = (*panel.start(), *panel.end());
        // A fence inside a container sits on the container's tint; a gap would cut a hole in it.
        let nested = panels
            .iter()
            .enumerate()
            .any(|(j, outer)| j != i && outer.start() <= &start && outer.end() >= &end);
        if nested {
            continue;
        }
        if start > 1 && !blank(start - 1) {
            above.insert(start);
        }
        if end < lines.len() && !blank(end + 1) {
            below.insert(end);
        }
    }
    // The gap above the next panel already separates the two.
    for line in &above {
        below.remove(&(line - 1));
    }
    PanelGaps { above: above.into_iter().collect(), below: below.into_iter().collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gaps(lines: &[&str]) -> (Vec<usize>, Vec<usize>) {
        let text = lines.join("\n");
        let PanelGaps { above, below } = panel_gaps(&text, &DocumentIndex::new(&text));
        (above, below)
    }

    // block-spacing.test.ts: "spaces panels from touching lines, with one gap between touching panels"
    #[test]
    fn spaces_panels_from_touching_lines_with_one_gap_between_panels() {
        let lines = ["## Green", "```", ":::success", ":::", "```", ":::success", "Yay", ":::", "After"];
        assert_eq!(gaps(&lines), (vec![2, 6], vec![8]));
    }

    // block-spacing.test.ts: "adds nothing where a blank line already separates the panel"
    #[test]
    fn adds_nothing_where_a_blank_line_separates_the_panel() {
        assert_eq!(gaps(&["Intro", "", "```js", "a", "```", "", "Outro"]), (vec![], vec![]));
    }

    // block-spacing.test.ts: "spaces blockquotes and alerts from touching lines"
    #[test]
    fn spaces_blockquotes_and_alerts_from_touching_lines() {
        assert_eq!(gaps(&["Intro", "> quote", "> more", "> [!NOTE]"]), (vec![2], vec![]));
        let lazy = ["## Note", "> [!NOTE]", "> Text", "Lazy continuation stays in the quote", "", "Next"];
        assert_eq!(gaps(&lazy), (vec![2], vec![]));
        assert_eq!(gaps(&["> quote", "```", "code", "```"]), (vec![2], vec![]));
    }

    // block-spacing.test.ts: "leaves fences inside a container alone"
    #[test]
    fn leaves_fences_inside_a_container_alone() {
        assert_eq!(gaps(&[":::info", "```", "a", "```", ":::"]), (vec![], vec![]));
    }

    // Added in the port: front matter is a panel, and blocks in it are not.
    #[test]
    fn spaces_front_matter_and_ignores_blocks_inside_it() {
        assert_eq!(gaps(&["---", "> not a quote", "---", "Text"]), (vec![], vec![3]));
    }

    // Added in the port: a quote inside a quote shares its bar and its gap.
    #[test]
    fn spaces_a_nested_quote_once() {
        assert_eq!(gaps(&["Intro", "> > nested"]), (vec![2], vec![]));
    }

    // Added in the port: a `:::` line inside a fence opens no container, even with no closer.
    #[test]
    fn ignores_a_container_opener_inside_a_fence() {
        assert_eq!(gaps(&["Intro", "```", ":::info", "```", "After"]), (vec![2], vec![4]));
    }
}
