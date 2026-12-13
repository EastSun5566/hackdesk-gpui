//! `$…$` and `$$…$$` math within one line.
//!
//! Ported from HackDesk's `inline-math.ts`.

use super::{captures, regex};
use fancy_regex::Regex;
use std::sync::LazyLock;

/// A math span of one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineMath {
    /// From the opening delimiter to just past the closing one.
    pub range: std::ops::Range<usize>,
    /// The TeX between the delimiters.
    pub source: String,
    /// `$$…$$` on one line: hackmd.io renders it as display math, `$…$` as inline math.
    pub display: bool,
}

/// `$$…$$` within a line. The delimiters must not be escaped, and the body must not be empty.
static DISPLAY: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?<![\\$])\$\$(?!\$)((?:\\.|[^\n\\$]|\$(?!\$))+?)\$\$(?!\$)"));
/// `$…$`: no space just inside either delimiter, and no `$` beside them, so `$$` never reads as
/// two.
static INLINE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?<![\\$])\$(?![\s$])((?:\\.|[^\n$\\])+?)(?<!\s)\$(?!\$)"));

/// The math spans of one line, display (`$$…$$`) first and `$…$` in the text between them,
/// sorted by position.
pub fn find_inline_math(text: &str) -> Vec<InlineMath> {
    let mut found: Vec<InlineMath> = captures(&DISPLAY, text)
        .filter(|c| !c[1].trim().is_empty())
        .map(|c| InlineMath {
            range: c.get(0).expect("the whole match").range(),
            source: c[1].trim().to_owned(),
            display: true,
        })
        .collect();
    let display: Vec<_> = found.iter().map(|m| m.range.clone()).collect();
    for c in captures(&INLINE, text) {
        let range = c.get(0).expect("the whole match").range();
        if !super::overlaps(&range, &display) {
            found.push(InlineMath { range, source: c[1].to_owned(), display: false });
        }
    }
    found.sort_by_key(|m| m.range.start);
    found
}

#[cfg(test)]
mod tests {
    //! Ported from HackDesk's `inline-math.test.ts`.

    use super::*;

    fn math(range: std::ops::Range<usize>, source: &str, display: bool) -> InlineMath {
        InlineMath { range, source: source.into(), display }
    }

    // inline-math.test.ts: "finds $…$ as inline math"
    #[test]
    fn dollar_pairs_are_inline_math() {
        assert_eq!(
            find_inline_math(r"The Gamma function is $\Gamma(n)$."),
            [math(22..33, r"\Gamma(n)", false)]
        );
    }

    // inline-math.test.ts: "finds $$…$$ on one line as display math, not as $ around $…$"
    #[test]
    fn double_dollars_on_one_line_are_display_math() {
        assert_eq!(find_inline_math("$$E = mc^2$$"), [math(0..12, "E = mc^2", true)]);
        assert_eq!(
            find_inline_math("Energy $$ E = mc^2 $$ and $x$."),
            [math(7..21, "E = mc^2", true), math(26..29, "x", false)]
        );
    }

    // inline-math.test.ts: "skips escaped, empty and spaced delimiters"
    #[test]
    fn escaped_empty_and_spaced_delimiters_are_skipped() {
        for text in [r"\$$x$$", "$$ $$ and $$", "costs $5 and $6", "a lone $$ opener"] {
            assert!(find_inline_math(text).is_empty(), "{text}");
        }
    }
}
