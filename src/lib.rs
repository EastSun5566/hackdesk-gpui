//! hackdesk-rs: an experimental native port of HackDesk on GPUI.
//!
//! The logic lives in workspace crates, re-exported here under their prototype names:
//! - `document` (`hackdesk-document`): the source text, selection and undo. No GUI.
//! - `markdown` (`hackdesk-markdown`): which lines are headings, quotes, code; which ranges are
//!   styled or syntax.
//! - `display` (`hackdesk_markdown::display`): one source line to the text drawn, with syntax
//!   hidden, and offsets both ways.
//! - `search` (`hackdesk-search`): fuzzy ranking and the full-text index.
//! - `vault` (`hackdesk-vault`): Local Vault folders on disk.
//!
//! This crate adds the GPUI parts:
//! - `completion`: the completion menu's state.
//! - `dialog`: a small modal dialog that asks for text or a confirmation.
//! - `editor`: the GPUI view and element that draw it all and take input.
//! - `finder`: the Note Finder's results.
//! - `hackmd`: the HackMD account and its token, through `hackdesk-hackmd`.
//! - `palette`: Quick Open and the command palette.
//! - `rich`: Mermaid diagrams and math drawn as pictures.
//! - `settings`: HackDesk's settings file, through `hackdesk-settings`.
//! - `settings_dialog`: the settings dialog.
//! - `text_field`: a one-line text box.
//! - `theme`: the colours (light for now), fonts and sizes every view draws with.
//! - `ui`: buttons, inputs, list rows, panels and overlays, styled from the theme.
//! - `workbench`: a window's sidebar, tabs and editors over a Local Vault folder or a HackMD
//!   workspace.

pub use hackdesk_document as document;
pub use hackdesk_markdown as markdown;
pub use hackdesk_markdown::display;
pub use hackdesk_search as search;
pub use hackdesk_vault as vault;

pub mod completion;
pub mod dialog;
pub mod editor;
pub mod finder;
pub mod hackmd;
pub mod palette;
pub mod rich;
pub mod settings;
pub mod settings_dialog;
pub mod text_field;
pub mod theme;
pub mod ui;
pub mod workbench;
