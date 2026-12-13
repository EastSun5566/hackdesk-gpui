//! Keeps opened HackMD notes and list responses on disk, so a restart without a connection still
//! shows them as cached. It is the [`Durable`] layer under the HackMD service's fallback cache.
//!
//! Ported from HackDesk's `electron/src/main/note-index/hackmd-offline-cache.ts`. A failing cache
//! never breaks a HackMD read; it only logs.

use crate::model::{NoteSource, PERSONAL_WORKSPACE, StoredNote};
use crate::store::{Log, NoteStore, Result};
use hackdesk_hackmd::{Durable, Key};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The store key of the signed-in account, so another account's notes are dropped on switching.
const ACCOUNT_KEY: &str = "account_id";

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn workspace(team: &Option<String>) -> &str {
    team.as_deref().unwrap_or(PERSONAL_WORKSPACE)
}

fn team_of(workspace: &str) -> Option<String> {
    (workspace != PERSONAL_WORKSPACE).then(|| workspace.to_owned())
}

/// The HackMD offline cache over a note store.
pub struct HackmdOfflineCache {
    store: Arc<Mutex<NoteStore>>,
    enabled: AtomicBool,
    log: Log,
}

impl HackmdOfflineCache {
    pub fn new(store: Arc<Mutex<NoteStore>>, enabled: bool, log: Log) -> Self {
        Self { store, enabled: AtomicBool::new(enabled), log }
    }

    fn on(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Turns keeping notes on or off. Turning it off also removes what was kept.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if !enabled {
            self.safely("clear HackMD notes", NoteStore::clear_hackmd);
        }
    }

    fn safely<T>(&self, action: &str, work: impl FnOnce(&mut NoteStore) -> Result<T>) -> Option<T> {
        match work(&mut lock(&self.store)) {
            Ok(value) => Some(value),
            Err(error) => {
                (self.log)(&format!("Note cache: could not {action}. {error}"));
                None
            }
        }
    }
}

/// Stores a note as its text plus everything else (`meta`), so it can be shown again.
fn save_note(store: &mut NoteStore, team: &Option<String>, note_id: &str, value: &Value) -> Result<()> {
    let mut meta = value.as_object().cloned().unwrap_or_default();
    let content = match meta.remove("content") {
        Some(Value::String(content)) => content,
        _ => String::new(),
    };
    let text = |field: &str| meta.get(field).and_then(Value::as_str).map(str::to_owned);
    let note = StoredNote {
        source: NoteSource::Hackmd,
        workspace: workspace(team).to_owned(),
        note_id: note_id.to_owned(),
        title: text("title").unwrap_or_default(),
        content,
        revision: text("etag"),
        meta: Some(Value::Object(meta)),
    };
    store.put_note(&note)
}

fn save_response(store: &mut NoteStore, key: &str, value: &Value) -> Result<()> {
    if key == Key::CurrentUser.to_string() {
        // Another account's notes must never show up after switching tokens.
        let id = value.get("id").and_then(Value::as_str).unwrap_or_default();
        if store.meta(ACCOUNT_KEY)?.is_some_and(|previous| previous != id) {
            store.clear_hackmd()?;
        }
        store.set_meta(ACCOUNT_KEY, id)?;
    }
    store.put_response(key, value)?;
    // Deleted, moved or unshared notes leave the cache with the list that no longer has them.
    if let Some(Key::Notes(team)) = Key::parse(key) {
        let notes = value.as_array().map(Vec::as_slice).unwrap_or_default();
        let ids = notes.iter().filter_map(|note| note.get("id")?.as_str());
        store.retain_notes(NoteSource::Hackmd, workspace(&team), ids)?;
    }
    Ok(())
}

impl Durable for HackmdOfflineCache {
    fn read(&self, key: &str) -> Option<Value> {
        if !self.on() {
            return None;
        }
        self.safely("read", |store| {
            let Some(Key::Note(team, note_id)) = Key::parse(key) else {
                return store.response(key);
            };
            let Some(stored) = store.note(NoteSource::Hackmd, workspace(&team), &note_id)? else {
                return Ok(None);
            };
            let Some(Value::Object(mut note)) = stored.meta else {
                return Ok(None);
            };
            note.insert("content".into(), Value::String(stored.content));
            Ok(Some(Value::Object(note)))
        })
        .flatten()
    }

    fn write(&self, key: &str, value: &Value) {
        if !self.on() {
            return;
        }
        self.safely("save", |store| match Key::parse(key) {
            Some(Key::Note(team, note_id)) => save_note(store, &team, &note_id, value),
            _ => save_response(store, key, value),
        });
    }

    fn invalidate(&self, matches: &dyn Fn(&str) -> bool) {
        if !self.on() {
            return;
        }
        self.safely("invalidate", |store| {
            store.delete_responses(matches)?;
            for (workspace, note_id) in store.note_keys(NoteSource::Hackmd)? {
                if matches(&Key::Note(team_of(&workspace), note_id.clone()).to_string()) {
                    store.delete_note(NoteSource::Hackmd, &workspace, &note_id)?;
                }
            }
            Ok(())
        });
    }

    fn clear(&self) {
        self.safely("clear HackMD notes", NoteStore::clear_hackmd);
    }
}

#[cfg(test)]
mod tests;
