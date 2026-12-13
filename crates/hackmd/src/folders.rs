//! Builds the folder tree the sidebar shows from HackMD's folders and notes.
//!
//! A note's `folder_paths` is one ancestry path, from the top folder down to the folder that
//! holds it, so a note belongs only to the last folder in it that is known.

use crate::model::{FolderOrder, FolderPath, Note};
use std::cmp::Ordering;
use std::collections::HashMap;

/// The id of the node for notes outside any folder.
pub const UNFILED_FOLDER_ID: &str = "__hackdesk_unfiled__";
/// The folder order key for top-level folders.
pub const ROOT_FOLDER_ORDER_KEY: &str = "root";

#[derive(Clone, Debug, PartialEq)]
pub struct TreeNote<'a> {
    pub note: &'a Note,
    /// Folder names from the top, joined with ` / `; empty outside any folder.
    pub folder_label: String,
    pub folder_path: Vec<FolderPath>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FolderNode<'a> {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    /// This folder and its ancestors, from the top.
    pub folder_path: Vec<FolderPath>,
    pub children: Vec<FolderNode<'a>>,
    pub notes: Vec<TreeNote<'a>>,
}

impl<'a> FolderNode<'a> {
    fn new(folder: &FolderPath) -> Self {
        Self {
            id: folder.id.clone(),
            name: if folder.name.is_empty() { "Folder".into() } else { folder.name.clone() },
            parent_id: folder.parent_id.clone(),
            icon: folder.icon.clone(),
            color: folder.color.clone(),
            folder_path: Vec::new(),
            children: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Finds a folder in this subtree.
    pub fn find(&self, id: &str) -> Option<&FolderNode<'a>> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FolderTree<'a> {
    pub roots: Vec<FolderNode<'a>>,
    /// Notes outside any known folder.
    pub unfiled: FolderNode<'a>,
    /// Every note, newest first.
    pub all_notes: Vec<TreeNote<'a>>,
}

impl<'a> FolderTree<'a> {
    pub fn find(&self, id: &str) -> Option<&FolderNode<'a>> {
        self.roots.iter().find_map(|root| root.find(id))
    }
}

/// Names compare without case; HackDesk uses `localeCompare`, so a few accented names may sort
/// differently.
fn compare_names(left: &str, right: &str) -> Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

/// Folders in HackMD's saved order come first, in that order; the rest follow by name.
fn compare_folders(left: &FolderNode, right: &FolderNode, ordered: &[String]) -> Ordering {
    let position = |id: &str| ordered.iter().position(|o| o == id);
    match (position(&left.id), position(&right.id)) {
        (Some(l), Some(r)) if l != r => l.cmp(&r),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => compare_names(&left.name, &right.name),
    }
}

/// Newest first, then by title.
fn compare_notes(left: &TreeNote, right: &TreeNote) -> Ordering {
    let time = |n: &TreeNote| n.note.updated_at_millis.unwrap_or(0);
    time(right).cmp(&time(left)).then_with(|| compare_names(&left.note.title, &right.note.title))
}

fn folder_label(path: &[FolderPath]) -> String {
    path.iter().map(|f| f.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" / ")
}

/// Builds the tree. Folders come from `folders` and from the notes' paths; a folder whose parent
/// is unknown becomes a top-level folder.
pub fn build_folder_tree<'a>(
    notes: &'a [Note],
    folders: &[FolderPath],
    order: Option<&FolderOrder>,
) -> FolderTree<'a> {
    let mut known: Vec<FolderPath> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for folder in folders.iter().chain(notes.iter().flat_map(|n| n.folder_paths.iter())) {
        if folder.id.is_empty() || !seen.insert(folder.id.clone()) {
            continue;
        }
        let mut folder = folder.clone();
        if folder.parent_id.as_deref() == Some(folder.id.as_str()) {
            folder.parent_id = None;
        }
        known.push(folder);
    }
    let ids: std::collections::HashSet<&str> = known.iter().map(|f| f.id.as_str()).collect();
    let mut children: HashMap<Option<String>, Vec<&FolderPath>> = HashMap::new();
    for folder in &known {
        let parent = folder.parent_id.clone().filter(|p| ids.contains(p.as_str()));
        children.entry(parent).or_default().push(folder);
    }

    // Notes go to the last folder of their path that is known.
    let mut notes_by_folder: HashMap<&str, Vec<&'a Note>> = HashMap::new();
    let mut unfiled_notes = Vec::new();
    for note in notes {
        match note.folder_paths.iter().rev().find(|f| ids.contains(f.id.as_str())) {
            Some(folder) => notes_by_folder.entry(folder.id.as_str()).or_default().push(note),
            None => unfiled_notes.push(note),
        }
    }

    fn build<'a>(
        folder: &FolderPath,
        ancestors: &[FolderPath],
        children: &HashMap<Option<String>, Vec<&FolderPath>>,
        notes_by_folder: &HashMap<&str, Vec<&'a Note>>,
        order: Option<&FolderOrder>,
        all_notes: &mut Vec<TreeNote<'a>>,
    ) -> FolderNode<'a> {
        let mut node = FolderNode::new(folder);
        node.parent_id = ancestors.last().map(|a| a.id.clone());
        let mut path = ancestors.to_vec();
        path.push(FolderPath {
            id: node.id.clone(),
            name: node.name.clone(),
            icon: node.icon.clone(),
            color: node.color.clone(),
            parent_id: node.parent_id.clone(),
            client_id: None,
        });
        let label = Some(folder_label(&path)).filter(|l| !l.is_empty()).unwrap_or_else(|| node.name.clone());
        for note in notes_by_folder.get(node.id.as_str()).into_iter().flatten() {
            let entry = TreeNote { note, folder_label: label.clone(), folder_path: path.clone() };
            all_notes.push(entry.clone());
            node.notes.push(entry);
        }
        node.notes.sort_by(compare_notes);
        node.children = children
            .get(&Some(node.id.clone()))
            .into_iter()
            .flatten()
            .map(|child| build(child, &path, children, notes_by_folder, order, all_notes))
            .collect();
        let ordered = order.and_then(|o| o.get(&node.id)).map(Vec::as_slice).unwrap_or_default();
        node.children.sort_by(|l, r| compare_folders(l, r, ordered));
        node.folder_path = path;
        node
    }

    let mut all_notes = Vec::new();
    let mut roots: Vec<FolderNode> = children
        .get(&None)
        .into_iter()
        .flatten()
        .map(|folder| build(folder, &[], &children, &notes_by_folder, order, &mut all_notes))
        .collect();
    let ordered = order.and_then(|o| o.get(ROOT_FOLDER_ORDER_KEY)).map(Vec::as_slice).unwrap_or_default();
    roots.sort_by(|l, r| compare_folders(l, r, ordered));

    let mut unfiled = FolderNode::new(&FolderPath {
        id: UNFILED_FOLDER_ID.into(),
        name: "Root".into(),
        ..FolderPath::default()
    });
    unfiled.notes = unfiled_notes
        .into_iter()
        .map(|note| TreeNote { note, folder_label: String::new(), folder_path: Vec::new() })
        .collect();
    unfiled.notes.sort_by(compare_notes);
    all_notes.extend(unfiled.notes.iter().cloned());
    all_notes.sort_by(compare_notes);
    FolderTree { roots, unfiled, all_notes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str, parent: Option<&str>) -> FolderPath {
        FolderPath {
            id: id.into(),
            name: name.into(),
            parent_id: parent.map(Into::into),
            ..FolderPath::default()
        }
    }

    fn note(id: &str, title: &str, updated: Option<i64>, folder_paths: Vec<FolderPath>) -> Note {
        Note {
            id: id.into(),
            title: title.into(),
            short_id: id.into(),
            updated_at_millis: updated,
            folder_paths,
            ..Note::default()
        }
    }

    fn ids<'a>(nodes: impl IntoIterator<Item = &'a FolderNode<'a>>) -> Vec<&'a str> {
        nodes.into_iter().map(|n| n.id.as_str()).collect()
    }

    // hackmd-folders.test.ts: "builds nested folders from parentId and assigns notes only to the leaf folder"
    #[test]
    fn nested_folders_hold_notes_only_in_the_leaf() {
        let path = vec![folder("root", "Projects", None), folder("child", "Q2", Some("root"))];
        let notes = [note("note-1", "Nested note", Some(2000), path)];
        let tree = build_folder_tree(&notes, &[], None);
        assert_eq!(ids(&tree.roots), ["root"]);
        assert_eq!(ids(&tree.roots[0].children), ["child"]);
        assert!(tree.roots[0].notes.is_empty());
        let leaf = &tree.roots[0].children[0].notes[0];
        assert_eq!((leaf.note.id.as_str(), leaf.folder_label.as_str()), ("note-1", "Projects / Q2"));
        assert_eq!(tree.all_notes.len(), 1);
        assert_eq!(tree.all_notes[0].folder_label, "Projects / Q2");
    }

    // hackmd-folders.test.ts: "falls back missing parents to root folders"
    #[test]
    fn folders_with_unknown_parents_become_top_level() {
        let notes =
            [note("note-1", "Orphan folder note", None, vec![folder("orphan", "Orphan", Some("missing"))])];
        let tree = build_folder_tree(&notes, &[], None);
        assert_eq!(ids(&tree.roots), ["orphan"]);
        assert_eq!(tree.roots[0].parent_id, None);
    }

    // hackmd-folders.test.ts: "places notes without folders at the root without a visible folder label"
    #[test]
    fn notes_outside_folders_have_no_label() {
        let notes = [note("note-1", "Loose note", None, vec![])];
        let tree = build_folder_tree(&notes, &[], None);
        assert_eq!(tree.unfiled.id, UNFILED_FOLDER_ID);
        assert_eq!(tree.unfiled.notes.len(), 1);
        assert_eq!(
            (tree.unfiled.notes[0].note.id.as_str(), tree.unfiled.notes[0].folder_label.as_str()),
            ("note-1", "")
        );
    }

    // hackmd-folders.test.ts: "keeps API folders even when they have no notes"
    #[test]
    fn empty_folders_are_kept() {
        let tree = build_folder_tree(
            &[],
            &[folder("folder-1", "Projects", None), folder("folder-2", "Q2", Some("folder-1"))],
            None,
        );
        assert_eq!(ids(&tree.roots), ["folder-1"]);
        assert_eq!((tree.roots[0].name.as_str(), tree.roots[0].notes.len()), ("Projects", 0));
        assert_eq!(
            (tree.roots[0].children[0].id.as_str(), tree.roots[0].children[0].name.as_str()),
            ("folder-2", "Q2")
        );
    }

    // hackmd-folders.test.ts: "treats folderPaths as one ancestry path instead of multiple folder memberships"
    #[test]
    fn a_folder_path_is_one_ancestry_not_many_folders() {
        let path = vec![folder("alpha", "Alpha", None), folder("beta", "Beta", Some("alpha"))];
        let notes = [note("note-1", "Nested note", None, path)];
        let tree = build_folder_tree(&notes, &[], None);
        assert!(tree.find("alpha").unwrap().notes.is_empty());
        assert_eq!(
            tree.find("beta").unwrap().notes.iter().map(|n| n.note.id.as_str()).collect::<Vec<_>>(),
            ["note-1"]
        );
        assert_eq!(
            tree.all_notes.iter().map(|n| n.folder_label.as_str()).collect::<Vec<_>>(),
            ["Alpha / Beta"]
        );
    }

    // hackmd-folders.test.ts: "sorts folders by name and notes by updated time descending"
    #[test]
    fn folders_sort_by_name_and_notes_newest_first() {
        let zeta = || vec![folder("zeta", "Zeta", None)];
        let notes = [
            note("older", "Older", Some(1000), zeta()),
            note("newer", "Newer", Some(3000), zeta()),
            note("alpha-note", "Alpha", Some(2000), vec![folder("alpha", "Alpha", None)]),
        ];
        let tree = build_folder_tree(&notes, &[], None);
        assert_eq!(tree.roots.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Alpha", "Zeta"]);
        assert_eq!(
            tree.find("zeta").unwrap().notes.iter().map(|n| n.note.id.as_str()).collect::<Vec<_>>(),
            ["newer", "older"]
        );
    }

    // hackmd-folders.test.ts: "sorts folders by HackMD folder order before falling back to names"
    #[test]
    fn hackmd_folder_order_comes_before_names() {
        let folders = [
            folder("alpha", "Alpha", None),
            folder("zeta", "Zeta", None),
            folder("beta", "Beta", None),
            folder("child-a", "Child A", Some("zeta")),
            folder("child-b", "Child B", Some("zeta")),
        ];
        let order = FolderOrder::from([
            ("root".into(), vec!["zeta".into(), "alpha".into()]),
            ("zeta".into(), vec!["child-b".into(), "child-a".into()]),
        ]);
        let tree = build_folder_tree(&[], &folders, Some(&order));
        assert_eq!(ids(&tree.roots), ["zeta", "alpha", "beta"]);
        assert_eq!(ids(&tree.find("zeta").unwrap().children), ["child-b", "child-a"]);
    }
}
