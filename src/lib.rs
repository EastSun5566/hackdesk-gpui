//! hackdesk-gpui: a minimal raw-Markdown live preview editor on GPUI.
//!
//! Modules, from the bottom up:
//! - `document`: the source text, selection and undo. No GUI.
//! - `markdown`: which lines are headings, quotes, code; which ranges are styled or syntax.
//! - `display`: one source line to the text drawn, with syntax hidden, and offsets both ways.
//! - `editor`: the GPUI view and element that draw it all and take input.

pub mod display;
pub mod document;
pub mod editor;
pub mod markdown;
pub mod rich;
