//! What kind of HackMD line a line is, with its inline marks and hidden delimiters.
//!
//! Ported from HackDesk's `hfm-line-decorations.ts` and `hfm-patterns.ts`.

use super::blocks::{ALERT_LINE, CONTAINER_LINE};
use super::inline::{hidden_ranges, inline_marks};
use super::{Hidden, InlineMark, RICH_FENCE_LANGUAGES, capture, is_match, regex};
use fancy_regex::Regex;
use std::sync::LazyLock;

/// A fence opener: the fence, an optional language, and the rest.
pub(crate) static FENCE_OPEN: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(```|~~~)\s*([A-Za-z0-9_-]+)?(.*)$"));

/// The embeds hackmd.io draws from another site: `{%youtube id %}` and the like.
pub const EXTERNAL_PROVIDERS: [&str; 7] =
    ["youtube", "vimeo", "gist", "slideshare", "speakerdeck", "pdf", "figma"];

/// What a whole line is, for its styling. A line can be more than one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// `> [!NOTE]` and the other alert types, lowercase.
    Alert(&'static str),
    /// `:::info` and the other container names.
    Container(&'static str),
    /// `###### tags: …`
    TagsLine,
    /// `[TOC]`
    Toc,
    /// A line of only `[name=…]`-style tags.
    BlockquoteMeta,
    /// `| a | b |`
    TableLine,
    /// `$$` on its own
    MathBlock,
    /// `{%youtube … %}` and the other providers.
    External(&'static str),
    /// A fence that hackmd.io draws as a diagram or other rich block: ```` ```mermaid ````.
    RichFence(&'static str),
    /// A code fence with HackMD options: ```` ```js=101 ````, ```` ```js! ````.
    CodeFenceOptions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineDecorations {
    pub kinds: Vec<LineKind>,
    pub marks: Vec<InlineMark>,
    pub hidden: Vec<Hidden>,
}

fn canonical(names: &[&'static str], found: &str) -> Option<&'static str> {
    names.iter().find(|n| n.eq_ignore_ascii_case(found)).copied()
}

/// Everything HackMD-specific about one line.
pub fn line_decorations(text: &str) -> LineDecorations {
    static EXTERNAL: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"(?i)^\{%(youtube|vimeo|gist|slideshare|speakerdeck|pdf|figma)\s+(.+?)\s*%\}$")
    });
    static TAGS: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^#{6}\s+tags:"));
    static TOC: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^\[toc\]$"));
    static META: LazyLock<Regex> =
        LazyLock::new(|| regex(r"^\[[^\]]+=[^\]]+\](?:\s+\[[^\]]+=[^\]]+\])*\s*$"));
    static QUOTE_META: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^>\s*(?:\[[a-z]+=[^\]]+\]\s*)+$"));
    static TABLE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\|.*\|$"));

    let trimmed = text.trim();
    let mut kinds = Vec::new();
    if let Some(found) = capture(&ALERT_LINE, text) {
        kinds.extend(
            canonical(&["note", "tip", "important", "warning", "caution"], &found[1]).map(LineKind::Alert),
        );
    }
    if let Some(found) = capture(&CONTAINER_LINE, text) {
        kinds.extend(
            canonical(&["info", "success", "warning", "danger", "spoiler"], &found[1])
                .map(LineKind::Container),
        );
    }
    if is_match(&TAGS, text) {
        kinds.push(LineKind::TagsLine);
    }
    if is_match(&TOC, trimmed) || trimmed == "[[toc]]" {
        kinds.push(LineKind::Toc);
    }
    if is_match(&META, trimmed) || is_match(&QUOTE_META, trimmed) {
        kinds.push(LineKind::BlockquoteMeta);
    }
    if is_match(&TABLE, trimmed) {
        kinds.push(LineKind::TableLine);
    }
    if trimmed == "$$" {
        kinds.push(LineKind::MathBlock);
    }
    if let Some(found) = capture(&EXTERNAL, trimmed) {
        kinds.extend(canonical(&EXTERNAL_PROVIDERS, &found[1]).map(LineKind::External));
    }
    if let Some(found) = capture(&FENCE_OPEN, text) {
        let language = found.get(2).map_or(String::new(), |l| l.as_str().to_lowercase());
        let meta = found.get(3).map_or("", |m| m.as_str());
        if let Some(rich) = canonical(&RICH_FENCE_LANGUAGES, &language) {
            kinds.push(LineKind::RichFence(rich));
        } else if meta.contains(['=', '!', '[']) {
            kinds.push(LineKind::CodeFenceOptions);
        }
    }
    LineDecorations { kinds, marks: inline_marks(text), hidden: hidden_ranges(text) }
}
