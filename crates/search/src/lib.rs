//! HackDesk's note index: full-text search over Local Vault notes and opened HackMD notes, links
//! between notes, and the disk cache that lets HackMD notes open offline.
//!
//! Ported from HackDesk's `electron/src/main/note-index/` and the search helpers in `src/lib/`.

pub mod front_matter;
pub mod fuzzy;
pub mod highlight;
pub mod links;
pub mod model;
mod offline;
mod passages;
mod search;
mod service;
pub mod store;
mod vault_index;

pub use model::*;
pub use offline::HackmdOfflineCache;
pub use passages::question_terms;
pub use search::make_snippet;
pub use service::{NoteIndex, NoteIndexOptions};
pub use store::{Error, Log, MAX_CACHED_HACKMD_NOTES, NoteStore, Result};
pub use vault_index::{ReadNotes, index_local_vault};
