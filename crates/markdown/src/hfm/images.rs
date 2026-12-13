//! Lines that are a single image, in Markdown or HTML, with HackMD's image size syntax.
//!
//! Ported from HackDesk's `hfm-images.ts`.

use super::{capture, captures, is_match, regex};
use fancy_regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// A unit of an image side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeUnit {
    Px,
    Percent,
}

/// One side of an image: pixels, or a percentage of the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageSize {
    pub value: f64,
    pub unit: SizeUnit,
}

/// An image that fills a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub alt: String,
    pub src: String,
    pub title: Option<String>,
    pub width: Option<ImageSize>,
    pub height: Option<ImageSize>,
}

/// HackMD's image size grammar (markdown-it-imsize): `![alt](src "title" =WxH)`. The size comes
/// after the title, needs a space before `=`, and the `x` is required (`=200x`, `=x90`,
/// `=200x90`). Each side is `[0-9%]*`, so percentages work but units like `px` do not. Anything
/// else is not an image on HackMD, so it is not one here either.
static MARKDOWN_IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"^!\[((?:\\.|[^\\\]])*)\]\(\s*(<[^<>\r\n]+>|[^\s()]+(?:\([^\s()]*\)[^\s()]*)*)(?:\s+("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\((?:\\.|[^()\\])*\)))?(?:\s+=([0-9%]*)x([0-9%]*))?\s*\)$"#,
    )
});

/// Whether a source names a scheme no preview may load. Read the way a URL parser reads it: tabs
/// and line breaks anywhere, and leading controls or spaces, do not count (`jav\tascript:` is
/// `javascript:`).
fn is_unsafe_source(src: &str) -> bool {
    static UNSAFE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^(?:javascript|file|data|blob|vbscript):"));
    let normalized: String = src.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
    is_match(&UNSAFE, normalized.trim_start_matches(|c: char| c <= '\u{20}'))
}

/// Removes Markdown backslash escapes.
fn unescape_markdown(text: &str) -> String {
    static ESCAPE: LazyLock<Regex> = LazyLock::new(|| regex(r#"\\([\\`*_{}\[\]()#+\-.!"'|<>~])"#));
    ESCAPE.replace_all(text, "$1").into_owned()
}

/// A line holding only a Markdown image.
pub fn parse_markdown_image(line: &str) -> Option<Image> {
    let found = capture(&MARKDOWN_IMAGE, line.trim())?;
    let destination = &found[2];
    let src = if destination.starts_with('<') { &destination[1..destination.len() - 1] } else { destination };
    if src.is_empty() || is_unsafe_source(src) {
        return None;
    }
    let title = found.get(3).map(|t| {
        let t = t.as_str();
        unescape_markdown(&t[1..t.len() - 1])
    });
    Some(Image {
        alt: unescape_markdown(&found[1]),
        src: src.to_owned(),
        title,
        width: found.get(4).and_then(|w| parse_image_size(w.as_str())),
        height: found.get(5).and_then(|h| parse_image_size(h.as_str())),
    })
}

/// Decodes the entities an attribute value commonly holds: `&amp;`, `&lt;`, `&gt;`, quotes.
fn decode_html_entities(text: &str) -> String {
    text.split('&')
        .enumerate()
        .map(|(i, part)| {
            if i == 0 {
                return part.to_owned();
            }
            for (entity, plain) in
                [("amp;", "&"), ("lt;", "<"), ("gt;", ">"), ("quot;", "\""), ("#39;", "'"), ("#x27;", "'")]
            {
                if let Some(rest) = part.strip_prefix(entity) {
                    return format!("{plain}{rest}");
                }
            }
            format!("&{part}")
        })
        .collect()
}

/// `name="value"`, `name='value'`, `name=value` or a bare `name`.
pub(crate) static HTML_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"([^\s"'=<>/`]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?"#));

/// Attribute names (lowercase) to values, the last one winning.
pub(crate) fn html_attributes(source: &str) -> HashMap<String, String> {
    captures(&HTML_ATTRIBUTE, source)
        .map(|c| {
            let value = c.get(2).or(c.get(3)).or(c.get(4)).map_or("", |v| v.as_str());
            (c[1].to_lowercase(), value.to_owned())
        })
        .collect()
}

/// A line holding only an `<img>` tag. HackMD's sanitizer keeps src, alt, title, width and
/// height on an image, so those are the attributes read; everything else is dropped.
pub fn parse_html_image(line: &str) -> Option<Image> {
    static IMG: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^<img(\s+[^<>]*?)\s*/?>$"));
    let found = capture(&IMG, line.trim())?;
    let attributes: HashMap<String, String> = html_attributes(&found[1])
        .into_iter()
        .map(|(name, value)| (name, decode_html_entities(&value)))
        .collect();
    let src = attributes.get("src").map(|s| s.trim()).filter(|s| !s.is_empty())?;
    if is_unsafe_source(src) {
        return None;
    }
    Some(Image {
        alt: attributes.get("alt").cloned().unwrap_or_default(),
        src: src.to_owned(),
        title: attributes.get("title").filter(|t| !t.is_empty()).cloned(),
        width: attributes.get("width").and_then(|w| parse_image_size(w.trim())),
        height: attributes.get("height").and_then(|h| parse_image_size(h.trim())),
    })
}

/// A line that is a single image, in Markdown or HTML.
pub fn parse_image_line(line: &str) -> Option<Image> {
    parse_markdown_image(line).or_else(|| parse_html_image(line))
}

/// One HackMD size side: digits are pixels, a trailing `%` is a percentage of the column.
pub fn parse_image_size(value: &str) -> Option<ImageSize> {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| regex(r"^([0-9]+(?:\.[0-9]+)?)(%|px)?$"));
    let found = capture(&SIZE, value)?;
    let amount: f64 = found[1].parse().ok()?;
    if !amount.is_finite() || amount <= 0.0 {
        return None;
    }
    let unit = if found.get(2).is_some_and(|u| u.as_str() == "%") { SizeUnit::Percent } else { SizeUnit::Px };
    Some(ImageSize { value: amount, unit })
}

/// The caption shown under an image: its title, else alt text that says more than "image".
/// Alt text that only names the file or says "image" (what uploads insert) is not worth one.
pub fn image_caption(alt: &str, title: Option<&str>) -> String {
    static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            r"(?i)^(?:image|img|picture|photo|screenshot|untitled|uploading image\b.*|inserting image\b.*)$|\.(?:png|jpe?g|gif|webp|svg|bmp|tiff?|heic|avif)$",
        )
    });
    if let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) {
        return title.to_owned();
    }
    let alt = alt.trim();
    if alt.is_empty() || is_match(&PLACEHOLDER, alt) { String::new() } else { alt.to_owned() }
}

#[cfg(test)]
mod tests;
