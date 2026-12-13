//! hackdesk-gpui: a minimal raw-Markdown live preview editor on GPUI.
//!
//! The logic lives in workspace crates, re-exported here under their prototype names:
//! - `document` (`hackdesk-document`): the source text, selection and undo. No GUI.
//! - `markdown` (`hackdesk-markdown`): which lines are headings, quotes, code; which ranges are
//!   styled or syntax.
//! - `display` (`hackdesk_markdown::display`): one source line to the text drawn, with syntax
//!   hidden, and offsets both ways.
//!
//! This crate adds the GPUI parts:
//! - `completion`: the completion menu's state.
//! - `editor`: the GPUI view and element that draw it all and take input.
//! - `rich`: Mermaid diagrams and math drawn as pictures.
//! - `workbench`: a window's sidebar, tabs and editors over a Local Vault folder.

pub use hackdesk_document as document;
pub use hackdesk_markdown as markdown;
pub use hackdesk_markdown::display;
pub use hackdesk_search as search;
pub use hackdesk_vault as vault;

pub mod completion;
pub mod editor;
pub mod palette;
pub mod rich;
pub mod workbench;
