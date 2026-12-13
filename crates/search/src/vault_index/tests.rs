//! Ported from HackDesk's `local-vault-index.test.ts`.

use super::*;
use crate::store::Log;
use hackdesk_vault::Revision;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) fn summary(id: &str, relative_path: &str, content_hash: &str) -> NoteSummary {
    NoteSummary {
        id: id.into(),
        title: id.into(),
        relative_path: relative_path.into(),
        parent_path: None,
        created_at_millis: None,
        updated_at_millis: None,
        revision: Revision { content_hash: content_hash.into(), mtime_ms: 0.0 },
    }
}

pub(crate) fn snapshot(vault_id: &str, notes: Vec<NoteSummary>) -> Snapshot {
    Snapshot {
        vault_id: vault_id.into(),
        root_path: "/vault".into(),
        scanned_at_millis: 0,
        notes,
        folders: Vec::new(),
        skipped_files: Vec::new(),
    }
}

fn memory() -> Mutex<NoteStore> {
    let log: Log = Arc::new(|_: &str| {});
    Mutex::new(NoteStore::open_in_memory(&log).unwrap())
}

/// Reads notes from `files`, by note id, and records which notes each call asked for.
struct Reader {
    files: Mutex<HashMap<String, String>>,
    calls: Mutex<Vec<Vec<String>>>,
}

impl Reader {
    fn new(files: &[(&str, &str)]) -> Self {
        let files = files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Self { files: Mutex::new(files), calls: Mutex::new(Vec::new()) }
    }

    fn read(&self, _: &Snapshot, notes: &[NoteSummary]) -> std::result::Result<Vec<IndexedNote>, String> {
        self.calls.lock().unwrap().push(notes.iter().map(|n| n.id.clone()).collect());
        let files = self.files.lock().unwrap();
        Ok(notes
            .iter()
            .map(|note| IndexedNote {
                note: note.clone(),
                content: files.get(&note.id).cloned().unwrap_or_else(|| format!("body {}", note.id)),
                content_hash: note.revision.content_hash.clone(),
            })
            .collect())
    }
}

fn ids(store: &Mutex<NoteStore>, query: &str) -> Vec<String> {
    let result = lock(store).search(query, NoteSource::Local, "vault-1", None).unwrap();
    result.matches.into_iter().map(|m| m.note_id).collect()
}

// local-vault-index.test.ts: "reads only changed notes and drops notes that left the vault"
#[test]
fn only_changed_notes_are_read_and_gone_notes_are_dropped() {
    let store = memory();
    let reader = Reader::new(&[("a", "first note text"), ("b", "second note text")]);
    let read = |s: &Snapshot, n: &[NoteSummary]| reader.read(s, n);
    let note = |id: &str, hash: &str| summary(id, &format!("{id}.md"), hash);

    index_local_vault(&store, &snapshot("vault-1", vec![note("a", "h1"), note("b", "h1")]), read).unwrap();
    assert_eq!(reader.calls.lock().unwrap()[0], ["a", "b"]);

    reader.files.lock().unwrap().insert("b".into(), "second note rewritten".into());
    let indexed =
        index_local_vault(&store, &snapshot("vault-1", vec![note("a", "h1"), note("b", "h2")]), read);
    assert_eq!(indexed.unwrap(), 1);
    assert_eq!(reader.calls.lock().unwrap()[1], ["b"]);
    assert_eq!(ids(&store, "rewritten"), ["b"]);

    index_local_vault(&store, &snapshot("vault-1", vec![note("b", "h2")]), read).unwrap();
    assert_eq!(reader.calls.lock().unwrap().len(), 2);
    let result = lock(&store).search("first", NoteSource::Local, "vault-1", None).unwrap();
    assert_eq!(result.indexed_count, 1);
}

// local-vault-index.test.ts: "reads a large vault in batches"
#[test]
fn a_large_vault_is_read_in_batches() {
    let store = memory();
    let reader = Reader::new(&[]);
    let notes = (0..450).map(|i| summary(&format!("n{i}"), &format!("n{i}.md"), "h")).collect();
    index_local_vault(&store, &snapshot("vault-1", notes), |s: &Snapshot, n: &[NoteSummary]| {
        reader.read(s, n)
    })
    .unwrap();
    let sizes: Vec<usize> = reader.calls.lock().unwrap().iter().map(Vec::len).collect();
    assert_eq!(sizes, [200, 200, 50]);
    assert_eq!(lock(&store).status().unwrap().local_notes, 450);
}

#[test]
fn a_failed_read_keeps_what_was_indexed() {
    let store = memory();
    let good = Reader::new(&[("a", "kept text")]);
    index_local_vault(
        &store,
        &snapshot("vault-1", vec![summary("a", "a.md", "h1")]),
        |s: &Snapshot, n: &[NoteSummary]| good.read(s, n),
    )
    .unwrap();
    let failing = |_: &Snapshot, _: &[NoteSummary]| Err::<Vec<IndexedNote>, _>("disk gone".to_owned());
    let result = index_local_vault(&store, &snapshot("vault-1", vec![summary("a", "a.md", "h2")]), failing);
    assert!(matches!(result, Err(Error::Vault(message)) if message == "disk gone"));
    assert_eq!(ids(&store, "kept"), ["a"]);
}
