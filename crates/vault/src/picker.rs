//! The in-app folder picker: listing folders anywhere on the computer, creating one, and
//! measuring a folder before it is added as a vault.
//!
//! Unlike the vault itself, the picker follows symbolic links, as the system's folder dialog does.

use crate::paths::{is_ignored, is_markdown};
use crate::scan::{SCAN_CONCURRENCY, compare_names, parallel_map};
use crate::{Result, VaultError};
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// At most this many entries of a folder are listed.
const MAX_ENTRIES: usize = 1000;
/// How many entries a folder is measured up to before HackDesk asks whether it is meant.
pub const SIZE_LIMIT: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub path: PathBuf,
    /// `None` at the top of the file system.
    pub parent: Option<PathBuf>,
    pub home: PathBuf,
    /// Visible folders first, then those starting with a dot, each by name.
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// Whether the picker should offer to open it further.
    pub has_subdirectories: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measure {
    /// Markdown files found.
    pub notes: usize,
    /// Files and folders counted, up to the limit.
    pub entries: usize,
    /// The count stopped at the limit.
    pub exceeds_limit: bool,
}

/// Resolves a typed or chosen path to a real folder.
pub fn resolve_directory(input: &str) -> Result<PathBuf> {
    let trimmed = input.trim();
    if trimmed.is_empty() || !Path::new(trimmed).is_absolute() {
        return Err(VaultError::refused("Choose an absolute folder path."));
    }
    let meta = fs::metadata(trimmed).map_err(|e| {
        VaultError::refused(match e.kind() {
            io::ErrorKind::NotFound => "That folder no longer exists.",
            _ => "That folder cannot be opened.",
        })
    })?;
    if !meta.is_dir() {
        return Err(VaultError::refused("That path is not a folder."));
    }
    Ok(fs::canonicalize(trimmed)?)
}

fn has_subdirectory(directory: &Path) -> bool {
    let Ok(children) = fs::read_dir(directory) else { return false };
    children.flatten().any(|child| match child.file_type() {
        Ok(kind) if kind.is_dir() => true,
        Ok(kind) if kind.is_symlink() => fs::metadata(child.path()).is_ok_and(|m| m.is_dir()),
        _ => false,
    })
}

/// Lists the folders in `path` (the home folder by default). Unreadable entries are left out
/// rather than failing the whole listing.
pub fn browse(path: Option<&str>, home: &Path) -> Result<Listing> {
    let start = path
        .filter(|p| !p.trim().is_empty())
        .map_or_else(|| home.to_string_lossy().into_owned(), str::to_string);
    let canonical = resolve_directory(&start)?;
    let cannot_open = || VaultError::refused("That folder cannot be opened.");
    let mut names: Vec<_> = fs::read_dir(&canonical)
        .map_err(|_| cannot_open())?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|k| k.is_dir() || k.is_symlink()))
        .map(|e| e.file_name())
        .collect();
    names.sort();
    names.truncate(MAX_ENTRIES);
    let entries = parallel_map(&names, SCAN_CONCURRENCY, |name| {
        let path = canonical.join(name);
        let is_dir = fs::metadata(&path).is_ok_and(|m| m.is_dir());
        Ok(is_dir.then(|| Entry {
            name: name.to_string_lossy().into_owned(),
            has_subdirectories: has_subdirectory(&path),
            path,
        }))
    })?;
    let mut entries: Vec<Entry> = entries.into_iter().flatten().collect();
    // Folders starting with a dot come last, as in the system's dialog.
    entries.sort_by(|a, b| {
        a.name.starts_with('.').cmp(&b.name.starts_with('.')).then_with(|| compare_names(&a.name, &b.name))
    });
    Ok(Listing {
        parent: canonical.parent().map(Path::to_path_buf),
        path: canonical,
        home: home.to_path_buf(),
        entries,
    })
}

/// Creates one folder in an existing folder.
pub fn create_directory(parent: &str, name: &str) -> Result<PathBuf> {
    let parent = resolve_directory(parent)?;
    let trimmed = name.trim();
    let usable = !trimmed.is_empty()
        && trimmed != "."
        && trimmed != ".."
        && trimmed.encode_utf16().count() <= 255
        && !trimmed.contains(['/', '\\', '\0'])
        && !is_ignored(trimmed);
    if !usable {
        let shown = if trimmed.is_empty() { name } else { trimmed };
        return Err(VaultError::refused(format!("Folder name \"{shown}\" cannot be used here.")));
    }
    let path = parent.join(trimmed);
    fs::create_dir(&path).map_err(|e| {
        VaultError::refused(match e.kind() {
            io::ErrorKind::AlreadyExists => "A folder with that name already exists.",
            _ => "That folder could not be created.",
        })
    })?;
    Ok(path)
}

/// Counts what adding `root` as a vault would scan, by the scan's rules, stopping at `limit`
/// entries so measuring a huge folder (a home folder, a drive) stays quick.
pub fn measure(root: &Path, limit: usize) -> Measure {
    let (mut entries, mut notes) = (0, 0);
    let mut pending = vec![root.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(children) = fs::read_dir(&current) else { continue };
        for child in children.flatten() {
            let Ok(kind) = child.file_type() else { continue };
            let name = child.file_name();
            let name = name.to_string_lossy();
            if kind.is_symlink() || (kind.is_dir() && is_ignored(&name)) {
                continue;
            }
            entries += 1;
            if entries >= limit {
                return Measure { notes, entries, exceeds_limit: true };
            }
            if kind.is_dir() {
                pending.push(child.path());
            } else if kind.is_file() && is_markdown(&name) {
                notes += 1;
            }
        }
    }
    Measure { notes, entries, exceeds_limit: false }
}
