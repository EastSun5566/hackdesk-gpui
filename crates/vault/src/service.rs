//! [`VaultService`]: everything the app does with Local Vault folders.
//!
//! Each call names what it works on the way the UI knows it:
//!
//! - a note by its id: the service finds the configured folder whose manifest has it, so a
//!   workspace can save a note in any of its folders without opening that folder;
//! - a folder by its manifest id (`vault_id`), since several windows can show different folders.
//!   Without one, the active folder is used. A named folder that is gone is an error, never
//!   silently replaced by another.
//!
//! Operations on one folder run one at a time (a lock per folder), so a scan never sees half a
//! rename. Every change returns a fresh [`Snapshot`].

use crate::fs::Fs;
use crate::manifest::{Manifest, ManifestNote};
use crate::paths::{
    MARKDOWN_EXTENSION, assert_inside, assert_root_exists, base_name, encode_link_path, extension,
    is_ignored, lexical_join, normalize_relative, percent_decode, resolve_inside, sanitize_file_name,
    sanitize_folder_name, split_file_name, to_relative,
};
use crate::scan::{self, FileState, MAX_MARKDOWN_BYTES, SCAN_CONCURRENCY, hash, note_summary, parallel_map};
use crate::{
    Attachment, Document, Folder, Image, NOTE_NOT_FOUND, NoteSummary, Result, Revision, Snapshot, VaultError,
};
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[cfg(test)]
mod tests;

const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;
const TOO_LARGE: &str = "Markdown files cannot exceed 10 MiB.";
const ROOT_IS_FIXED: &str = "The local vault root cannot be modified.";
const IMAGE_GONE: &str = "Local image context is no longer available.";
const IMAGE_TYPES: [(&str, &str); 6] = [
    (".png", "image/png"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".gif", "image/gif"),
    (".webp", "image/webp"),
    (".svg", "image/svg+xml"),
];

/// The folders settings list: the active one, and all of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Configured {
    pub active: Option<PathBuf>,
    pub all: Vec<PathBuf>,
}

impl From<&hackdesk_settings::LocalVaults> for Configured {
    fn from(vaults: &hackdesk_settings::LocalVaults) -> Self {
        Self {
            active: vaults.active_path().map(PathBuf::from),
            all: vaults.vaults.iter().map(|v| PathBuf::from(&v.path)).collect(),
        }
    }
}

impl Configured {
    /// Every folder, the active one first, so it wins when two folders share a manifest id.
    fn roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = Vec::new();
        for root in self.active.iter().chain(&self.all) {
            if !roots.contains(root) {
                roots.push(root.clone());
            }
        }
        roots
    }
}

/// Where the configured folders come from; read again on every call, since settings change.
pub trait FolderList: Send + Sync {
    fn configured(&self) -> Result<Configured>;
}

impl<F: Fn() -> Result<Configured> + Send + Sync> FolderList for F {
    fn configured(&self) -> Result<Configured> {
        self()
    }
}

/// A new note. Without `vault_id`, it goes in the active folder.
#[derive(Clone, Debug, Default)]
pub struct NewNote<'a> {
    pub title: Option<&'a str>,
    pub parent_path: Option<&'a str>,
    pub content: &'a str,
    pub vault_id: Option<&'a str>,
}

/// The note text the search index reads.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexedNote {
    pub note: NoteSummary,
    pub content: String,
    pub content_hash: String,
}

pub struct VaultService<L> {
    folders: L,
    fs: Fs,
    locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
}

impl<L: FolderList> VaultService<L> {
    pub fn new(folders: L) -> Self {
        Self { folders, fs: Fs::default(), locks: Mutex::default() }
    }

    /// Runs `task` while no other operation on `root` runs.
    fn locked<T>(&self, root: &Path, task: impl FnOnce() -> Result<T>) -> Result<T> {
        let lock = self.locks.lock().unwrap().entry(root.to_path_buf()).or_default().clone();
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_inside(&self.fs, root, &Manifest::path(root))?;
        task()
    }

    pub fn active_path(&self) -> Result<Option<PathBuf>> {
        Ok(self.folders.configured()?.active)
    }

    fn require_active(&self) -> Result<PathBuf> {
        let path = self.active_path()?.ok_or_else(|| VaultError::refused("No local vault is configured."))?;
        assert_root_exists(&self.fs, &path)?;
        Ok(self.fs.realpath(&path)?)
    }

    /// The first configured folder whose manifest matches, as a real path.
    fn find_configured(&self, matches: impl Fn(&Manifest) -> bool) -> Result<Option<PathBuf>> {
        for root in self.folders.configured()?.roots() {
            let found = (|| {
                assert_root_exists(&self.fs, &root)?;
                let canonical = self.fs.realpath(&root)?;
                Ok::<_, VaultError>(matches(&Manifest::read(&self.fs, &canonical)?).then_some(canonical))
            })();
            // A missing or unreadable folder cannot hold the note; another may.
            if let Ok(Some(root)) = found {
                return Ok(Some(root));
            }
        }
        Ok(None)
    }

    /// The folder holding a note; without a match, the active folder, which then reports it missing.
    fn note_root(&self, note_id: &str) -> Result<PathBuf> {
        match self.find_configured(|m| m.path_of(note_id).is_some())? {
            Some(root) => Ok(root),
            None => self.require_active(),
        }
    }

    /// The folder a call names by manifest id, or the active folder.
    fn target_root(&self, vault_id: Option<&str>) -> Result<PathBuf> {
        let Some(vault_id) = vault_id else { return self.require_active() };
        self.find_configured(|m| m.vault_id == vault_id)?.ok_or_else(|| {
            VaultError::refused("That local folder is no longer available. Reopen it and try again.")
        })
    }

    /// Scans a folder by path.
    pub fn scan(&self, path: &Path) -> Result<Snapshot> {
        let path = std::path::absolute(path)?;
        assert_root_exists(&self.fs, &path)?;
        let root = self.fs.realpath(&path)?;
        self.locked(&root, || scan::scan(&self.fs, &root))
    }

    /// The snapshot of the folder with this manifest id; without one, the active folder's (or
    /// `None` when no folder is active).
    pub fn snapshot_for(&self, vault_id: Option<&str>) -> Result<Option<Snapshot>> {
        match vault_id {
            Some(_) => Ok(Some(self.scan(&self.target_root(vault_id)?)?)),
            None => self.active_path()?.map(|path| self.scan(&path)).transpose(),
        }
    }

    /// Where a configured folder really is and its manifest id, without scanning it. `None` for
    /// a folder that is gone or has no manifest yet.
    pub fn identity(&self, path: &Path) -> Option<(PathBuf, String)> {
        assert_root_exists(&self.fs, path).ok()?;
        let root = self.fs.realpath(path).ok()?;
        if !Manifest::path(&root).exists() {
            return None;
        }
        let manifest = Manifest::read(&self.fs, &root).ok()?;
        Some((root, manifest.vault_id))
    }

    /// Finds a note by id and reads it. A stale path (the file moved outside HackDesk) rescans
    /// the folder once and tries again.
    fn find_note(&self, root: &Path, note_id: &str) -> Result<Document> {
        match self.find_note_once(root, note_id) {
            Err(e) if e.is_not_found() => {
                scan::scan(&self.fs, root)?;
                self.find_note_once(root, note_id)
            }
            result => result,
        }
    }

    fn find_note_once(&self, root: &Path, note_id: &str) -> Result<Document> {
        let mut manifest = Manifest::read(&self.fs, root)?;
        let relative =
            manifest.path_of(note_id).ok_or_else(|| VaultError::refused(NOTE_NOT_FOUND))?.to_string();
        let path = resolve_inside(root, Some(&relative))?;
        assert_inside(&self.fs, root, &path)?;
        // A skipped file keeps its id, so an open tab must not load it into the editor.
        if self.fs.stat(&path)?.len() > MAX_MARKDOWN_BYTES {
            return Err(VaultError::refused(scan::oversized_message(&relative)));
        }
        let content = self.fs.read_text(&path)?;
        let state = FileState::new(&self.fs.stat(&path)?);
        let note = note_summary(&mut manifest, &relative, hash(&content), &state);
        Ok(Document { note, content })
    }

    pub fn read_note(&self, note_id: &str) -> Result<Document> {
        let root = self.note_root(note_id)?;
        self.locked(&root, || self.find_note(&root, note_id))
    }

    /// Reads notes for the search index, by the paths a scan reported. A file that vanished, grew
    /// too large or left the folder since is left out.
    pub fn read_notes_for_index(
        &self,
        snapshot: &Snapshot,
        notes: &[NoteSummary],
    ) -> Result<Vec<IndexedNote>> {
        let root = self.fs.realpath(Path::new(&snapshot.root_path))?;
        self.locked(&root, || {
            let read = parallel_map(notes, SCAN_CONCURRENCY, |note| {
                Ok((|| {
                    let path = resolve_inside(&root, Some(&note.relative_path))?;
                    assert_inside(&self.fs, &root, &path)?;
                    if self.fs.stat(&path)?.len() > MAX_MARKDOWN_BYTES {
                        return Ok(None);
                    }
                    let content = self.fs.read_text(&path)?;
                    Ok::<_, VaultError>(Some(IndexedNote {
                        note: note.clone(),
                        content_hash: hash(&content),
                        content,
                    }))
                })()
                .unwrap_or(None))
            })?;
            Ok(read.into_iter().flatten().collect())
        })
    }

    /// Reads an image a saved note links to, by its link (`src`) relative to the note. Only image
    /// files inside the note's folder are served, never through a symbolic link.
    pub fn read_image(&self, vault_id: &str, note_id: &str, note_path: &str, src: &str) -> Result<Image> {
        let root = self
            .find_configured(|m| m.vault_id == vault_id)?
            .ok_or_else(|| VaultError::refused(IMAGE_GONE))?;
        self.locked(&root, || {
            let manifest = Manifest::read(&self.fs, &root)?;
            if manifest.vault_id != vault_id
                || manifest.notes.get(note_path).map(|n| n.id.as_str()) != Some(note_id)
            {
                return Err(VaultError::refused(IMAGE_GONE));
            }
            let note = resolve_inside(&root, Some(note_path))?;
            assert_inside(&self.fs, &root, &note)?;
            if !self.fs.stat(&note)?.is_file() {
                return Err(VaultError::refused("Local note is unavailable."));
            }

            // `?` and `#` end the path before decoding: `%23` is a file name character.
            let link = src.split(['?', '#']).next().unwrap_or_default();
            let link =
                percent_decode(link).ok_or_else(|| VaultError::refused("Invalid relative image path."))?;
            if link.is_empty() || link.contains(['\\', '\0']) || link.starts_with('/') || has_scheme(&link) {
                return Err(VaultError::refused("Invalid relative image path."));
            }
            let resolved = lexical_join(note.parent().unwrap_or(&root), &link);
            if !resolved.starts_with(&root) {
                return Err(VaultError::refused("Path is outside the local vault."));
            }
            let relative = to_relative(&root, &resolved);
            let file = resolve_inside(&root, Some(&relative))?;
            if relative.split('/').any(is_ignored) {
                return Err(VaultError::refused("Internal vault files cannot be previewed."));
            }
            let ext = extension(base_name(&relative)).to_lowercase();
            let mime_type = IMAGE_TYPES
                .iter()
                .find(|(e, _)| *e == ext)
                .map(|(_, m)| *m)
                .ok_or_else(|| VaultError::refused("Unsupported image type."))?;
            assert_inside(&self.fs, &root, &file)?;
            if !self.fs.lstat(&file)?.is_file() {
                return Err(VaultError::refused("Images must be regular files."));
            }

            // One descriptor, and a bounded buffer even if another program grows the file.
            let mut handle = open_no_follow(&file)?;
            let before = handle.metadata()?;
            if !before.is_file() || before.len() > MAX_ATTACHMENT_BYTES {
                return Err(VaultError::refused("Images cannot exceed 25 MiB."));
            }
            let mut bytes = Vec::with_capacity(before.len() as usize + 1);
            (&mut handle).take(before.len() + 1).read_to_end(&mut bytes)?;
            assert_inside(&self.fs, &root, &file)?;
            let after = self.fs.stat(&file)?;
            if bytes.len() as u64 != before.len() || !same_file(&before, &after) {
                return Err(VaultError::refused("Image changed while being read."));
            }
            // The folder may have been forgotten or replaced meanwhile.
            if self.find_configured(|m| m.vault_id == vault_id)?.as_deref() != Some(root.as_path()) {
                return Err(VaultError::refused(IMAGE_GONE));
            }
            Ok(Image { bytes, mime_type })
        })
    }

    /// `title.md` in `parent`, or `title 2.md` and so on if taken. Creates `parent` if needed.
    fn unique_note_path(&self, root: &Path, parent: Option<&str>, title: &str) -> Result<PathBuf> {
        let directory = resolve_inside(root, parent)?;
        assert_inside(&self.fs, root, &directory)?;
        self.fs.create_dir_all(&directory)?;
        let name = sanitize_file_name(title);
        let base = match name.len().checked_sub(MARKDOWN_EXTENSION.len()) {
            Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(MARKDOWN_EXTENSION) => {
                &name[..i]
            }
            _ => &name,
        };
        self.unique_path(root, &directory, base, MARKDOWN_EXTENSION, "note")
    }

    fn unique_path(
        &self,
        root: &Path,
        directory: &Path,
        stem: &str,
        extension: &str,
        what: &str,
    ) -> Result<PathBuf> {
        for index in 1..1000 {
            let suffix = if index == 1 { String::new() } else { format!(" {index}") };
            let path = directory.join(format!("{stem}{suffix}{extension}"));
            match self.fs.lstat(&path) {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    assert_inside(&self.fs, root, &path)?;
                    return Ok(path);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(VaultError::refused(format!("Could not create a unique {what} file name.")))
    }

    pub fn create_note(&self, input: NewNote) -> Result<Changed<Document>> {
        let root = self.target_root(input.vault_id)?;
        self.locked(&root, || {
            let parent = normalize_relative(input.parent_path)?;
            let path = self.unique_note_path(&root, parent.as_deref(), input.title.unwrap_or("Untitled"))?;
            assert_inside(&self.fs, &root, &path)?;
            if input.content.len() as u64 > MAX_MARKDOWN_BYTES {
                return Err(VaultError::refused(TOO_LARGE));
            }
            self.fs.write_new(&path, input.content.as_bytes())?;
            let relative = to_relative(&root, &path);
            let mut manifest = Manifest::read(&self.fs, &root)?;
            let id = uuid::Uuid::new_v4().to_string();
            manifest.notes.insert(
                relative,
                ManifestNote { id: id.clone(), content_hash: Some(hash(input.content)), file_identity: None },
            );
            manifest.write(&self.fs, &root)?;
            let value = self.find_note(&root, &id)?;
            Ok(Changed { value, snapshot: scan::scan(&self.fs, &root)? })
        })
    }

    /// Copies a file into `attachments/` beside a note, under a free name.
    pub fn import_attachment(
        &self,
        note_id: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<Changed<Attachment>> {
        let root = self.note_root(note_id)?;
        self.locked(&root, || {
            if bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
                return Err(VaultError::refused("Attachments cannot exceed 25 MiB."));
            }
            let note = self.find_note(&root, note_id)?.note;
            let directory = resolve_inside(&root, note.parent_path.as_deref())?.join("attachments");
            assert_inside(&self.fs, &root, &directory)?;
            self.fs.create_dir_all(&directory)?;
            let (stem, extension) = split_file_name(file_name);
            let path = self.unique_path(&root, &directory, &stem, &extension, "attachment")?;
            assert_inside(&self.fs, &root, &path)?;
            self.fs.write_new(&path, bytes)?;
            let relative_path = to_relative(&root, &path);
            let folder = note.parent_path.map(|p| format!("{p}/")).unwrap_or_default();
            let link = relative_path.strip_prefix(&folder).unwrap_or(&relative_path);
            let value = Attachment { link: encode_link_path(link), relative_path: relative_path.clone() };
            Ok(Changed { value, snapshot: scan::scan(&self.fs, &root)? })
        })
    }

    /// Saves a note's text, refusing if the file changed since `expected`. A new `title` also
    /// renames the file, in the same operation.
    pub fn write_note(
        &self,
        note_id: &str,
        content: &str,
        title: Option<&str>,
        expected: &Revision,
    ) -> Result<Changed<Document>> {
        if content.len() as u64 > MAX_MARKDOWN_BYTES {
            return Err(VaultError::refused(TOO_LARGE));
        }
        let root = self.note_root(note_id)?;
        self.locked(&root, || {
            let note = self.find_note(&root, note_id)?.note;
            let path = resolve_inside(&root, Some(&note.relative_path))?;
            check_revision(&hash(&self.fs.read_text(&path)?), expected)?;
            self.fs.write_atomic(&path, content.as_bytes())?;
            if let Some(title) = title.filter(|t| *t != note.title) {
                let target = self.unique_note_path(&root, note.parent_path.as_deref(), title)?;
                self.fs.rename(&path, &target)?;
                if let Err(error) = self.move_manifest_entry(&root, &note.relative_path, &to_relative(&root, &target)) {
                    if let Err(rollback) = self.fs.rename(&target, &path) {
                        return Err(VaultError::refused(format!(
                            "Failed to save the local note and restore its original path. ({error}; {rollback})"
                        )));
                    }
                    return Err(error);
                }
            }
            let value = self.find_note(&root, note_id)?;
            Ok(Changed { value, snapshot: scan::scan(&self.fs, &root)? })
        })
    }

    pub fn rename_note(
        &self,
        note_id: &str,
        title: &str,
        expected: Option<&Revision>,
    ) -> Result<Changed<Document>> {
        let root = self.note_root(note_id)?;
        self.locked(&root, || {
            let note = self.find_note(&root, note_id)?.note;
            let parent = note.parent_path.clone();
            self.relocate_note(&root, note, expected, parent.as_deref(), title)
        })
    }

    /// Moves a note into another folder (`None`: the root), keeping its name if free.
    pub fn move_note(
        &self,
        note_id: &str,
        parent_path: Option<&str>,
        expected: Option<&Revision>,
    ) -> Result<Changed<Document>> {
        let root = self.note_root(note_id)?;
        self.locked(&root, || {
            let note = self.find_note(&root, note_id)?.note;
            let parent = normalize_relative(parent_path)?;
            let title = note.title.clone();
            self.relocate_note(&root, note, expected, parent.as_deref(), &title)
        })
    }

    fn relocate_note(
        &self,
        root: &Path,
        note: NoteSummary,
        expected: Option<&Revision>,
        parent: Option<&str>,
        title: &str,
    ) -> Result<Changed<Document>> {
        if let Some(expected) = expected {
            check_revision(&note.revision.content_hash, expected)?;
        }
        let source = resolve_inside(root, Some(&note.relative_path))?;
        let target = self.unique_note_path(root, parent, title)?;
        self.fs.rename(&source, &target)?;
        self.move_manifest_entry(root, &note.relative_path, &to_relative(root, &target))?;
        let value = self.find_note(root, &note.id)?;
        Ok(Changed { value, snapshot: scan::scan(&self.fs, root)? })
    }

    /// Hands the note's file to `trash` (the system trash), then rescans.
    pub fn trash_note(&self, note_id: &str, trash: impl FnOnce(&Path) -> io::Result<()>) -> Result<Snapshot> {
        let root = self.note_root(note_id)?;
        self.locked(&root, || {
            let note = self.find_note(&root, note_id)?.note;
            trash(&resolve_inside(&root, Some(&note.relative_path))?)?;
            scan::scan(&self.fs, &root)
        })
    }

    /// A path inside the folder that is not the folder itself, checked for links.
    fn child(&self, root: &Path, relative: &str) -> Result<PathBuf> {
        let target = resolve_inside(root, Some(relative))?;
        if target == root {
            return Err(VaultError::refused(ROOT_IS_FIXED));
        }
        assert_inside(&self.fs, root, &target)?;
        match self.fs.realpath(&target) {
            Ok(real) if real == root => Err(VaultError::refused(ROOT_IS_FIXED)),
            Ok(_) => Ok(target),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(target),
            Err(e) => Err(e.into()),
        }
    }

    pub fn create_folder(
        &self,
        vault_id: Option<&str>,
        parent_path: Option<&str>,
        name: &str,
    ) -> Result<Changed<Folder>> {
        let root = self.target_root(vault_id)?;
        self.locked(&root, || {
            let parent = normalize_relative(parent_path)?;
            let name = sanitize_folder_name(name)?;
            let relative = parent.map_or_else(|| name.clone(), |p| format!("{p}/{name}"));
            let path = self.child(&root, &relative)?;
            self.fs.create_dir(&path)?;
            self.changed_folder(&root, &to_relative(&root, &path))
        })
    }

    /// Renames a folder; the notes inside keep their ids.
    pub fn rename_folder(
        &self,
        vault_id: Option<&str>,
        relative_path: &str,
        name: &str,
    ) -> Result<Changed<Folder>> {
        let root = self.target_root(vault_id)?;
        self.locked(&root, || {
            let source = self.child(&root, relative_path)?;
            let renamed = source.parent().unwrap_or(&root).join(sanitize_folder_name(name)?);
            let target = self.child(&root, &to_relative(&root, &renamed))?;
            self.fs.rename(&source, &target)?;
            let relative = to_relative(&root, &target);
            self.move_manifest_folder(&root, &to_relative(&root, &source), &relative)?;
            self.changed_folder(&root, &relative)
        })
    }

    /// Moves a folder into another (`None`: the root); the notes inside keep their ids.
    pub fn move_folder(
        &self,
        vault_id: Option<&str>,
        relative_path: &str,
        parent_path: Option<&str>,
    ) -> Result<Snapshot> {
        let root = self.target_root(vault_id)?;
        self.locked(&root, || {
            let source = self.child(&root, relative_path)?;
            let directory = resolve_inside(&root, parent_path)?;
            assert_inside(&self.fs, &root, &directory)?;
            self.fs.create_dir_all(&directory)?;
            let target = directory.join(source.file_name().unwrap_or_default());
            assert_inside(&self.fs, &root, &target)?;
            self.fs.rename(&source, &target)?;
            self.move_manifest_folder(&root, &to_relative(&root, &source), &to_relative(&root, &target))?;
            scan::scan(&self.fs, &root)
        })
    }

    pub fn trash_folder(
        &self,
        vault_id: Option<&str>,
        relative_path: &str,
        trash: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<Snapshot> {
        let root = self.target_root(vault_id)?;
        self.locked(&root, || {
            trash(&self.child(&root, relative_path)?)?;
            scan::scan(&self.fs, &root)
        })
    }

    /// Opens the folder itself in the system file manager.
    pub fn reveal_root(
        &self,
        vault_id: Option<&str>,
        open: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<()> {
        Ok(open(&self.target_root(vault_id)?)?)
    }

    /// Shows a note's file in the system file manager.
    pub fn reveal_note(&self, note_id: &str, show: impl FnOnce(&Path)) -> Result<()> {
        let root = self.note_root(note_id)?;
        self.locked(&root, || {
            let note = self.find_note(&root, note_id)?.note;
            show(&resolve_inside(&root, Some(&note.relative_path))?);
            Ok(())
        })
    }

    pub fn reveal_folder(
        &self,
        vault_id: Option<&str>,
        relative_path: &str,
        show: impl FnOnce(&Path),
    ) -> Result<()> {
        let root = self.target_root(vault_id)?;
        show(&resolve_inside(&root, Some(relative_path))?);
        Ok(())
    }

    fn changed_folder(&self, root: &Path, relative: &str) -> Result<Changed<Folder>> {
        let snapshot = scan::scan(&self.fs, root)?;
        let value = snapshot
            .folders
            .iter()
            .find(|f| f.relative_path == relative)
            .cloned()
            .ok_or_else(|| VaultError::refused("Local folder was changed but could not be indexed."))?;
        Ok(Changed { value, snapshot })
    }

    fn move_manifest_entry(&self, root: &Path, from: &str, to: &str) -> Result<()> {
        let mut manifest = Manifest::read(&self.fs, root)?;
        if let Some(note) = manifest.notes.shift_remove(from) {
            manifest.notes.insert(to.to_string(), note);
            manifest.write(&self.fs, root)?;
        }
        Ok(())
    }

    fn move_manifest_folder(&self, root: &Path, from: &str, to: &str) -> Result<()> {
        let mut manifest = Manifest::read(&self.fs, root)?;
        manifest.notes = std::mem::take(&mut manifest.notes)
            .into_iter()
            .map(|(path, note)| match path.strip_prefix(from) {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => (format!("{to}{rest}"), note),
                _ => (path, note),
            })
            .collect();
        manifest.write(&self.fs, root)
    }
}

/// The result of a change: what changed, and the folder as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Changed<T> {
    pub value: T,
    pub snapshot: Snapshot,
}

fn check_revision(current_hash: &str, expected: &Revision) -> Result<()> {
    if current_hash != expected.content_hash {
        return Err(VaultError::refused("File changed on disk. Reload it or save a copy before writing."));
    }
    Ok(())
}

/// `https:`, `file:`, `C:` and so on.
fn has_scheme(link: &str) -> bool {
    let Some((scheme, _)) = link.split_once(':') else { return false };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
}

fn open_no_follow(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    options.open(path)
}

fn same_file(before: &std::fs::Metadata, after: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return false;
        }
    }
    before.len() == after.len() && before.modified().ok() == after.modified().ok()
}
