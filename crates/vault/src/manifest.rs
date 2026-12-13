//! The manifest, `.hackdesk/manifest.json`: the folder's id, and each note's id by path.
//!
//! ```json
//! { "version": 1, "vaultId": "…", "notes": { "Projects/Plan.md": {
//!     "id": "…", "contentHash": "…", "fileIdentity": { "dev": "…", "ino": "…", "birthtimeNs": "…" } } } }
//! ```
//!
//! The content hash and the file identity (device, inode and birth time) let a scan recognise a
//! note that was renamed or moved outside HackDesk, and keep its id.

use crate::fs::Fs;
use crate::paths::{MANIFEST_DIR, assert_inside};
use crate::{Result, VaultError};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: u8,
    pub vault_id: String,
    /// In scan order, so an unchanged folder writes the same file again.
    pub notes: IndexMap<String, ManifestNote>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestNote {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_identity: Option<FileIdentity>,
}

/// What a file is, independent of its name. Numbers are strings, as JSON numbers cannot hold
/// them exactly.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIdentity {
    pub dev: String,
    pub ino: String,
    pub birthtime_ns: String,
}

impl FileIdentity {
    /// Accepts only plain decimal numbers; the inode and birth time must not be 0.
    pub fn from_value(value: Option<&Value>) -> Option<Self> {
        let o = value?.as_object()?;
        let decimal = |key: &str, zero_ok: bool| {
            let s = o.get(key)?.as_str()?;
            let valid = !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_digit())
                && (s == "0" && zero_ok || !s.starts_with('0'));
            valid.then(|| s.to_string())
        };
        Some(Self {
            dev: decimal("dev", true)?,
            ino: decimal("ino", false)?,
            birthtime_ns: decimal("birthtimeNs", false)?,
        })
    }
}

impl Manifest {
    pub fn new() -> Self {
        Self { version: 1, vault_id: uuid::Uuid::new_v4().to_string(), notes: IndexMap::new() }
    }

    pub fn path(root: &Path) -> PathBuf {
        root.join(MANIFEST_DIR).join("manifest.json")
    }

    /// Reads the manifest; a folder without one gets a new one (not written yet). Entries without
    /// an id are dropped; a manifest of the wrong shape is an error, never replaced.
    pub fn read(fs: &Fs, root: &Path) -> Result<Self> {
        let path = Self::path(root);
        assert_inside(fs, root, &path)?;
        let content = match fs.read_text(&path) {
            Ok(content) => content,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::new()),
            Err(e) => return Err(e.into()),
        };
        let invalid = || {
            VaultError::refused(
                "Local vault manifest is invalid. Repair or remove .hackdesk/manifest.json explicitly.",
            )
        };
        let parsed: Value = serde_json::from_str(&content).map_err(|e| VaultError::refused(e.to_string()))?;
        let version = parsed.get("version").and_then(Value::as_f64);
        let vault_id = parsed.get("vaultId").and_then(Value::as_str);
        let (Some(1.0), Some(vault_id), Some(notes)) =
            (version, vault_id, parsed.get("notes").and_then(Value::as_object))
        else {
            return Err(invalid());
        };
        let notes = notes
            .iter()
            .filter_map(|(path, entry)| {
                let id = entry.get("id")?.as_str().filter(|id| !id.is_empty())?;
                Some((
                    path.clone(),
                    ManifestNote {
                        id: id.to_string(),
                        content_hash: entry.get("contentHash").and_then(Value::as_str).map(str::to_string),
                        file_identity: FileIdentity::from_value(entry.get("fileIdentity")),
                    },
                ))
            })
            .collect();
        Ok(Self { version: 1, vault_id: vault_id.to_string(), notes })
    }

    /// Writes the manifest atomically, unless the file already holds exactly this.
    pub fn write(&self, fs: &Fs, root: &Path) -> Result<()> {
        let path = Self::path(root);
        assert_inside(fs, root, &path)?;
        fs.create_dir_all(&root.join(MANIFEST_DIR))?;
        let content = serde_json::to_string_pretty(self).map_err(io::Error::other)? + "\n";
        match fs.read_text(&path) {
            Ok(existing) if existing == content => return Ok(()),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(fs.write_atomic(&path, content.as_bytes())?)
    }

    /// The path of the note with this id.
    pub fn path_of(&self, id: &str) -> Option<&str> {
        self.notes.iter().find(|(_, note)| note.id == id).map(|(path, _)| path.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_identities_must_be_plain_numbers() {
        let id = |v: Value| FileIdentity::from_value(Some(&v));
        assert!(id(json!({ "dev": "0", "ino": "2", "birthtimeNs": "3" })).is_some());
        assert!(id(json!({ "dev": "0", "ino": "0", "birthtimeNs": "1" })).is_none());
        assert!(id(json!({ "dev": 1, "ino": "2", "birthtimeNs": "3" })).is_none());
        assert!(id(json!({ "dev": "01", "ino": "2", "birthtimeNs": "3" })).is_none());
    }
}
