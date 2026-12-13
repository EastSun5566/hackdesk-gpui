//! The note index the app talks to: it opens the store on first use, indexes vaults one at a
//! time on its own thread, and answers searches, link lookups and backlinks.
//!
//! Ported from HackDesk's `electron/src/main/note-index/note-index-service.ts`.

use crate::links::{
    HackmdNoteNames, hackmd_note_keys, local_link_key, parse_embed_ref, parse_hackmd_url, resolve_local_link,
};
use crate::model::*;
use crate::offline::{HackmdOfflineCache, lock};
use crate::store::{Log, NoteStore, Result};
use crate::vault_index::{ReadNotes, index_local_vault};
use futures::channel::oneshot;
use hackdesk_hackmd::Durable;
use hackdesk_vault::Snapshot;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};

/// How many notes a backlinks list shows.
const MAX_BACKLINKS: usize = 100;

type Store = Arc<Mutex<NoteStore>>;
type Job = Box<dyn FnOnce(&Shared) + Send>;

struct Opened {
    /// `None` when the store could not be opened; the app then runs without an index.
    store: Option<Store>,
    hackmd: Option<Arc<HackmdOfflineCache>>,
}

struct Shared {
    path: PathBuf,
    read_notes: Arc<ReadNotes>,
    keep_hackmd: AtomicBool,
    /// Opened on first use, so starting HackDesk, or quitting before it opens, writes nothing.
    opened: OnceLock<Opened>,
    log: Log,
}

impl Shared {
    fn open(&self) -> &Opened {
        self.opened.get_or_init(|| {
            let store = open_or_rebuild(&self.path, &self.log).map(|store| Arc::new(Mutex::new(store)));
            let hackmd = store.as_ref().map(|store| {
                Arc::new(HackmdOfflineCache::new(store.clone(), self.keep_hackmd(), self.log.clone()))
            });
            Opened { store, hackmd }
        })
    }

    fn keep_hackmd(&self) -> bool {
        self.keep_hackmd.load(Ordering::SeqCst)
    }

    fn hackmd(&self) -> Option<&HackmdOfflineCache> {
        if self.keep_hackmd() { self.open().hackmd.as_deref() } else { None }
    }
}

/// A damaged store file is replaced; without a usable store, HackDesk runs as before, with no
/// index.
fn open_or_rebuild(path: &Path, log: &Log) -> Option<NoteStore> {
    match NoteStore::open(path, log) {
        Ok(store) => return Some(store),
        Err(error) => log(&format!("Note cache: could not open it; starting a new one. {error}")),
    }
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    match NoteStore::open(path, log) {
        Ok(store) => Some(store),
        Err(error) => {
            log(&format!("Note cache: unavailable; offline reading and text search are off. {error}"));
            None
        }
    }
}

/// The disk layer for the HackMD service's fallback cache. It keeps nothing while HackMD notes
/// are not kept.
struct Fallback(Arc<Shared>);

impl Durable for Fallback {
    fn read(&self, key: &str) -> Option<Value> {
        self.0.hackmd()?.read(key)
    }

    fn write(&self, key: &str, value: &Value) {
        if let Some(cache) = self.0.hackmd() {
            cache.write(key, value);
        }
    }

    fn invalidate(&self, matches: &dyn Fn(&str) -> bool) {
        if let Some(cache) = self.0.hackmd() {
            cache.invalidate(matches);
        }
    }

    fn clear(&self) {
        if let Some(cache) = &self.0.open().hackmd {
            cache.clear();
        }
    }
}

/// Where the note index keeps its file and how it reads vault notes.
pub struct NoteIndexOptions {
    pub path: PathBuf,
    pub read_notes: Arc<ReadNotes>,
    /// Whether opened HackMD notes are kept for offline reading and search.
    pub keep_hackmd_notes: bool,
    pub log: Log,
}

/// The note index. Dropping it waits for vault updates in progress.
pub struct NoteIndex {
    shared: Arc<Shared>,
    queue: Mutex<Option<Sender<Job>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl NoteIndex {
    pub fn new(options: NoteIndexOptions) -> Self {
        let shared = Shared {
            path: options.path,
            read_notes: options.read_notes,
            keep_hackmd: AtomicBool::new(options.keep_hackmd_notes),
            opened: OnceLock::new(),
            log: options.log,
        };
        Self { shared: Arc::new(shared), queue: Mutex::new(None), worker: Mutex::new(None) }
    }

    /// The disk layer to give the HackMD service: `HackmdService::set_durable`.
    pub fn hackmd_fallback(&self) -> Arc<dyn Durable> {
        Arc::new(Fallback(self.shared.clone()))
    }

    /// Turns keeping HackMD notes on or off. Turning it off also removes what an earlier session
    /// kept.
    pub fn set_keep_hackmd_notes(&self, enabled: bool) {
        self.shared.keep_hackmd.store(enabled, Ordering::SeqCst);
        if (self.shared.opened.get().is_some() || !enabled)
            && let Some(cache) = &self.shared.open().hackmd
        {
            cache.set_enabled(enabled);
        }
    }

    /// Runs `work` on the index thread after every update queued before it, so an older scan
    /// cannot finish after a newer one. The returned future completes when it has run.
    fn enqueue(
        &self,
        work: impl FnOnce(&Mutex<NoteStore>) -> Result<()> + Send + 'static,
    ) -> impl Future<Output = ()> + Send + 'static {
        let (done, finished) = oneshot::channel::<()>();
        let job: Job = Box::new(move |shared: &Shared| {
            if let Some(store) = &shared.open().store
                && let Err(error) = work(store)
            {
                (shared.log)(&format!("Note cache: could not index the vault. {error}"));
            }
            let _ = done.send(());
        });
        let mut queue = lock(&self.queue);
        let sender = queue.get_or_insert_with(|| {
            let (sender, jobs) = mpsc::channel::<Job>();
            let shared = self.shared.clone();
            let worker = thread::Builder::new()
                .name("note-index".into())
                .spawn(move || jobs.into_iter().for_each(|job| job(&shared)))
                .expect("start the note index thread");
            *lock(&self.worker) = Some(worker);
            sender
        });
        // The thread only stops when the index is dropped, so sending cannot fail.
        let _ = sender.send(job);
        async move {
            let _ = finished.await;
        }
    }

    /// Indexes one vault. A workspace keeps several folders open, so the others stay indexed;
    /// every query names its vault, and [`NoteIndex::forget_vaults`] clears them all.
    pub fn index_vault(&self, snapshot: Snapshot) -> impl Future<Output = ()> + Send + 'static {
        let read_notes = self.shared.read_notes.clone();
        self.enqueue(move |store| index_local_vault(store, &snapshot, &*read_notes).map(|_| ()))
    }

    /// Forgets every vault's notes.
    pub fn forget_vaults(&self) -> impl Future<Output = ()> + Send + 'static {
        self.enqueue(|store| lock(store).keep_only_workspace(NoteSource::Local, None))
    }

    /// Forgets one folder's notes, by the manifest id they are indexed under.
    pub fn forget_vault(&self, vault_id: &str) -> impl Future<Output = ()> + Send + 'static {
        let vault_id = vault_id.to_owned();
        self.enqueue(move |store| lock(store).clear_workspace(NoteSource::Local, &vault_id))
    }

    /// Runs a read on the store. Without a store, or on failure (which is logged), the default.
    fn read<T: Default>(&self, action: &str, work: impl FnOnce(&NoteStore) -> Result<T>) -> T {
        let Some(store) = &self.shared.open().store else {
            return T::default();
        };
        work(&lock(store)).unwrap_or_else(|error| {
            (self.shared.log)(&format!("Note cache: could not {action}. {error}"));
            T::default()
        })
    }

    /// A scope the index answers for: HackMD scopes only while HackMD notes are kept.
    fn covers(&self, scope: &Scope) -> bool {
        matches!(scope, Scope::Local { .. }) || self.shared.keep_hackmd()
    }

    /// Finds notes of one scope by their text.
    pub fn search(&self, query: &str, scope: &Scope, limit: Option<usize>) -> SearchResult {
        if !self.covers(scope) {
            return SearchResult::default();
        }
        self.read("search", |store| store.search(query, scope.source(), scope.workspace(), limit))
    }

    /// The copy this computer keeps of one note in the scope.
    pub fn note(&self, scope: &Scope, note_id: &str) -> Option<StoredNote> {
        if !self.covers(scope) {
            return None;
        }
        self.read("read a note", |store| store.note(scope.source(), scope.workspace(), note_id))
    }

    /// How many notes each vault and each HackMD workspace has indexed.
    pub fn indexed_workspaces(&self) -> IndexedWorkspaces {
        let keep_hackmd = self.shared.keep_hackmd();
        self.read("count notes", |store| {
            let local = store
                .workspace_counts(NoteSource::Local)?
                .into_iter()
                .map(|(vault_id, note_count)| IndexedVault { vault_id, note_count })
                .collect();
            let hackmd = if keep_hackmd {
                store
                    .workspace_counts(NoteSource::Hackmd)?
                    .into_iter()
                    .map(|(workspace, note_count)| IndexedHackmdWorkspace {
                        team_path: (workspace != PERSONAL_WORKSPACE).then_some(workspace),
                        note_count,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Ok(IndexedWorkspaces { local, hackmd })
        })
    }

    /// The passages of the scope's notes that best answer a question, for Ask Your Notes.
    pub fn find_passages(&self, question: &str, scope: &Scope) -> Passages {
        if !self.covers(scope) {
            return Passages::default();
        }
        let found = self
            .read("find passages", |store| store.find_passages(question, scope.source(), scope.workspace()));
        let passages = found
            .passages
            .into_iter()
            .map(|StoredPassage { note_id, title, meta, text }| {
                let note = match scope {
                    Scope::Local { vault_id } => {
                        LinkTarget::Local { vault_id: vault_id.clone(), note_id, title, snippet: None }
                    }
                    Scope::Hackmd { team_path } => {
                        hackmd_target(note_id, team_path.clone(), title, meta.as_ref())
                    }
                };
                Passage { note, text }
            })
            .collect();
        Passages { passages, indexed_count: found.indexed_count }
    }

    /// Finds the note a link points to, from what this computer already has; never calls HackMD.
    pub fn resolve_link(&self, target: &str, kind: LinkKind, from: &LinkSource) -> Option<LinkTarget> {
        let keep_hackmd = self.shared.keep_hackmd();
        self.read("resolve a link", |store| {
            let reference = match kind {
                LinkKind::Embed => parse_embed_ref(target),
                LinkKind::Url => parse_hackmd_url(target),
            };
            if let Some(reference) = reference {
                if !keep_hackmd {
                    return Ok(None);
                }
                let found = store.find_hackmd_note(&reference)?;
                return Ok(found.map(|n| LinkTarget::Hackmd {
                    note_id: n.note_id,
                    team_path: n.team_path,
                    title: n.title,
                    short_id: n.short_id,
                    snippet: n.snippet,
                }));
            }
            let LinkSource::Local { vault_id, note_id } = from else {
                return Ok(None);
            };
            if kind != LinkKind::Url {
                return Ok(None);
            }
            let from_note = store.note(NoteSource::Local, vault_id, note_id)?;
            let Some(path) = from_note
                .as_ref()
                .and_then(StoredNote::relative_path)
                .and_then(|p| resolve_local_link(p, target))
            else {
                return Ok(None);
            };
            let found = store.find_local_note_by_path(vault_id, &path)?;
            Ok(found.map(|n| LinkTarget::Local {
                vault_id: vault_id.clone(),
                note_id: n.note_id,
                title: n.title,
                snippet: Some(n.snippet),
            }))
        })
    }

    /// The notes that link to `target`, across vaults and the HackMD notes kept.
    pub fn backlinks(&self, target: &BacklinkTarget) -> Backlinks {
        let keep_hackmd = self.shared.keep_hackmd();
        self.read("list backlinks", |store| {
            let (keys, own_id) = match target {
                BacklinkTarget::Local { vault_id, note_id } => {
                    let note = store.note(NoteSource::Local, vault_id, note_id)?;
                    let keys = note.as_ref().and_then(StoredNote::relative_path).map(local_link_key);
                    (keys.into_iter().collect(), note_id)
                }
                BacklinkTarget::Hackmd { id, short_id, permalink, user_path, team_path } => {
                    let names = HackmdNoteNames {
                        id,
                        short_id,
                        permalink: permalink.as_deref(),
                        user_path: user_path.as_deref(),
                        team_path: team_path.as_deref(),
                    };
                    (hackmd_note_keys(names), id)
                }
            };
            let notes = store
                .backlinks(&keys, MAX_BACKLINKS)?
                .into_iter()
                .filter(|note| &note.note_id != own_id)
                .map(|note| match note.source {
                    NoteSource::Local => LinkTarget::Local {
                        vault_id: note.workspace,
                        note_id: note.note_id,
                        title: note.title,
                        snippet: None,
                    },
                    NoteSource::Hackmd => {
                        let team_path = (note.workspace != PERSONAL_WORKSPACE).then_some(note.workspace);
                        hackmd_target(note.note_id, team_path, note.title, note.meta.as_ref())
                    }
                })
                .collect();
            let hackmd_indexed = if keep_hackmd { store.status()?.hackmd_notes } else { 0 };
            Ok(Backlinks { notes, hackmd_indexed })
        })
    }

    pub fn status(&self) -> Status {
        self.read("read its status", NoteStore::status)
    }
}

/// A HackMD note as a link target; its short id comes from the kept note, or else its id.
fn hackmd_target(
    note_id: String,
    team_path: Option<String>,
    title: String,
    meta: Option<&Value>,
) -> LinkTarget {
    let short_id = meta_text(meta, "shortId").map_or_else(|| note_id.clone(), str::to_owned);
    LinkTarget::Hackmd { note_id, team_path, title, short_id, snippet: None }
}

impl Drop for NoteIndex {
    fn drop(&mut self) {
        // Closing the queue lets the thread finish the updates already queued, then stop.
        drop(lock(&self.queue).take());
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
