//! What the live preview needs to know about a whole note, read in one pass: its HackMD blocks,
//! its image lines, its front matter and the lines that are code.
//!
//! Ported from HackDesk's `hfm-document-index.ts` and parts of `hfm-blocks.ts` and
//! `hfm-decoration-ranges.ts`. Line numbers count from 1.

use crate::hfm::{BlockRange, Image, ImageSize, SizeUnit, block_ranges, parse_image_line};
use pulldown_cmark::{Event, Parser, Tag};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;

/// An image that fills its own line.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageLine {
    pub line: usize,
    /// Where the line ends, as a byte offset in the note.
    pub line_end: usize,
    pub image: Image,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentIndex {
    pub blocks: Vec<BlockRange>,
    pub images: Vec<ImageLine>,
}

impl DocumentIndex {
    /// Reads a note. The editor keeps the result until the text changes.
    pub fn new(text: &str) -> Self {
        let lines: Vec<&str> = text.split('\n').collect();
        let mut images = Vec::new();
        let mut line_start = 0;
        for (index, line) in lines.iter().enumerate() {
            let line_end = line_start + line.len();
            if let Some(image) = parse_image_line(line) {
                images.push(ImageLine { line: index + 1, line_end, image });
            }
            line_start = line_end + 1;
        }
        DocumentIndex { blocks: block_ranges(&lines), images }
    }
}

/// The front matter's lines: a `---` first line through the next `---` line.
pub fn front_matter_lines(text: &str) -> Option<RangeInclusive<usize>> {
    let mut lines = text.split('\n');
    if lines.next()?.trim() != "---" {
        return None;
    }
    let end = lines.position(|l| l.trim() == "---")?;
    Some(1..=end + 2)
}

/// Where the cursor starts in a note: after its front matter, so the metadata stays folded.
pub fn initial_cursor(text: &str) -> usize {
    let Some(lines) = front_matter_lines(text) else {
        return 0;
    };
    let starts = line_starts(text);
    match starts.get(*lines.end()) {
        Some(next) => *next,
        None => text.len(),
    }
}

/// The lines of fenced and indented code blocks.
pub fn code_lines(text: &str) -> BTreeSet<usize> {
    let starts = line_starts(text);
    let mut lines = BTreeSet::new();
    for (event, range) in Parser::new(text).into_offset_iter() {
        if let Event::Start(Tag::CodeBlock(_)) = event {
            lines.extend(
                line_of(&starts, range.start)
                    ..=line_of(&starts, range.end.saturating_sub(1).max(range.start)),
            );
        }
    }
    lines
}

/// The images the preview draws as figures. Code and front matter show their source as written,
/// so an image-looking line there stays text.
pub fn image_figures(text: &str, index: &DocumentIndex) -> Vec<ImageLine> {
    let front_matter = front_matter_lines(text);
    let code = code_lines(text);
    index
        .images
        .iter()
        .filter(|i| !front_matter.as_ref().is_some_and(|f| f.contains(&i.line)) && !code.contains(&i.line))
        .cloned()
        .collect()
}

/// The size an image is drawn at before it loads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImageBox {
    pub width: Option<ImageSize>,
    /// Only pixels: a percentage height has nothing to resolve against in the editor.
    pub height: Option<f64>,
}

/// Sizes an image the way HackMD does: a given width or height is the drawn size, so a small image
/// scales up, and a missing side follows the aspect ratio. An image with no size keeps its natural
/// size, when it is known from an earlier load, so the layout does not jump.
pub fn image_box(
    width: Option<ImageSize>,
    height: Option<ImageSize>,
    natural: Option<(f64, f64)>,
) -> ImageBox {
    let pixel_height = height.filter(|h| h.unit == SizeUnit::Px).map(|h| h.value);
    match natural {
        Some((w, h)) if width.is_none() && height.is_none() => {
            ImageBox { width: Some(ImageSize { value: w, unit: SizeUnit::Px }), height: Some(h) }
        }
        _ => ImageBox { width, height: pixel_height },
    }
}

/// Byte offsets where each line starts.
pub(crate) fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect()
}

/// The line, counting from 1, that holds `offset`.
pub(crate) fn line_of(starts: &[usize], offset: usize) -> usize {
    starts.partition_point(|&s| s <= offset)
}

#[cfg(test)]
mod tests;
