//! Inline HTML in a note, shown the way hackmd.io shows it: the formatting tags its sanitizer
//! allows render as formatting, and their tags hide away from the cursor like `**`.
//!
//! Ported from HackDesk's `inline-html.ts`. Nothing here creates HTML from the note; the result
//! is ranges, and the only attributes carried over are a colour or background colour from
//! `style` and an abbreviation's `title`.

use super::images::html_attributes;
use super::{Hidden, HiddenWidget, InlineMark, MarkKind, captures, is_match, overlaps, regex};
use fancy_regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// Paired tags that format their contents.
fn formatting(name: &str) -> Option<MarkKind> {
    Some(match name {
        "abbr" => MarkKind::HtmlAbbr,
        "b" | "strong" => MarkKind::Strong,
        "del" | "s" | "strike" => MarkKind::Strike,
        "em" | "i" => MarkKind::Emphasis,
        "ins" => MarkKind::Insert,
        "kbd" => MarkKind::HtmlKbd,
        "mark" => MarkKind::Mark,
        "q" => MarkKind::HtmlQ,
        "small" => MarkKind::HtmlSmall,
        "span" => MarkKind::HtmlSpan,
        "sub" => MarkKind::Subscript,
        "summary" => MarkKind::HtmlSummary,
        "sup" => MarkKind::Superscript,
        "u" => MarkKind::HtmlU,
        _ => return None,
    })
}

/// Tags that only structure the note; on a line of their own they hide like other syntax.
const STRUCTURAL_TAGS: [&str; 4] = ["details", "div", "p", "center"];

static TAG: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"<(/?)([a-zA-Z][A-Za-z0-9_-]*)((?:\s+[^\s"'=<>/`]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*)\s*(/?)>"#,
    )
});

/// The formatted text and the hidden tags of a line's inline HTML.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineHtml {
    /// Sorted by position.
    pub hidden: Vec<Hidden>,
    pub marks: Vec<InlineMark>,
}

struct OpenTag<'t> {
    attributes: &'t str,
    content_from: usize,
    from: usize,
    name: String,
}

/// Reads the HTML tags of one line. Tags inside `skipped` (code spans) are left alone.
pub fn inline_html(text: &str, skipped: &[Range<usize>]) -> InlineHtml {
    let mut html = InlineHtml::default();
    let mut open: Vec<OpenTag> = Vec::new();
    for found in captures(&TAG, text) {
        let whole = found.get(0).expect("the whole match");
        let range = whole.range();
        if overlaps(&range, skipped) {
            continue;
        }
        let closing = !found[1].is_empty();
        let name = found[2].to_lowercase();
        let self_closing = !found[4].is_empty();

        if name == "br" && !closing {
            html.hidden.push(Hidden { range, widget: Some(HiddenWidget::LineBreak) });
            continue;
        }
        if STRUCTURAL_TAGS.contains(&name.as_str()) && text.trim() == whole.as_str() {
            html.hidden.push(Hidden::new(range));
            continue;
        }
        let Some(kind) = formatting(&name).filter(|_| !self_closing) else {
            continue;
        };
        if !closing {
            let attributes = found.get(3).map_or("", |a| a.as_str());
            open.push(OpenTag { attributes, content_from: range.end, from: range.start, name });
            continue;
        }
        // Close the innermost matching tag; anything opened inside it and left open stays source.
        let Some(index) = open.iter().rposition(|tag| tag.name == name) else {
            continue;
        };
        let tag = open.drain(index..).next().expect("the matching tag");
        if tag.content_from >= range.start {
            continue;
        }
        let attributes = html_attributes(tag.attributes);
        let style =
            Some(safe_style(attributes.get("style").map_or("", String::as_str))).filter(|s| !s.is_empty());
        let title = attributes.get("title").filter(|t| name == "abbr" && !t.is_empty()).cloned();
        html.marks.push(InlineMark { kind, range: tag.content_from..range.start, style, title });
        let widget = (name == "summary").then_some(HiddenWidget::Disclosure);
        html.hidden.push(Hidden { range: tag.from..tag.content_from, widget });
        html.hidden.push(Hidden::new(range));
    }
    html.hidden.sort_by_key(|h| h.range.start);
    html
}

/// Only text and background colour survive from an inline style, and only plain colour values.
pub fn safe_style(style: &str) -> String {
    static COLOR: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(?i)^(?:#[0-9a-f]{3,8}|[a-z]{3,20}|(?:rgb|hsl)a?\(\s*[0-9.]+(?:deg|%)?(?:\s*[,\s/]\s*[0-9.]+%?){2,3}\s*\))$",
        )
    });
    let mut kept = Vec::new();
    for declaration in style.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_lowercase();
        let value = value.trim();
        if matches!(property.as_str(), "color" | "background-color" | "background") && is_match(&COLOR, value)
        {
            let property = if property == "background" { "background-color" } else { &property };
            kept.push(format!("{property}: {value}"));
        }
    }
    kept.join("; ")
}

#[cfg(test)]
mod tests;
