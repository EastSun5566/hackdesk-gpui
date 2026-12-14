//! The table widget: a GFM table drawn as a grid while the cursor is outside it, as HackDesk's
//! `hackmd-tables.ts` draws it. Each cell shows its Markdown with `tables::cell_line` and keeps
//! its source range, so a click lands on the right source offset.
//!
//! Columns start at their widest cell (at least 8rem, as HackDesk's CSS sets) and stretch or
//! shrink in proportion to fill the width; cells wrap within their column.

use super::text_run;
use crate::display::DisplayLine;
use crate::markdown::{Block, TableBlock, tables};
use crate::theme::{ActiveTheme, Colors, Theme};
use gpui::{
    App, BorderStyle, Bounds, Corners, Pixels, Point, SharedString, TextAlign, TextRun, Window, WrappedLine,
    fill, point, px, quad, size,
};
use std::ops::Range;

const CELL_PADDING: Point<Pixels> = Point { x: px(10.), y: px(7.) };
const MIN_COLUMN: Pixels = px(128.);
const RADIUS: Pixels = px(6.);

fn font_size() -> Pixels {
    px(Theme::BASE)
}

fn line_height() -> Pixels {
    font_size() * 1.5
}

pub(super) struct Cell {
    pub bounds: Bounds<Pixels>,
    text: WrappedLine,
    display: DisplayLine,
    /// The cell's Markdown in the source.
    pub source: Range<usize>,
}

impl Cell {
    fn text_origin(&self) -> Point<Pixels> {
        self.bounds.origin + CELL_PADDING
    }
}

pub(super) struct Grid {
    pub bounds: Bounds<Pixels>,
    /// Row by row, header first.
    pub cells: Vec<Vec<Cell>>,
}

/// The height a table will take before it is shaped: one line per row.
pub(super) fn estimate_height(table: &TableBlock) -> Pixels {
    (line_height() + CELL_PADDING.y * 2.) * table.rows.len() as f32 + px(2.)
}

fn runs(display: &DisplayLine, header: bool, colors: &Colors) -> Vec<TextRun> {
    display
        .runs
        .iter()
        .map(|&(len, mut style)| {
            style.strong |= header;
            text_run(style, Block::Paragraph, len, colors)
        })
        .collect()
}

/// Lays out `table` with its top-left at `origin`, `width` wide.
pub(super) fn lay_out(
    table: &TableBlock,
    text: &str,
    origin: Point<Pixels>,
    width: Pixels,
    colors: &Colors,
    window: &mut Window,
) -> Grid {
    let displays: Vec<Vec<DisplayLine>> = table
        .rows
        .iter()
        .map(|row| row.iter().map(|c| tables::cell_line(&text[c.clone()])).collect())
        .collect();
    let columns = table.rows.first().map_or(0, Vec::len);

    // Each column's natural width: its widest cell on one line.
    let mut natural = vec![MIN_COLUMN; columns];
    for (r, row) in displays.iter().enumerate() {
        for (c, display) in row.iter().enumerate() {
            let line = window.text_system().shape_line(
                SharedString::from(display.text.clone()),
                font_size(),
                &runs(display, r == 0, colors),
                None,
            );
            natural[c] = natural[c].max(line.width() + CELL_PADDING.x * 2.);
        }
    }
    // Stretch or shrink every column alike to fill the width inside the frame.
    let inner = width - px(2.);
    let total: Pixels = natural.iter().copied().sum();
    let scale = if total > px(0.) { inner / total } else { 1. };
    let widths: Vec<Pixels> = natural.iter().map(|w| *w * scale).collect();

    let mut cells = Vec::new();
    let mut y = origin.y + px(1.);
    for (r, row) in displays.into_iter().enumerate() {
        let mut x = origin.x + px(1.);
        let mut shaped = Vec::new();
        let mut height = line_height();
        for (c, display) in row.into_iter().enumerate() {
            let wrap = (widths[c] - CELL_PADDING.x * 2.).max(px(1.));
            let text = window
                .text_system()
                .shape_text(
                    SharedString::from(display.text.clone()),
                    font_size(),
                    &runs(&display, r == 0, colors),
                    Some(wrap),
                    None,
                )
                .ok()
                .and_then(|mut lines| if lines.is_empty() { None } else { Some(lines.remove(0)) })
                .unwrap_or_default();
            if !display.text.is_empty() {
                height = height.max(text.size(line_height()).height);
            }
            shaped.push((x, widths[c], text, display, table.rows[r][c].clone()));
            x += widths[c];
        }
        let row_height = height + CELL_PADDING.y * 2.;
        cells.push(
            shaped
                .into_iter()
                .map(|(x, w, text, display, source)| Cell {
                    bounds: Bounds::new(point(x, y), size(w, row_height)),
                    text,
                    display,
                    source,
                })
                .collect::<Vec<_>>(),
        );
        y += row_height;
    }
    let bounds = Bounds::new(origin, size(width, y + px(1.) - origin.y));
    Grid { bounds, cells }
}

impl Grid {
    /// The source offset a click at `p` means, if it is on a cell.
    pub fn offset_at(&self, p: Point<Pixels>) -> Option<usize> {
        let cell = self.cells.iter().flatten().find(|c| c.bounds.contains(&p))?;
        let d = if cell.display.text.is_empty() {
            0
        } else {
            cell.text.closest_index_for_position(p - cell.text_origin(), line_height()).unwrap_or_else(|i| i)
        };
        Some(cell.source.start + cell.display.to_source(d))
    }

    pub fn paint(&self, window: &mut Window, cx: &mut App) {
        let colors = cx.colors().clone();
        let border = colors.border_default;
        window.paint_quad(quad(
            self.bounds,
            RADIUS,
            colors.background_default,
            px(1.),
            border,
            BorderStyle::Solid,
        ));
        // The header's fill, rounded at the frame's top corners.
        if let Some(header) = self.cells.first().and_then(|row| row.first()) {
            let top = Bounds::from_corners(
                self.bounds.origin + point(px(1.), px(1.)),
                point(self.bounds.right() - px(1.), header.bounds.bottom()),
            );
            let corners =
                Corners { top_left: RADIUS - px(1.), top_right: RADIUS - px(1.), ..Corners::default() };
            window.paint_quad(fill(top, colors.code_background).corner_radii(corners));
        }
        // Rules between rows and between columns.
        for row in self.cells.iter().take(self.cells.len().saturating_sub(1)) {
            if let Some(cell) = row.first() {
                let y = cell.bounds.bottom();
                let rule =
                    Bounds::new(point(self.bounds.left(), y - px(0.5)), size(self.bounds.size.width, px(1.)));
                window.paint_quad(fill(rule, border));
            }
        }
        if let Some(row) = self.cells.first() {
            for cell in row.iter().take(row.len().saturating_sub(1)) {
                let x = cell.bounds.right();
                let rule =
                    Bounds::new(point(x - px(0.5), self.bounds.top()), size(px(1.), self.bounds.size.height));
                window.paint_quad(fill(rule, border));
            }
        }
        for cell in self.cells.iter().flatten() {
            let origin = cell.text_origin();
            let _ = cell.text.paint_background(origin, line_height(), TextAlign::Left, None, window, cx);
            let _ = cell.text.paint(origin, line_height(), TextAlign::Left, None, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::FontWeight;

    #[test]
    fn header_cells_are_bold_and_body_cells_keep_their_styles() {
        let header = runs(&tables::cell_line("Name"), true, &Colors::light());
        assert_eq!(header[0].font.weight, FontWeight::BOLD);
        let body = runs(&tables::cell_line("a **b**"), false, &Colors::light());
        let weights: Vec<_> = body.iter().map(|r| r.font.weight).collect();
        assert_eq!(weights, [FontWeight::NORMAL, FontWeight::BOLD]);
    }
}
