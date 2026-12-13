//! Scanning a folder: listing its notes and subfolders, and keeping each note's id.
//!
//! A scan walks the folder once, reads every note (up to [`SCAN_CONCURRENCY`] at a time, since
//! each read is a round trip on a network volume), and matches the files to the manifest:
//!
//! 1. A file at a known path keeps that path's id.
//! 2. A file at a new path takes the id of a file that disappeared, if both have the same file
//!    identity and content, and nothing else shares that identity. That is a rename or move made
//!    outside HackDesk. A copy, a hard link or an edited file never matches.
//! 3. Any other file gets a new id.
//!
//! If a file changes while it is read, the scan starts over once, and never writes a manifest
//! from a half-changed folder.

use crate::fs::Fs;
use crate::manifest::{FileIdentity, Manifest, ManifestNote};
use crate::paths::{assert_inside, is_ignored, is_markdown, parent_of, title_of, to_relative};
use crate::{Folder, NoteSummary, Result, Revision, SkippedFile, Snapshot, VaultError};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

pub const MAX_MARKDOWN_BYTES: u64 = 10 * 1024 * 1024;
pub const SCAN_CONCURRENCY: usize = 16;
const OVERSIZED_REASON: &str = "Larger than 10 MiB";

pub fn oversized_message(relative: &str) -> String {
    format!("Markdown file exceeds 10 MiB: {relative}")
}

pub fn hash(content: &str) -> String {
    Sha256::digest(content.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Compares names as people read them: ignoring case. (HackDesk uses `localeCompare` with base
/// sensitivity; this matches it for letters and digits.)
pub fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

fn nanos(time: io::Result<SystemTime>) -> Option<u128> {
    time.ok()?.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| d.as_nanos()).filter(|&n| n > 0)
}

fn millis(time: io::Result<SystemTime>) -> Option<f64> {
    nanos(time).map(|n| n as f64 / 1e6)
}

/// Everything about a file that a change would alter, to tell whether it changed during a read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileState {
    dev: u64,
    ino: u64,
    birth_ns: Option<u128>,
    size: u64,
    mtime_ns: i128,
    ctime_ns: i128,
    nlink: u64,
    is_file: bool,
    is_symlink: bool,
}

impl FileState {
    pub fn new(meta: &Metadata) -> Self {
        #[cfg(unix)]
        let (dev, ino, nlink, ctime_ns) = {
            use std::os::unix::fs::MetadataExt;
            (
                meta.dev(),
                meta.ino(),
                meta.nlink(),
                i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
            )
        };
        #[cfg(not(unix))]
        let (dev, ino, nlink, ctime_ns) = (0, 0, 0, 0);
        Self {
            dev,
            ino,
            birth_ns: nanos(meta.created()),
            size: meta.len(),
            mtime_ns: nanos(meta.modified()).map_or(0, |n| n as i128),
            ctime_ns,
            nlink,
            is_file: meta.is_file(),
            is_symlink: meta.file_type().is_symlink(),
        }
    }

    pub fn mtime_ms(&self) -> f64 {
        self.mtime_ns as f64 / 1e6
    }

    /// Unchanged, and still a regular file.
    pub fn same_as(&self, after: &FileState) -> bool {
        self == after && after.is_file && !after.is_symlink
    }

    /// `None` when the file cannot prove a move: it has hard links, or no inode or birth time.
    pub fn identity(&self) -> Option<FileIdentity> {
        if self.nlink != 1 || self.ino == 0 {
            return None;
        }
        Some(FileIdentity {
            dev: self.dev.to_string(),
            ino: self.ino.to_string(),
            birthtime_ns: self.birth_ns?.to_string(),
        })
    }
}

/// Runs `task` for each item, at most `limit` at a time. After a failure no new item starts, and
/// the call returns only once the started ones have finished.
pub fn parallel_map<T: Sync, R: Send>(
    items: &[T],
    limit: usize,
    task: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    use std::sync::atomic::Ordering::SeqCst;
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let error = Mutex::new(None);
    let results: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..limit.min(items.len()) {
            scope.spawn(|| {
                while !failed.load(SeqCst) {
                    let i = next.fetch_add(1, SeqCst);
                    let Some(item) = items.get(i) else { break };
                    match task(item) {
                        Ok(result) => results.lock().unwrap()[i] = Some(result),
                        Err(e) => {
                            if !failed.swap(true, SeqCst) {
                                *error.lock().unwrap() = Some(e);
                            }
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = error.into_inner().unwrap() {
        return Err(e);
    }
    Ok(results.into_inner().unwrap().into_iter().map(|r| r.expect("every item ran")).collect())
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub absolute: PathBuf,
    pub relative: String,
}

struct Tree {
    files: Vec<Entry>,
    folders: Vec<Folder>,
}

/// Lists notes and folders in one depth-first walk. Only folders are stat'ed (for their dates):
/// the entry types a listing reports already tell files, folders and links apart. Symbolic links
/// are skipped.
fn walk(fs: &Fs, root: &Path) -> Result<Tree> {
    fn visit(fs: &Fs, root: &Path, current: &Path, tree: &mut Tree) -> Result<()> {
        for (name, kind) in fs.read_dir(current)? {
            let absolute = current.join(&name);
            let name = name.to_string_lossy();
            if kind.is_file() {
                if is_markdown(&name) {
                    tree.files.push(Entry { relative: to_relative(root, &absolute), absolute });
                }
                continue;
            }
            if !kind.is_dir() || is_ignored(&name) {
                continue;
            }
            let meta = fs.lstat(&absolute)?;
            // Replaced (by a link, say) since it was listed.
            if !meta.is_dir() {
                continue;
            }
            let relative = to_relative(root, &absolute);
            tree.folders.push(Folder {
                id: format!("local-folder:{relative}"),
                name: name.into_owned(),
                parent_path: parent_of(&relative),
                created_at_millis: millis(meta.created()),
                updated_at_millis: millis(meta.modified()),
                relative_path: relative,
            });
            visit(fs, root, &absolute, tree)?;
        }
        Ok(())
    }
    let mut tree = Tree { files: Vec::new(), folders: Vec::new() };
    visit(fs, root, root, &mut tree)?;
    tree.folders.sort_by(|a, b| compare_names(&a.relative_path, &b.relative_path));
    Ok(tree)
}

/// A copy of an error, for a check whose result is shared.
fn duplicate(error: &VaultError) -> VaultError {
    match error {
        VaultError::Io(e) => VaultError::Io(io::Error::new(e.kind(), e.to_string())),
        VaultError::Refused(m) => VaultError::Refused(m.clone()),
        VaultError::Unstable => VaultError::Unstable,
    }
}

/// Checks the folders notes are read from. The full check (every name on the way) runs once per
/// folder; before each note is read, one `realpath` confirms the folder was not swapped for a
/// symbolic link since.
struct FolderCheck<'a> {
    fs: &'a Fs,
    root: &'a Path,
    checked: Mutex<HashMap<PathBuf, Arc<OnceLock<Result<()>>>>>,
}

impl FolderCheck<'_> {
    fn check(&self, file: &Path) -> Result<()> {
        let folder = file.parent().unwrap_or(self.root);
        let once = self.checked.lock().unwrap().entry(folder.to_path_buf()).or_default().clone();
        if let Err(e) = once.get_or_init(|| assert_inside(self.fs, self.root, folder)) {
            return Err(duplicate(e));
        }
        // The walk never follows links, so a folder it listed is its own real path.
        if self.fs.realpath(folder)? != folder {
            return Err(VaultError::Unstable);
        }
        Ok(())
    }
}

enum Scanned {
    Read { entry: Entry, state: FileState, content_hash: String },
    Skipped { entry: Entry },
}

fn read_scanned(fs: &Fs, entry: &Entry, folders: &FolderCheck) -> Result<Scanned> {
    folders.check(&entry.absolute)?;
    let before = FileState::new(&fs.lstat(&entry.absolute)?);
    if !before.is_file || before.is_symlink {
        return Err(VaultError::Unstable);
    }
    // One oversized file must not hide the rest of the folder.
    if before.size > MAX_MARKDOWN_BYTES {
        return Ok(Scanned::Skipped { entry: entry.clone() });
    }
    let content = fs.read_text(&entry.absolute)?;
    let after = FileState::new(&fs.lstat(&entry.absolute)?);
    if !before.same_as(&after) {
        return Err(VaultError::Unstable);
    }
    Ok(Scanned::Read { entry: entry.clone(), state: after, content_hash: hash(&content) })
}

/// Records a note in the manifest (keeping its id, or giving it one) and describes it.
pub fn note_summary(
    manifest: &mut Manifest,
    relative: &str,
    content_hash: String,
    state: &FileState,
) -> NoteSummary {
    let id = manifest.notes.get(relative).map_or_else(|| uuid::Uuid::new_v4().to_string(), |n| n.id.clone());
    manifest.notes.insert(
        relative.to_string(),
        ManifestNote {
            id: id.clone(),
            content_hash: Some(content_hash.clone()),
            file_identity: state.identity(),
        },
    );
    NoteSummary {
        id,
        title: title_of(relative),
        relative_path: relative.to_string(),
        parent_path: parent_of(relative),
        created_at_millis: state.birth_ns.map(|n| n as f64 / 1e6),
        updated_at_millis: Some(state.mtime_ms()),
        revision: Revision { content_hash, mtime_ms: state.mtime_ms() },
    }
}

fn scan_once(fs: &Fs, root: &Path) -> Result<Snapshot> {
    let manifest = Manifest::read(fs, root)?;
    let Tree { files, folders } = walk(fs, root)?;
    let check = FolderCheck { fs, root, checked: Mutex::default() };
    let scanned = parallel_map(&files, SCAN_CONCURRENCY, |entry| read_scanned(fs, entry, &check))?;
    let mut loaded = Vec::new();
    let mut skipped = Vec::new();
    for item in scanned {
        match item {
            Scanned::Read { entry, state, content_hash } => loaded.push((entry, state, content_hash)),
            Scanned::Skipped { entry } => skipped.push(entry),
        }
    }

    // Moves: a new path whose file identity and content match exactly one vanished entry.
    let mut old_by_identity: HashMap<FileIdentity, Vec<(&String, &ManifestNote)>> = HashMap::new();
    for (path, note) in &manifest.notes {
        if let Some(identity) = &note.file_identity {
            old_by_identity.entry(identity.clone()).or_default().push((path, note));
        }
    }
    let mut new_by_identity: HashMap<FileIdentity, usize> = HashMap::new();
    for (_, state, _) in &loaded {
        if let Some(identity) = state.identity() {
            *new_by_identity.entry(identity).or_default() += 1;
        }
    }
    let mut moves: HashMap<&str, ManifestNote> = HashMap::new();
    let mut moved_from: HashSet<&str> = HashSet::new();
    for (entry, state, content_hash) in &loaded {
        if manifest.notes.contains_key(&entry.relative) {
            continue;
        }
        let Some(identity) = state.identity() else { continue };
        if let Some([(old_path, old)]) = old_by_identity.get(&identity).map(Vec::as_slice)
            && new_by_identity.get(&identity) == Some(&1)
            && old.content_hash.as_ref() == Some(content_hash)
        {
            moves.insert(&entry.relative, (*old).clone());
            moved_from.insert(old_path);
        }
    }

    // Verified moves come first: the old path may already hold a new file.
    let mut next = Manifest { notes: Default::default(), ..manifest.clone() };
    let kept = |path: &str| {
        moves
            .get(path)
            .cloned()
            .or_else(|| (!moved_from.contains(path)).then(|| manifest.notes.get(path).cloned()).flatten())
    };
    for (entry, _, _) in &loaded {
        if let Some(note) = kept(&entry.relative) {
            next.notes.insert(entry.relative.clone(), note);
        }
    }
    // A skipped file keeps its id, so its open tabs still match once it is small enough again.
    for entry in &skipped {
        if let Some(note) = (!moved_from.contains(entry.relative.as_str()))
            .then(|| manifest.notes.get(&entry.relative))
            .flatten()
        {
            next.notes.insert(entry.relative.clone(), note.clone());
        }
    }
    let mut notes: Vec<NoteSummary> = loaded
        .iter()
        .map(|(entry, state, content_hash)| {
            note_summary(&mut next, &entry.relative, content_hash.clone(), state)
        })
        .collect();

    // Check again before publishing, so a file moved after its read cannot receive an old id.
    parallel_map(&loaded, SCAN_CONCURRENCY, |(entry, state, _)| {
        if state.same_as(&FileState::new(&fs.lstat(&entry.absolute)?)) {
            Ok(())
        } else {
            Err(VaultError::Unstable)
        }
    })?;
    next.write(fs, root)?;

    notes.sort_by(|a, b| {
        let updated = |n: &NoteSummary| n.updated_at_millis.unwrap_or(0.0);
        updated(b).total_cmp(&updated(a)).then_with(|| compare_names(&a.title, &b.title))
    });
    let mut skipped_files: Vec<SkippedFile> = skipped
        .into_iter()
        .map(|entry| SkippedFile { relative_path: entry.relative, reason: OVERSIZED_REASON.into() })
        .collect();
    skipped_files.sort_by(|a, b| compare_names(&a.relative_path, &b.relative_path));
    let scanned_at_millis =
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    Ok(Snapshot {
        vault_id: manifest.vault_id,
        root_path: root.to_string_lossy().into_owned(),
        scanned_at_millis,
        notes,
        folders,
        skipped_files,
    })
}

/// Scans `root` (a real path), starting over once if a file changed or vanished meanwhile.
pub fn scan(fs: &Fs, root: &Path) -> Result<Snapshot> {
    match scan_once(fs, root) {
        Err(e) if e.is_not_found() || matches!(e, VaultError::Unstable) => scan_once(fs, root),
        result => result,
    }
}
