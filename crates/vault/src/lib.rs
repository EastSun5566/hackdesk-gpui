//! HackDesk's Local Vault: Markdown notes in ordinary folders on disk.
//!
//! Ported from HackDesk's `electron/src/main/local-vault-service.ts`.
//!
//! - Each note keeps a stable id, even when it is renamed or moved outside HackDesk. Ids live in
//!   the folder's manifest, `.hackdesk/manifest.json` (see `manifest`).
//! - [`VaultService`] lists a folder ([`Snapshot`]) and reads, writes, renames, moves and deletes
//!   its notes and folders. Every path is checked to stay inside the folder: no `..`, and no
//!   symbolic link on the way.
//! - `picker` lists folders for the in-app folder picker; `watch` rescans a folder when its files
//!   change.

mod fs;
mod manifest;
mod paths;
pub mod picker;
mod scan;
mod service;
pub mod watch;

pub use scan::compare_names;
pub use service::{Changed, Configured, FolderList, IndexedNote, NewNote, VaultService};

use serde::Serialize;
use std::io;

/// The message for a note id that no configured folder knows.
pub const NOTE_NOT_FOUND: &str = "Local note was not found.";

/// A folder's notes and subfolders, as one scan found them.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The folder's manifest id. It names the folder in calls, whatever its path.
    pub vault_id: String,
    /// The folder's real path, with symbolic links resolved.
    pub root_path: String,
    pub scanned_at_millis: u64,
    /// Most recently changed first.
    pub notes: Vec<NoteSummary>,
    pub folders: Vec<Folder>,
    /// Markdown files left out, so the rest of the folder stays usable.
    pub skipped_files: Vec<SkippedFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: String,
    /// The file name without `.md`.
    pub title: String,
    /// From the folder's root, with `/` between names: `Projects/Plan.md`.
    pub relative_path: String,
    /// The folder the note is in, or `None` at the root.
    pub parent_path: Option<String>,
    pub created_at_millis: Option<f64>,
    pub updated_at_millis: Option<f64>,
    pub revision: Revision,
}

/// A note with its text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    #[serde(flatten)]
    pub note: NoteSummary,
    pub content: String,
}

/// What a note's file held when it was read. A save names the revision it started from, and is
/// refused if the file has changed since.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    /// SHA-256 of the text, in hex.
    pub content_hash: String,
    pub mtime_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    /// `local-folder:` and the relative path.
    pub id: String,
    pub name: String,
    pub relative_path: String,
    pub parent_path: Option<String>,
    pub created_at_millis: Option<f64>,
    pub updated_at_millis: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedFile {
    pub relative_path: String,
    pub reason: String,
}

/// An image a note shows, read from the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
}

/// A file copied into the folder beside a note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    /// The Markdown link from the note to the file, URL-encoded: `attachments/My%20Diagram.png`.
    pub link: String,
    pub relative_path: String,
}

#[derive(Debug)]
pub enum VaultError {
    Io(io::Error),
    /// The request was refused; the message says why, for the user.
    Refused(String),
    /// A file changed while the folder was scanned. A scan retries once.
    Unstable,
}

impl VaultError {
    pub(crate) fn refused(message: impl Into<String>) -> Self {
        Self::Refused(message.into())
    }

    /// A file or folder that does not exist (any more).
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Io(e) if e.kind() == io::ErrorKind::NotFound)
    }
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Refused(m) => f.write_str(m),
            Self::Unstable => f.write_str("Local vault changed during scanning."),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<io::Error> for VaultError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T, E = VaultError> = std::result::Result<T, E>;
