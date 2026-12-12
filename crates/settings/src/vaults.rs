//! Local Vault folders, and Local workspaces: named sets of those folders that the sidebar shows
//! together as roots.

use crate::json::{js_len, new_id, stored_id};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashSet;

/// At most this many folders, workspaces, and folders in one workspace.
pub const MAX: usize = 32;
const DEFAULT_WORKSPACE_NAME: &str = "Local workspace";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalVaults {
    pub vaults: Vec<Vault>,
    pub active_vault_id: Option<String>,
    /// Empty keeps the single-folder view.
    pub workspaces: Vec<Workspace>,
    pub active_workspace_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Vault {
    /// Stable, so renaming or moving the folder keeps referring to the same vault.
    pub id: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub vault_ids: Vec<String>,
}

/// A change to the workspaces, as the sidebar asks for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceChange {
    /// Creates a workspace of known folders and opens it.
    Create {
        name: String,
        vault_ids: Vec<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    /// Replaces a workspace's folders; none deletes it.
    SetVaults {
        id: String,
        vault_ids: Vec<String>,
    },
    /// Opens a workspace, or with `None` returns to the single-folder view.
    Activate {
        id: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitReached {
    Folders,
    FoldersInWorkspace,
    Workspaces,
}

impl std::fmt::Display for LimitReached {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Folders => "Folder limit reached. Remove a folder before adding another.",
            Self::FoldersInWorkspace => "This workspace has reached its folder limit.",
            Self::Workspaces => "Workspace limit reached. Remove a workspace before creating another.",
        })
    }
}

impl std::error::Error for LimitReached {}

fn vault_path(value: Option<&Value>) -> Option<String> {
    let path = value?.as_str()?.trim();
    (!path.is_empty() && js_len(path) <= 4096).then(|| path.to_string())
}

fn workspace_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && js_len(name) <= 200).then(|| name.to_string())
}

/// Known ids only, in order, without repeats, at most [`MAX`].
fn known_ids<'a>(ids: impl IntoIterator<Item = &'a str>, known: &HashSet<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        let id = id.trim();
        if known.contains(id) && !out.iter().any(|o| o == id) {
            out.push(id.to_string());
            if out.len() >= MAX {
                break;
            }
        }
    }
    out
}

impl LocalVaults {
    /// Reads any stored value. Never fails: damaged entries are dropped, and the shape from
    /// before several folders were supported (`{ "path": … }`) becomes one active folder.
    pub fn from_stored(value: Option<&Value>) -> Self {
        let empty = Map::new();
        let source = value.and_then(Value::as_object).unwrap_or(&empty);
        let legacy = if source.contains_key("path") && !source.contains_key("vaults") {
            vault_path(source.get("path")).map(|path| {
                vec![Value::from(Map::from_iter([
                    ("id".to_string(), Value::from(new_id())),
                    ("path".to_string(), Value::from(path)),
                ]))]
            })
        } else {
            None
        };
        let raw_vaults = legacy.as_ref().or_else(|| source.get("vaults").and_then(Value::as_array));

        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        let mut vaults = Vec::new();
        for raw in raw_vaults.into_iter().flatten() {
            let Some(raw) = raw.as_object() else { continue };
            let Some(path) = vault_path(raw.get("path")) else { continue };
            let id = stored_id(raw.get("id")).unwrap_or_else(new_id);
            // The same folder listed twice is one vault: the first entry wins.
            if ids.contains(&id) || paths.contains(&path) {
                continue;
            }
            ids.insert(id.clone());
            paths.insert(path.clone());
            vaults.push(Vault { id, path });
            if vaults.len() >= MAX {
                break;
            }
        }
        if vaults.is_empty() {
            return Self::default();
        }

        let active = source.get("activeVaultId").and_then(Value::as_str).map(str::trim);
        let active_vault_id = active.filter(|id| ids.contains(*id)).unwrap_or(&vaults[0].id).to_string();
        let known: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let (workspaces, active_workspace_id) = stored_workspaces(source, &known);
        Self { vaults, active_vault_id: Some(active_vault_id), workspaces, active_workspace_id }
    }

    pub fn active(&self) -> Option<&Vault> {
        self.vaults.iter().find(|v| Some(&v.id) == self.active_vault_id.as_ref()).or(self.vaults.first())
    }

    pub fn active_path(&self) -> Option<&str> {
        self.active().map(|v| v.path.as_str())
    }

    pub fn active_workspace(&self) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| Some(&w.id) == self.active_workspace_id.as_ref())
    }

    /// The folders the active workspace shows as roots; none without an active workspace.
    pub fn workspace_vaults(&self) -> Vec<&Vault> {
        let Some(workspace) = self.active_workspace() else { return Vec::new() };
        workspace.vault_ids.iter().filter_map(|id| self.vaults.iter().find(|v| &v.id == id)).collect()
    }

    /// Adds a folder and makes it active; a folder already known is just made active. Adding while
    /// a workspace is open adds the folder to it. A blank path changes nothing.
    pub fn add(&mut self, path: &str) -> Result<(), LimitReached> {
        let path = path.trim();
        if path.is_empty() {
            return Ok(());
        }
        if let Some(existing) = self.vaults.iter().find(|v| v.path == path) {
            self.active_vault_id = Some(existing.id.clone());
            return Ok(());
        }
        if self.vaults.len() >= MAX {
            return Err(LimitReached::Folders);
        }
        if self.active_workspace().is_some_and(|w| w.vault_ids.len() >= MAX) {
            return Err(LimitReached::FoldersInWorkspace);
        }
        let id = new_id();
        if let Some(active) = self.active_workspace_id.clone()
            && let Some(workspace) = self.workspaces.iter_mut().find(|w| w.id == active)
        {
            workspace.vault_ids.push(id.clone());
        }
        self.vaults.push(Vault { id: id.clone(), path: path.to_string() });
        self.active_vault_id = Some(id);
        Ok(())
    }

    /// Makes `id` the active folder. Returns false, changing nothing, for an unknown id.
    pub fn activate(&mut self, id: &str) -> bool {
        if !self.vaults.iter().any(|v| v.id == id) {
            return false;
        }
        self.active_vault_id = Some(id.to_string());
        true
    }

    /// Forgets a folder. It leaves every workspace that held it, and a workspace left empty is
    /// deleted. If it was active, another folder becomes active, from the open workspace if there
    /// is one. Returns false, changing nothing, for an unknown id.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.vaults.len();
        self.vaults.retain(|v| v.id != id);
        if self.vaults.len() == before {
            return false;
        }
        if self.vaults.is_empty() {
            *self = Self::default();
            return true;
        }
        for workspace in &mut self.workspaces {
            workspace.vault_ids.retain(|v| v != id);
        }
        self.workspaces.retain(|w| !w.vault_ids.is_empty());
        if self.active_workspace().is_none() {
            self.active_workspace_id = None;
        }
        if self.active_vault_id.as_deref() == Some(id) {
            self.active_vault_id = Some(self.vaults[0].id.clone());
        }
        if let Some(workspace) = self.active_workspace() {
            if !self.active_vault_id.as_ref().is_some_and(|a| workspace.vault_ids.contains(a)) {
                self.active_vault_id = Some(workspace.vault_ids[0].clone());
            }
        } else if !self.active_vault_id.as_ref().is_some_and(|a| self.vaults.iter().any(|v| &v.id == a)) {
            self.active_vault_id = Some(self.vaults[0].id.clone());
        }
        true
    }

    /// Applies a change from the sidebar. Returns false when it changed nothing.
    pub fn apply(&mut self, change: WorkspaceChange) -> Result<bool, LimitReached> {
        Ok(match change {
            WorkspaceChange::Create { name, vault_ids } => {
                let Some(id) = self.create_workspace(&name, &vault_ids)? else { return Ok(false) };
                // Creating a workspace opens it.
                self.open_workspace(Some(&id));
                true
            }
            WorkspaceChange::Rename { id, name } => self.rename_workspace(&id, &name),
            WorkspaceChange::Delete { id } => self.remove_workspace(&id),
            WorkspaceChange::SetVaults { id, vault_ids } => self.set_workspace_vaults(&id, &vault_ids),
            WorkspaceChange::Activate { id } => self.open_workspace(id.as_deref()),
        })
    }

    /// Adds a workspace of the known folders in `vault_ids`, without opening it. Returns its id,
    /// or `None` (changing nothing) when no folder is known.
    pub fn create_workspace(
        &mut self,
        name: &str,
        vault_ids: &[String],
    ) -> Result<Option<String>, LimitReached> {
        let known: HashSet<&str> = self.vaults.iter().map(|v| v.id.as_str()).collect();
        let ids = known_ids(vault_ids.iter().map(String::as_str), &known);
        if ids.is_empty() {
            return Ok(None);
        }
        if self.workspaces.len() >= MAX {
            return Err(LimitReached::Workspaces);
        }
        let id = new_id();
        let name = workspace_name(name).unwrap_or_else(|| DEFAULT_WORKSPACE_NAME.into());
        self.workspaces.push(Workspace { id: id.clone(), name, vault_ids: ids });
        Ok(Some(id))
    }

    pub fn rename_workspace(&mut self, id: &str, name: &str) -> bool {
        let Some(name) = workspace_name(name) else { return false };
        let Some(workspace) = self.workspaces.iter_mut().find(|w| w.id == id) else { return false };
        workspace.name = name;
        true
    }

    /// Deletes a workspace; its folders stay known.
    pub fn remove_workspace(&mut self, id: &str) -> bool {
        let before = self.workspaces.len();
        self.workspaces.retain(|w| w.id != id);
        if self.workspaces.len() == before {
            return false;
        }
        if self.active_workspace_id.as_deref() == Some(id) {
            self.active_workspace_id = None;
        }
        true
    }

    /// Makes a workspace active without moving the active folder; `None` returns to the
    /// single-folder view.
    pub fn activate_workspace(&mut self, id: Option<&str>) -> bool {
        match id {
            None => self.active_workspace_id.take().is_some(),
            Some(id) if self.workspaces.iter().any(|w| w.id == id) => {
                self.active_workspace_id = Some(id.to_string());
                true
            }
            Some(_) => false,
        }
    }

    /// Opens a workspace, moving the active folder into it so the sidebar never leads with a
    /// folder outside the open workspace.
    fn open_workspace(&mut self, id: Option<&str>) -> bool {
        let changed = self.activate_workspace(id);
        let first_outside = self.active_workspace().and_then(|w| {
            let inside = self.active_vault_id.as_ref().is_some_and(|a| w.vault_ids.contains(a));
            (!inside).then(|| w.vault_ids[0].clone())
        });
        if let Some(first) = first_outside {
            self.active_vault_id = Some(first);
            return true;
        }
        changed
    }

    /// Replaces a workspace's folders with the known ones in `vault_ids`. None deletes the
    /// workspace: one without roots has nothing to show.
    pub fn set_workspace_vaults(&mut self, id: &str, vault_ids: &[String]) -> bool {
        if !self.workspaces.iter().any(|w| w.id == id) {
            return false;
        }
        let known: HashSet<&str> = self.vaults.iter().map(|v| v.id.as_str()).collect();
        let ids = known_ids(vault_ids.iter().map(String::as_str), &known);
        if ids.is_empty() {
            return self.remove_workspace(id);
        }
        let active_outside = !self.active_vault_id.as_ref().is_some_and(|a| ids.contains(a));
        if self.active_workspace_id.as_deref() == Some(id) && active_outside {
            self.active_vault_id = Some(ids[0].clone());
        }
        if let Some(workspace) = self.workspaces.iter_mut().find(|w| w.id == id) {
            workspace.vault_ids = ids;
        }
        true
    }
}

/// Workspaces from a stored file. One that lost all its folders is dropped, and an active id that
/// no longer exists falls back to the single-folder view.
fn stored_workspaces(source: &Map<String, Value>, known: &HashSet<&str>) -> (Vec<Workspace>, Option<String>) {
    let mut seen = HashSet::new();
    let mut workspaces = Vec::new();
    for raw in source.get("workspaces").and_then(Value::as_array).into_iter().flatten() {
        let Some(raw) = raw.as_object() else { continue };
        let ids =
            raw.get("vaultIds").and_then(Value::as_array).map(|ids| ids.iter().filter_map(Value::as_str));
        let vault_ids = known_ids(ids.into_iter().flatten(), known);
        if vault_ids.is_empty() {
            continue;
        }
        let id = stored_id(raw.get("id")).unwrap_or_else(new_id);
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = raw.get("name").and_then(Value::as_str).and_then(workspace_name);
        workspaces.push(Workspace {
            id,
            name: name.unwrap_or_else(|| DEFAULT_WORKSPACE_NAME.into()),
            vault_ids,
        });
        if workspaces.len() >= MAX {
            break;
        }
    }
    let active = source.get("activeWorkspaceId").and_then(Value::as_str).map(str::trim);
    let active = active.filter(|id| seen.contains(*id)).map(str::to_string);
    (workspaces, active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths(v: &LocalVaults) -> Vec<&str> {
        v.vaults.iter().map(|v| v.path.as_str()).collect()
    }

    fn with(paths: &[&str]) -> LocalVaults {
        let mut v = LocalVaults::default();
        for p in paths {
            v.add(p).unwrap();
        }
        v
    }

    // src/lib/settings.test.ts: "migrates a legacy single-path vault into one active vault"
    #[test]
    fn a_single_stored_path_becomes_one_active_folder() {
        let v = LocalVaults::from_stored(Some(&json!({ "path": "/tmp/vault" })));
        assert_eq!(paths(&v), ["/tmp/vault"]);
        assert_eq!(v.active_vault_id.as_ref(), Some(&v.vaults[0].id));
        assert_eq!(v.active_path(), Some("/tmp/vault"));
        assert_eq!(LocalVaults::from_stored(Some(&json!({ "path": "" }))), LocalVaults::default());
    }

    // src/lib/settings.test.ts: "repairs damaged vault lists without losing the other vaults"
    #[test]
    fn damaged_folder_lists_keep_the_good_entries() {
        let v = LocalVaults::from_stored(Some(&json!({
            "vaults": [
                { "id": "keep", "path": "/tmp/keep" },
                { "id": "keep", "path": "/tmp/duplicate-id" },
                { "id": "second", "path": "/tmp/duplicate-id" },
                { "id": "", "path": "/tmp/blank-id" },
                { "id": "no-path", "path": "" },
                "junk",
            ],
            "activeVaultId": "missing",
        })));
        assert_eq!(paths(&v), ["/tmp/keep", "/tmp/duplicate-id", "/tmp/blank-id"]);
        assert_eq!(v.active_vault_id.as_deref(), Some("keep"));
    }

    // src/lib/settings.test.ts: "adds, activates and forgets vaults through pure helpers"
    #[test]
    fn folders_are_added_activated_and_forgotten() {
        let mut v = with(&["  /tmp/a  "]);
        assert_eq!(v.active_path(), Some("/tmp/a"));
        v.add("/tmp/a").unwrap();
        assert_eq!(v.vaults.len(), 1);
        let a = v.vaults[0].id.clone();
        v.add("/tmp/b").unwrap();
        assert_eq!(paths(&v), ["/tmp/a", "/tmp/b"]);
        assert_eq!(v.active_path(), Some("/tmp/b"));
        assert!(v.activate(&a));
        assert_eq!(v.active_path(), Some("/tmp/a"));
        let before = v.clone();
        assert!(!v.activate("missing"));
        assert!(!v.remove("missing"));
        assert_eq!(v, before);
        let b = v.vaults[1].id.clone();
        assert!(v.remove(&b));
        assert_eq!(v.active_path(), Some("/tmp/a"));
        assert!(v.remove(&a));
        assert_eq!(v, LocalVaults::default());
    }

    // src/lib/settings.test.ts: "groups known folders into named workspaces"
    #[test]
    fn known_folders_group_into_named_workspaces() {
        let two = with(&["/tmp/a", "/tmp/b"]);
        let (a, b) = (two.vaults[0].id.clone(), two.vaults[1].id.clone());

        let mut created = two.clone();
        let id = created
            .create_workspace("  Work  ", &[a.clone(), b.clone(), "missing".into(), a.clone()])
            .unwrap();
        let id = id.unwrap();
        assert_eq!(created.workspaces[0].name, "Work");
        assert_eq!(created.workspaces[0].vault_ids, [a.clone(), b.clone()]);

        let mut blank = two.clone();
        blank.create_workspace("   ", std::slice::from_ref(&a)).unwrap();
        assert_eq!(blank.workspaces[0].name, "Local workspace");
        let mut unknown = two.clone();
        assert_eq!(unknown.create_workspace("Empty", &["missing".into()]), Ok(None));
        assert_eq!(unknown, two);

        let mut active = created.clone();
        assert!(active.activate_workspace(Some(&id)));
        assert_eq!(active.active_workspace().unwrap().name, "Work");
        let roots: Vec<&str> = active.workspace_vaults().iter().map(|v| v.path.as_str()).collect();
        assert_eq!(roots, ["/tmp/a", "/tmp/b"]);
        assert!(!created.clone().activate_workspace(Some("missing")));
        let mut none = active.clone();
        none.activate_workspace(None);
        assert_eq!(none.active_workspace_id, None);

        let mut renamed = active.clone();
        assert!(renamed.rename_workspace(&id, "Studio"));
        assert_eq!(renamed.workspaces[0].name, "Studio");
        assert!(!active.clone().rename_workspace(&id, "  "));

        let mut narrowed = renamed.clone();
        assert!(narrowed.set_workspace_vaults(&id, std::slice::from_ref(&b)));
        assert_eq!(narrowed.workspaces[0].vault_ids, std::slice::from_ref(&b));
        // Removing the last folder removes the workspace, and with it the active workspace.
        assert!(narrowed.set_workspace_vaults(&id, &[]));
        assert!(narrowed.workspaces.is_empty());
        assert_eq!(narrowed.active_workspace_id, None);

        let mut deleted = active.clone();
        assert!(deleted.remove_workspace(&id));
        assert!(deleted.workspaces.is_empty());
        assert_eq!(deleted.active_workspace_id, None);
        assert!(!active.clone().remove_workspace("missing"));
    }

    // src/lib/settings.test.ts: "extends the active workspace when a folder is added and drops it when forgotten"
    #[test]
    fn the_open_workspace_follows_added_and_forgotten_folders() {
        let mut v = with(&["/tmp/a"]);
        let a = v.vaults[0].id.clone();
        let id = v.create_workspace("Work", std::slice::from_ref(&a)).unwrap().unwrap();
        v.activate_workspace(Some(&id));
        v.add("/tmp/b").unwrap();
        let ids: Vec<String> = v.vaults.iter().map(|v| v.id.clone()).collect();
        assert_eq!(v.workspaces[0].vault_ids, ids);
        assert_eq!(v.active_vault_id.as_ref(), Some(&ids[1]));

        v.remove(&ids[1]);
        assert_eq!(v.workspaces[0].vault_ids, std::slice::from_ref(&a));
        v.remove(&a);
        assert!(v.workspaces.is_empty());
        assert_eq!(v.active_workspace_id, None);
    }

    // src/lib/settings.test.ts: "normalizes damaged workspaces instead of failing the whole section"
    #[test]
    fn damaged_workspaces_keep_the_good_entries() {
        let v = LocalVaults::from_stored(Some(&json!({
            "vaults": [{ "id": "v1", "path": "/tmp/a" }, { "id": "v2", "path": "/tmp/b" }],
            "activeVaultId": "v2",
            "workspaces": [
                { "id": "w1", "name": "  Work  ", "vaultIds": ["v1", "v1", "ghost", 4] },
                { "id": "w2", "name": "", "vaultIds": [] },
                { "id": "w1", "name": "Duplicate", "vaultIds": ["v2"] },
                { "id": "w3", "vaultIds": ["v2"] },
                "nope",
            ],
            "activeWorkspaceId": "w3",
        })));
        let w = |id: &str, name: &str, ids: &[&str]| Workspace {
            id: id.into(),
            name: name.into(),
            vault_ids: ids.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(v.workspaces, [w("w1", "Work", &["v1"]), w("w3", "Local workspace", &["v2"])]);
        assert_eq!(v.active_workspace_id.as_deref(), Some("w3"));
        let gone = LocalVaults::from_stored(Some(&json!({
            "vaults": [{ "id": "v1", "path": "/tmp/a" }],
            "activeWorkspaceId": "missing",
        })));
        assert_eq!(gone.active_workspace_id, None);
    }

    // electron/src/main/settings.test.ts: "persists named workspaces and opens one as it is created"
    #[test]
    fn creating_a_workspace_opens_it_with_one_of_its_folders() {
        let mut v = with(&["/tmp/a", "/tmp/b", "/tmp/c"]);
        let (a, b) = (v.vaults[0].id.clone(), v.vaults[1].id.clone());
        // /tmp/c is active, outside the new workspace.
        let change = WorkspaceChange::Create { name: "Work".into(), vault_ids: vec![a.clone(), b.clone()] };
        assert_eq!(v.apply(change), Ok(true));
        assert_eq!(v.active_workspace().unwrap().name, "Work");
        assert_eq!(v.active_vault_id.as_ref(), Some(&a));

        let unknown = WorkspaceChange::Create { name: "None".into(), vault_ids: vec!["ghost".into()] };
        let before = v.clone();
        assert_eq!(v.apply(unknown), Ok(false));
        assert_eq!(v, before);
    }

    #[test]
    fn limits_hold() {
        let mut v = LocalVaults::default();
        for n in 0..MAX {
            v.add(&format!("/tmp/{n}")).unwrap();
        }
        assert_eq!(v.add("/tmp/more"), Err(LimitReached::Folders));
    }
}
