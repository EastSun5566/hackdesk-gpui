//! The values the note index takes and returns.

use serde_json::Value;
use std::fmt;

/// Marks where the matched text starts in a search snippet; the UI turns these into highlights.
pub const MATCH_START: char = '\u{1}';
/// Marks where the matched text ends in a search snippet.
pub const MATCH_END: char = '\u{2}';
/// The longest question Ask Your Notes searches with.
pub const MAX_NOTE_QUESTION_LENGTH: usize = 1_000;
/// The longest text search query.
pub const MAX_NOTE_SEARCH_QUERY_LENGTH: usize = 200;
/// The workspace name of a HackMD account's own notes; teams use their path.
pub const PERSONAL_WORKSPACE: &str = "personal";

/// Where a note comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteSource {
    Hackmd,
    Local,
}

impl NoteSource {
    pub fn as_str(self) -> &'static str {
        match self {
            NoteSource::Hackmd => "hackmd",
            NoteSource::Local => "local",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "hackmd" => Some(NoteSource::Hackmd),
            "local" => Some(NoteSource::Local),
            _ => None,
        }
    }
}

impl fmt::Display for NoteSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A note the index keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredNote {
    pub source: NoteSource,
    /// [`PERSONAL_WORKSPACE`], a team path, or a vault id.
    pub workspace: String,
    pub note_id: String,
    pub title: String,
    pub content: String,
    /// What decides whether the copy is current: a HackMD ETag or a vault file's content hash.
    pub revision: Option<String>,
    /// Everything else needed to show the note again. For a vault note, `{ "relativePath": … }`;
    /// for a HackMD note, the note without its content.
    pub meta: Option<Value>,
}

impl StoredNote {
    /// The vault path of a Local Vault note.
    pub fn relative_path(&self) -> Option<&str> {
        match self.source {
            NoteSource::Local => meta_text(self.meta.as_ref(), "relativePath"),
            NoteSource::Hackmd => None,
        }
    }
}

/// A text field of a note's `meta`.
pub(crate) fn meta_text<'a>(meta: Option<&'a Value>, field: &str) -> Option<&'a str> {
    meta?.get(field)?.as_str()
}

/// Which notes a search covers: one Local Vault, or one HackMD workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Local {
        vault_id: String,
    },
    /// `None` is the personal workspace.
    Hackmd {
        team_path: Option<String>,
    },
}

impl Scope {
    pub(crate) fn source(&self) -> NoteSource {
        match self {
            Scope::Local { .. } => NoteSource::Local,
            Scope::Hackmd { .. } => NoteSource::Hackmd,
        }
    }

    pub(crate) fn workspace(&self) -> &str {
        match self {
            Scope::Local { vault_id } => vault_id,
            Scope::Hackmd { team_path } => team_path.as_deref().unwrap_or(PERSONAL_WORKSPACE),
        }
    }
}

/// A note whose text matched a search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub note_id: String,
    pub title: String,
    /// Text around the match, with the match between [`MATCH_START`] and [`MATCH_END`].
    pub snippet: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResult {
    pub matches: Vec<SearchMatch>,
    /// How many notes of the workspace the index holds, so the UI can say what was searched.
    pub indexed_count: usize,
}

/// Part of a note's text that may answer a question.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredPassage {
    pub note_id: String,
    pub title: String,
    pub meta: Option<Value>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredPassages {
    pub passages: Vec<StoredPassage>,
    pub indexed_count: usize,
}

/// A note whose text links to another.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkingNote {
    pub source: NoteSource,
    pub workspace: String,
    pub note_id: String,
    pub title: String,
    pub meta: Option<Value>,
}

/// A vault note found by its path, with the start of its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundLocalNote {
    pub note_id: String,
    pub title: String,
    pub snippet: String,
}

/// A HackMD note found from a link, from an opened copy or a cached workspace list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedHackmdNote {
    pub note_id: String,
    pub team_path: Option<String>,
    pub title: String,
    pub short_id: String,
    pub snippet: Option<String>,
}

/// How much the index holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub hackmd_notes: usize,
    /// The size of the kept HackMD notes and responses, in bytes.
    pub hackmd_bytes: u64,
    pub local_notes: usize,
}

/// The note a link is in, so relative vault links can be resolved from its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkSource {
    Local { vault_id: String, note_id: String },
    Hackmd { team_path: Option<String>, note_id: String },
}

/// How a link is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// A URL or a relative vault path.
    Url,
    /// A `{%hackmd %}` reference such as `@owner/permalink`.
    Embed,
}

/// A note a link leads to, or that links back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Local {
        vault_id: String,
        note_id: String,
        title: String,
        snippet: Option<String>,
    },
    Hackmd {
        note_id: String,
        team_path: Option<String>,
        title: String,
        short_id: String,
        snippet: Option<String>,
    },
}

/// The note to list backlinks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BacklinkTarget {
    Local {
        vault_id: String,
        note_id: String,
    },
    Hackmd {
        id: String,
        short_id: String,
        permalink: Option<String>,
        user_path: Option<String>,
        team_path: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backlinks {
    pub notes: Vec<LinkTarget>,
    /// How many HackMD notes were searched for links: only those opened before.
    pub hackmd_indexed: usize,
}

/// A note that may answer a question, with the parts of its text most related to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passage {
    pub note: LinkTarget,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Passages {
    pub passages: Vec<Passage>,
    /// How many notes of the workspace were searched.
    pub indexed_count: usize,
}

/// How many notes one workspace has indexed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedVault {
    pub vault_id: String,
    pub note_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedHackmdWorkspace {
    /// `None` is the personal workspace.
    pub team_path: Option<String>,
    pub note_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexedWorkspaces {
    pub local: Vec<IndexedVault>,
    pub hackmd: Vec<IndexedHackmdWorkspace>,
}
