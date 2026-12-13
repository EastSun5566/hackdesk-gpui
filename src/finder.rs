//! The Note Finder's results: which notes match a query, in what order, with which snippet.
//!
//! Ported from HackDesk's `applyNoteFinder` (`electron-note-finder.ts`). A note matches when its
//! title or folder contains the query, ignoring case, or when the note index found the query in
//! its text. Matches are listed most recently changed first, then by title.

use crate::search::{MATCH_END, MATCH_START};
use crate::vault::Snapshot;
use std::collections::HashMap;
use std::ops::Range;

/// One note in the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinderResult {
    pub note_id: String,
    pub title: String,
    /// The folder the note is in, or "Root".
    pub folder: String,
    /// Text around the match in the note, when its text matched.
    pub snippet: Option<String>,
}

/// The notes of `snapshot` that match `query`. `text_matches` maps note ids to snippets for the
/// notes whose text matched. An empty query matches nothing: the finder then shows the tree.
pub fn results(
    snapshot: &Snapshot,
    query: &str,
    text_matches: &HashMap<String, String>,
) -> Vec<FinderResult> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<_> = snapshot
        .notes
        .iter()
        .filter(|note| {
            let fields = format!("{} {}", note.title, note.parent_path.as_deref().unwrap_or_default());
            fields.to_lowercase().contains(&query) || text_matches.contains_key(&note.id)
        })
        .collect();
    found.sort_by(|a, b| {
        let updated = |n: &crate::vault::NoteSummary| n.updated_at_millis.unwrap_or(0.0);
        updated(b).total_cmp(&updated(a)).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    found
        .into_iter()
        .map(|note| FinderResult {
            note_id: note.id.clone(),
            title: note.title.clone(),
            folder: note.parent_path.clone().unwrap_or_else(|| "Root".into()),
            snippet: text_matches.get(&note.id).cloned(),
        })
        .collect()
}

/// A snippet as text to draw, and the ranges of it that matched.
///
/// ```
/// use hackdesk_gpui::finder::split_snippet;
/// let (text, matches) = split_snippet("a \u{1}plan\u{2} for");
/// assert_eq!(text, "a plan for");
/// assert_eq!(matches, [2..6]);
/// ```
pub fn split_snippet(snippet: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::with_capacity(snippet.len());
    let mut matches = Vec::new();
    let mut start = None;
    for c in snippet.chars() {
        match c {
            MATCH_START => start = Some(text.len()),
            MATCH_END => {
                if let Some(start) = start.take() {
                    matches.push(start..text.len());
                }
            }
            c => text.push(c),
        }
    }
    (text, matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{NoteSummary, Revision};

    fn note(id: &str, title: &str, parent: Option<&str>, updated: f64) -> NoteSummary {
        NoteSummary {
            id: id.into(),
            title: title.into(),
            relative_path: format!("{}{title}.md", parent.map(|p| format!("{p}/")).unwrap_or_default()),
            parent_path: parent.map(Into::into),
            created_at_millis: None,
            updated_at_millis: Some(updated),
            revision: Revision { content_hash: String::new(), mtime_ms: 0.0 },
        }
    }

    fn snapshot(notes: Vec<NoteSummary>) -> Snapshot {
        Snapshot {
            vault_id: "v".into(),
            root_path: "/v".into(),
            scanned_at_millis: 0,
            notes,
            folders: Vec::new(),
            skipped_files: Vec::new(),
        }
    }

    #[test]
    fn titles_folders_and_text_match_newest_first() {
        let snapshot = snapshot(vec![
            note("a", "Plan", None, 1.0),
            note("b", "Ideas", Some("Planning"), 3.0),
            note("c", "Retro", None, 2.0),
            note("d", "Budget", None, 4.0),
        ]);
        let text = HashMap::from([("c".to_owned(), "the \u{1}plan\u{2}".to_owned())]);
        let found = results(&snapshot, " PLAN ", &text);
        let ids: Vec<_> = found.iter().map(|r| r.note_id.as_str()).collect();
        assert_eq!(ids, ["b", "c", "a"]);
        assert_eq!(found[0].folder, "Planning");
        assert_eq!(found[1].snippet.as_deref(), Some("the \u{1}plan\u{2}"));
        assert_eq!(found[2].snippet, None);
        assert!(results(&snapshot, "  ", &text).is_empty());
    }

    #[test]
    fn equal_times_sort_by_title_ignoring_case() {
        let snapshot = snapshot(vec![note("a", "beta", None, 1.0), note("b", "Alpha", None, 1.0)]);
        let ids: Vec<_> = results(&snapshot, "a", &HashMap::new()).into_iter().map(|r| r.note_id).collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn snippets_split_into_text_and_matches() {
        assert_eq!(split_snippet("\u{1}多\u{2}語 \u{1}x\u{2}"), ("多語 x".into(), vec![0..3, 7..8]));
        assert_eq!(split_snippet("no match"), ("no match".into(), vec![]));
    }
}
