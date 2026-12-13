//! The local copy of notes, in one SQLite file: opened HackMD notes and every Local Vault note,
//! with a full-text index and the links between notes, plus the HackMD list responses that let
//! the workbench open offline.
//!
//! Ported from HackDesk's `electron/src/main/note-index/note-store.ts`. The file holds nothing
//! that cannot be fetched or read again, so an outdated or damaged one is simply rebuilt.

use crate::links::{HackmdNoteNames, HackmdNoteRef, extract_note_links, hackmd_note_keys, hackmd_ref_key};
use crate::model::*;
use crate::{passages, search};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Bump to rebuild every cache on upgrade.
const SCHEMA_VERSION: &str = "2";
/// Opened HackMD notes kept for offline reading; the oldest go first.
pub const MAX_CACHED_HACKMD_NOTES: usize = 2_000;
/// How much of a note's text a link preview shows, in characters.
const SNIPPET_LENGTH: usize = 160;

/// Receives messages worth keeping in the app's log.
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// Why the store failed.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// Reading a vault's notes failed.
    Vault(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(error) => write!(f, "{error}"),
            Error::Io(error) => write!(f, "{error}"),
            Error::Vault(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::Sqlite(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

const SCHEMA: &str = "
  create table if not exists meta (key text primary key, value text not null);
  create table if not exists notes (
    source text not null,
    workspace text not null,
    note_id text not null,
    title text not null,
    content text not null,
    revision text,
    meta text,
    cached_at integer not null,
    primary key (source, workspace, note_id)
  );
  create virtual table if not exists notes_fts using fts5(
    title, content, content = 'notes', tokenize = 'trigram'
  );
  create trigger if not exists notes_ai after insert on notes begin
    insert into notes_fts (rowid, title, content) values (new.rowid, new.title, new.content);
  end;
  create trigger if not exists notes_ad after delete on notes begin
    insert into notes_fts (notes_fts, rowid, title, content) values ('delete', old.rowid, old.title, old.content);
    delete from links where source = old.source and workspace = old.workspace and note_id = old.note_id;
  end;
  create trigger if not exists notes_au after update on notes begin
    insert into notes_fts (notes_fts, rowid, title, content) values ('delete', old.rowid, old.title, old.content);
    insert into notes_fts (rowid, title, content) values (new.rowid, new.title, new.content);
  end;
  create table if not exists responses (key text primary key, json text not null, cached_at integer not null);
  create table if not exists links (
    source text not null,
    workspace text not null,
    note_id text not null,
    target text not null,
    primary key (source, workspace, note_id, target)
  );
  create index if not exists links_target on links (target);
";

/// How many notes one workspace holds.
pub(crate) fn count(db: &Connection, source: NoteSource, workspace: &str) -> Result<usize> {
    let count: i64 = db
        .prepare_cached("select count(*) from notes where source = ? and workspace = ?")?
        .query_row(params![source.as_str(), workspace], |row| row.get(0))?;
    Ok(count as usize)
}

fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

fn parse_meta(text: Option<String>) -> Option<Value> {
    serde_json::from_str(&text?).ok()
}

fn meta_json(meta: Option<&Value>) -> Option<String> {
    meta.map(Value::to_string)
}

/// The note store. Writes take `&mut self`; share it behind a lock.
pub struct NoteStore {
    db: Connection,
}

impl NoteStore {
    /// Opens the store at `path`, creating it if needed. Notes can be private, so on Unix only
    /// this account may read the folder and the file.
    pub fn open(path: &Path, log: &Log) -> Result<Self> {
        if let Some(folder) = path.parent() {
            private_folder(folder)?;
        }
        private_file(path)?;
        let db = Connection::open(path)?;
        Self::setup(db, log)
    }

    /// A store that lives in memory only, for tests.
    pub fn open_in_memory(log: &Log) -> Result<Self> {
        Self::setup(Connection::open_in_memory()?, log)
    }

    fn setup(db: Connection, log: &Log) -> Result<Self> {
        db.execute_batch("pragma journal_mode = wal; pragma synchronous = normal;")?;
        let store = Self { db };
        store.reset_if_outdated(log)?;
        Ok(store)
    }

    fn reset_if_outdated(&self, log: &Log) -> Result<()> {
        let has_meta = self
            .db
            .query_row("select 1 from sqlite_master where type = 'table' and name = 'meta'", [], |_| Ok(()))
            .optional()?
            .is_some();
        let version: Option<String> = if has_meta {
            self.db
                .query_row("select value from meta where key = 'schema_version'", [], |row| row.get(0))
                .optional()?
        } else {
            None
        };
        if version.as_deref() == Some(SCHEMA_VERSION) {
            return Ok(());
        }
        if has_meta {
            let from = version.as_deref().unwrap_or("unknown");
            log(&format!("Rebuilding the note cache (schema {from} → {SCHEMA_VERSION})."));
        }
        self.db.execute_batch(
            "drop trigger if exists notes_ai; drop trigger if exists notes_ad; drop trigger if exists notes_au;
             drop table if exists notes_fts; drop table if exists notes; drop table if exists responses;
             drop table if exists meta; drop table if exists links;",
        )?;
        self.db.execute_batch(SCHEMA)?;
        self.db.execute("insert into meta (key, value) values ('schema_version', ?)", [SCHEMA_VERSION])?;
        Ok(())
    }

    fn put(db: &Connection, note: &StoredNote, now: i64) -> Result<()> {
        let source = note.source.as_str();
        db.prepare_cached(
            "insert into notes (source, workspace, note_id, title, content, revision, meta, cached_at)
             values (?, ?, ?, ?, ?, ?, ?, ?)
             on conflict (source, workspace, note_id) do update set
               title = excluded.title, content = excluded.content, revision = excluded.revision,
               meta = excluded.meta, cached_at = excluded.cached_at",
        )?
        .execute(params![
            source,
            note.workspace,
            note.note_id,
            note.title,
            note.content,
            note.revision,
            meta_json(note.meta.as_ref()),
            now
        ])?;
        db.prepare_cached("delete from links where source = ? and workspace = ? and note_id = ?")?
            .execute(params![source, note.workspace, note.note_id])?;
        let mut add = db.prepare_cached(
            "insert or ignore into links (source, workspace, note_id, target) values (?, ?, ?, ?)",
        )?;
        for target in extract_note_links(&note.content, note.relative_path()) {
            add.execute(params![source, note.workspace, note.note_id, target])?;
        }
        Ok(())
    }

    /// Keeps one note. Only the most recently kept HackMD notes stay.
    pub fn put_note(&mut self, note: &StoredNote) -> Result<()> {
        let tx = self.db.transaction()?;
        Self::put(&tx, note, now_millis())?;
        if note.source == NoteSource::Hackmd {
            tx.execute(
                "delete from notes where rowid in (
                   select rowid from notes where source = 'hackmd' order by cached_at desc limit -1 offset ?
                 )",
                [MAX_CACHED_HACKMD_NOTES as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Keeps many notes in one transaction, for indexing a vault.
    pub fn put_notes(&mut self, notes: &[StoredNote]) -> Result<()> {
        let now = now_millis();
        let tx = self.db.transaction()?;
        for note in notes {
            Self::put(&tx, note, now)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn note(&self, source: NoteSource, workspace: &str, note_id: &str) -> Result<Option<StoredNote>> {
        let note = self
            .db
            .prepare_cached(
                "select title, content, revision, meta from notes where source = ? and workspace = ? and note_id = ?",
            )?
            .query_row(params![source.as_str(), workspace, note_id], |row| {
                Ok(StoredNote {
                    source,
                    workspace: workspace.to_owned(),
                    note_id: note_id.to_owned(),
                    title: row.get(0)?,
                    content: row.get(1)?,
                    revision: row.get(2)?,
                    meta: parse_meta(row.get(3)?),
                })
            })
            .optional()?;
        Ok(note)
    }

    /// Note id → revision for one workspace, to find what changed.
    pub fn revisions(&self, source: NoteSource, workspace: &str) -> Result<HashMap<String, Option<String>>> {
        let mut statement = self
            .db
            .prepare_cached("select note_id, revision from notes where source = ? and workspace = ?")?;
        let rows =
            statement.query_map(params![source.as_str(), workspace], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many notes each workspace of `source` keeps, by workspace name.
    pub fn workspace_counts(&self, source: NoteSource) -> Result<Vec<(String, usize)>> {
        let mut statement = self.db.prepare_cached(
            "select workspace, count(*) from notes where source = ? group by workspace order by workspace",
        )?;
        let rows = statement
            .query_map([source.as_str()], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as usize)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The workspace and id of every note of `source`.
    pub fn note_keys(&self, source: NoteSource) -> Result<Vec<(String, String)>> {
        let mut statement =
            self.db.prepare_cached("select workspace, note_id from notes where source = ?")?;
        let rows = statement.query_map([source.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_note(&mut self, source: NoteSource, workspace: &str, note_id: &str) -> Result<()> {
        self.db
            .prepare_cached("delete from notes where source = ? and workspace = ? and note_id = ?")?
            .execute(params![source.as_str(), workspace, note_id])?;
        Ok(())
    }

    /// Drops the workspace's notes that are not in `keep`: deleted, moved away, or no longer
    /// shared.
    pub fn retain_notes<'a>(
        &mut self,
        source: NoteSource,
        workspace: &str,
        keep: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        let kept: HashSet<&str> = keep.into_iter().collect();
        let gone: Vec<String> =
            self.revisions(source, workspace)?.into_keys().filter(|id| !kept.contains(id.as_str())).collect();
        if gone.is_empty() {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        {
            let mut remove =
                tx.prepare_cached("delete from notes where source = ? and workspace = ? and note_id = ?")?;
            for note_id in &gone {
                remove.execute(params![source.as_str(), workspace, note_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn clear_workspace(&mut self, source: NoteSource, workspace: &str) -> Result<()> {
        self.db.execute(
            "delete from notes where source = ? and workspace = ?",
            params![source.as_str(), workspace],
        )?;
        Ok(())
    }

    /// Keeps only one workspace of `source`, or none: an inactive vault's index is not kept.
    pub fn keep_only_workspace(&mut self, source: NoteSource, workspace: Option<&str>) -> Result<()> {
        self.db.execute(
            "delete from notes where source = ? and workspace is not ?",
            params![source.as_str(), workspace],
        )?;
        Ok(())
    }

    /// Forgets everything from HackMD: its notes, list responses and account.
    pub fn clear_hackmd(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch(
            "delete from notes where source = 'hackmd'; delete from responses; delete from meta where key = 'account_id';",
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn put_response(&mut self, key: &str, value: &Value) -> Result<()> {
        self.db
            .prepare_cached(
                "insert into responses (key, json, cached_at) values (?, ?, ?)
                 on conflict (key) do update set json = excluded.json, cached_at = excluded.cached_at",
            )?
            .execute(params![key, value.to_string(), now_millis()])?;
        Ok(())
    }

    pub fn response(&self, key: &str) -> Result<Option<Value>> {
        let json: Option<String> = self
            .db
            .prepare_cached("select json from responses where key = ?")?
            .query_row([key], |row| row.get(0))
            .optional()?;
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    pub fn delete_responses(&mut self, matches: &dyn Fn(&str) -> bool) -> Result<()> {
        let keys: Vec<String> = {
            let mut statement = self.db.prepare_cached("select key from responses")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().filter(|key| matches(key)).collect()
        };
        if keys.is_empty() {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        {
            let mut remove = tx.prepare_cached("delete from responses where key = ?")?;
            for key in &keys {
                remove.execute([key])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let value = self
            .db
            .prepare_cached("select value from meta where key = ?")?
            .query_row([key], |row| row.get(0))
            .optional()?;
        Ok(value)
    }

    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "insert into meta (key, value) values (?, ?) on conflict (key) do update set value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Finds notes of one workspace by their text. See [`search::search_note_index`].
    pub fn search(
        &self,
        query: &str,
        source: NoteSource,
        workspace: &str,
        limit: Option<usize>,
    ) -> Result<SearchResult> {
        search::search_note_index(&self.db, query, source, workspace, limit.unwrap_or(50))
    }

    /// The passages of a workspace's notes that best answer a question. See
    /// [`passages::find_passages`].
    pub fn find_passages(
        &self,
        question: &str,
        source: NoteSource,
        workspace: &str,
    ) -> Result<StoredPassages> {
        passages::find_passages(&self.db, question, source, workspace)
    }

    /// Notes whose text links to any of `keys`, across vaults and HackMD workspaces.
    pub fn backlinks(&self, keys: &[String], limit: usize) -> Result<Vec<LinkingNote>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; keys.len()].join(", ");
        let mut statement = self.db.prepare(&format!(
            "select distinct notes.source, notes.workspace, notes.note_id, notes.title, notes.meta
             from links join notes on notes.source = links.source and notes.workspace = links.workspace
               and notes.note_id = links.note_id
             where links.target in ({marks})
             order by notes.title limit ?"
        ))?;
        let limit = limit as i64;
        let values = keys.iter().map(|k| k as &dyn rusqlite::ToSql).chain([&limit as &dyn rusqlite::ToSql]);
        let rows = statement.query_map(params_from_iter(values), |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        })?;
        let mut notes = Vec::new();
        for row in rows {
            let (source, workspace, note_id, title, meta) = row?;
            if let Some(source) = NoteSource::parse(&source) {
                notes.push(LinkingNote { source, workspace, note_id, title, meta: parse_meta(meta) });
            }
        }
        Ok(notes)
    }

    pub fn find_local_note_by_path(
        &self,
        vault_id: &str,
        relative_path: &str,
    ) -> Result<Option<FoundLocalNote>> {
        let note = self
            .db
            .prepare_cached(
                "select note_id, title, substr(content, 1, ?) from notes
                 where source = 'local' and workspace = ? and json_extract(meta, '$.relativePath') = ?",
            )?
            .query_row(params![SNIPPET_LENGTH as i64, vault_id, relative_path], |row| {
                Ok(FoundLocalNote { note_id: row.get(0)?, title: row.get(1)?, snippet: row.get(2)? })
            })
            .optional()?;
        Ok(note)
    }

    /// Every HackMD note this store knows: opened copies first, then the workspace lists shown.
    fn known_hackmd_notes(&self) -> Result<Vec<(Value, Option<String>)>> {
        let mut known = Vec::new();
        let mut opened = self
            .db
            .prepare_cached("select content, meta from notes where source = 'hackmd' and meta is not null")?;
        for row in opened.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))? {
            let (content, meta) = row?;
            if let Ok(note) = serde_json::from_str(&meta) {
                known.push((note, Some(content.chars().take(SNIPPET_LENGTH).collect())));
            }
        }
        let mut lists = self
            .db
            .prepare_cached("select json from responses where key = 'notes' or key like 'team:%:notes' or key like 'history:%'")?;
        for row in lists.query_map([], |row| row.get::<_, String>(0))? {
            if let Ok(Value::Array(notes)) = serde_json::from_str(&row?) {
                known.extend(notes.into_iter().map(|note| (note, None)));
            }
        }
        Ok(known)
    }

    /// Finds the HackMD note a link names, from what this store already has.
    pub fn find_hackmd_note(&self, note: &HackmdNoteRef) -> Result<Option<ResolvedHackmdNote>> {
        let key = hackmd_ref_key(note);
        for (summary, snippet) in self.known_hackmd_notes()? {
            let text = |field| summary.get(field).and_then(Value::as_str);
            let names = HackmdNoteNames {
                id: text("id").unwrap_or_default(),
                short_id: text("shortId").unwrap_or_default(),
                permalink: text("permalink"),
                user_path: text("userPath"),
                team_path: text("teamPath"),
            };
            if hackmd_note_keys(names).contains(&key) {
                return Ok(Some(ResolvedHackmdNote {
                    note_id: names.id.to_owned(),
                    team_path: names.team_path.map(str::to_owned),
                    title: text("title").unwrap_or_default().to_owned(),
                    short_id: names.short_id.to_owned(),
                    snippet,
                }));
            }
        }
        Ok(None)
    }

    pub fn status(&self) -> Result<Status> {
        let count = |source: NoteSource| -> Result<usize> {
            let count: i64 = self.db.query_row(
                "select count(*) from notes where source = ?",
                [source.as_str()],
                |row| row.get(0),
            )?;
            Ok(count as usize)
        };
        let bytes: i64 = self.db.query_row(
            "select coalesce(sum(length(cast(content as blob))), 0)
               + coalesce((select sum(length(cast(json as blob))) from responses), 0)
             from notes where source = 'hackmd'",
            [],
            |row| row.get(0),
        )?;
        Ok(Status {
            hackmd_notes: count(NoteSource::Hackmd)?,
            hackmd_bytes: bytes as u64,
            local_notes: count(NoteSource::Local)?,
        })
    }
}

#[cfg(unix)]
fn private_folder(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)
}

/// Creates the file readable by this account only, before SQLite writes to it.
#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn private_file(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests;
