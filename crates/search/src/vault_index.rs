//! Brings a Local Vault's search index in line with a scan.
//!
//! Ported from HackDesk's `electron/src/main/note-index/local-vault-index.ts`.

use crate::model::{NoteSource, StoredNote};
use crate::offline::lock;
use crate::store::{Error, NoteStore, Result};
use hackdesk_vault::{IndexedNote, NoteSummary, Snapshot};
use serde_json::json;
use std::sync::Mutex;

/// Notes read per batch. The store is unlocked between batches, so searches keep working while
/// a large vault is indexed.
const BATCH_SIZE: usize = 200;

/// Reads the text of some notes of a scanned vault, as `VaultService::read_notes_for_index`
/// does. A note that cannot be read is left out.
pub type ReadNotes =
    dyn Fn(&Snapshot, &[NoteSummary]) -> std::result::Result<Vec<IndexedNote>, String> + Send + Sync;

/// Reads only the notes whose content hash changed, and drops notes the scan no longer has.
/// Returns how many notes were read.
pub fn index_local_vault(
    store: &Mutex<NoteStore>,
    snapshot: &Snapshot,
    read_notes: impl Fn(&Snapshot, &[NoteSummary]) -> std::result::Result<Vec<IndexedNote>, String>,
) -> Result<usize> {
    let known = lock(store).revisions(NoteSource::Local, &snapshot.vault_id)?;
    let changed: Vec<NoteSummary> = snapshot
        .notes
        .iter()
        .filter(|note| {
            known.get(&note.id).and_then(Option::as_deref) != Some(note.revision.content_hash.as_str())
        })
        .cloned()
        .collect();
    for batch in changed.chunks(BATCH_SIZE) {
        let read = read_notes(snapshot, batch).map_err(Error::Vault)?;
        let notes: Vec<StoredNote> = read
            .into_iter()
            .map(|IndexedNote { note, content, content_hash }| StoredNote {
                source: NoteSource::Local,
                workspace: snapshot.vault_id.clone(),
                note_id: note.id,
                title: note.title,
                content,
                revision: Some(content_hash),
                meta: Some(json!({ "relativePath": note.relative_path })),
            })
            .collect();
        lock(store).put_notes(&notes)?;
    }
    let ids = snapshot.notes.iter().map(|note| note.id.as_str());
    lock(store).retain_notes(NoteSource::Local, &snapshot.vault_id, ids)?;
    Ok(changed.len())
}

#[cfg(test)]
pub(crate) mod tests;
