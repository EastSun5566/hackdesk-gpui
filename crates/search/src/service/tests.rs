//! Ported from HackDesk's `note-index-service.test.ts`.

use super::*;
use crate::vault_index::tests::{snapshot, summary};
use futures::executor::block_on;
use hackdesk_vault::{IndexedNote, NoteSummary};
use serde_json::json;
use std::collections::HashMap;
use tempfile::TempDir;

struct Fixture {
    _directory: TempDir,
    path: PathBuf,
    index: NoteIndex,
}

/// An index whose vault notes read their text from `files`, by relative path.
fn service(keep_hackmd_notes: bool, files: &[(&str, &str)]) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cache").join("notes.sqlite");
    let files: HashMap<String, String> = files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let read_notes: Arc<ReadNotes> = Arc::new(move |_: &Snapshot, notes: &[NoteSummary]| {
        Ok(notes
            .iter()
            .map(|note| IndexedNote {
                note: note.clone(),
                content: files.get(&note.relative_path).cloned().unwrap_or_default(),
                content_hash: note.revision.content_hash.clone(),
            })
            .collect())
    });
    let options =
        NoteIndexOptions { path: path.clone(), read_notes, keep_hackmd_notes, log: Arc::new(|_: &str| {}) };
    Fixture { _directory: directory, path, index: NoteIndex::new(options) }
}

fn vault_note(relative_path: &str) -> NoteSummary {
    summary(relative_path, relative_path, "h")
}

fn local(vault_id: &str) -> Scope {
    Scope::Local { vault_id: vault_id.into() }
}

fn personal() -> Scope {
    Scope::Hackmd { team_path: None }
}

fn team(path: &str) -> Scope {
    Scope::Hackmd { team_path: Some(path.into()) }
}

// note-index-service.test.ts: "writes nothing until the cache is first used"
#[test]
fn nothing_is_written_until_first_use() {
    let Fixture { path, index, .. } = &service(true, &[]);
    index.set_keep_hackmd_notes(true);
    assert!(!path.exists());
    assert_eq!(index.search("text", &personal(), None), SearchResult::default());
    assert!(path.exists());
}

// note-index-service.test.ts: "stops keeping and searching HackMD notes when turned off"
#[test]
fn hackmd_notes_are_not_kept_or_searched_when_turned_off() {
    let Fixture { index, .. } = &service(true, &[]);
    let fallback = index.hackmd_fallback();
    fallback.write("note:n1", &json!({ "id": "n1", "title": "Kept", "content": "kept text", "etag": null }));
    assert_eq!(index.status().hackmd_notes, 1);
    index.set_keep_hackmd_notes(false);
    assert_eq!(index.status().hackmd_notes, 0);
    fallback.write(
        "note:n2",
        &json!({ "id": "n2", "title": "Skipped", "content": "skipped text", "etag": null }),
    );
    assert_eq!(index.status().hackmd_notes, 0);
    assert_eq!(index.search("text", &personal(), None).indexed_count, 0);
}

// note-index-service.test.ts: "returns one kept note by workspace and counts the notes of each workspace"
#[test]
fn kept_notes_are_found_by_workspace_and_counted() {
    let Fixture { index, .. } = &service(true, &[("a.md", "vault text"), ("b.md", "more")]);
    block_on(index.index_vault(snapshot("vault-1", vec![vault_note("a.md"), vault_note("b.md")])));
    let fallback = index.hackmd_fallback();
    fallback.write("note:n1", &json!({ "id": "n1", "title": "Mine", "content": "mine text", "etag": null }));
    fallback.write(
        "team:atlas:note:n2",
        &json!({ "id": "n2", "title": "Team", "content": "team text", "etag": null }),
    );

    let a = index.note(&local("vault-1"), "a.md").unwrap();
    assert_eq!((a.title.as_str(), a.content.as_str()), ("a.md", "vault text"));
    assert_eq!(index.note(&local("vault-2"), "a.md"), None);
    let mine = index.note(&personal(), "n1").unwrap();
    assert_eq!((mine.title.as_str(), mine.content.as_str()), ("Mine", "mine text"));
    assert_eq!(index.note(&personal(), "n2"), None);
    assert_eq!(index.note(&team("atlas"), "n2").unwrap().title, "Team");
    assert_eq!(
        index.indexed_workspaces(),
        IndexedWorkspaces {
            local: vec![IndexedVault { vault_id: "vault-1".into(), note_count: 2 }],
            hackmd: vec![
                IndexedHackmdWorkspace { team_path: Some("atlas".into()), note_count: 1 },
                IndexedHackmdWorkspace { team_path: None, note_count: 1 },
            ],
        }
    );

    index.set_keep_hackmd_notes(false);
    assert_eq!(index.note(&personal(), "n1"), None);
    assert!(index.indexed_workspaces().hackmd.is_empty());
}

// note-index-service.test.ts: "resolves vault links by path and lists the notes linking back"
#[test]
fn vault_links_resolve_by_path_and_backlinks_are_listed() {
    let Fixture { index, .. } =
        &service(true, &[("notes/a.md", "See [B](./b.md)."), ("notes/b.md", "B body")]);
    block_on(
        index.index_vault(snapshot("vault-1", vec![vault_note("notes/a.md"), vault_note("notes/b.md")])),
    );
    let from = LinkSource::Local { vault_id: "vault-1".into(), note_id: "notes/a.md".into() };

    assert_eq!(
        index.resolve_link("./b.md", LinkKind::Url, &from),
        Some(LinkTarget::Local {
            vault_id: "vault-1".into(),
            note_id: "notes/b.md".into(),
            title: "notes/b.md".into(),
            snippet: Some("B body".into()),
        })
    );
    assert_eq!(index.resolve_link("../../outside.md", LinkKind::Url, &from), None);
    let target = BacklinkTarget::Local { vault_id: "vault-1".into(), note_id: "notes/b.md".into() };
    assert_eq!(
        index.backlinks(&target),
        Backlinks {
            notes: vec![LinkTarget::Local {
                vault_id: "vault-1".into(),
                note_id: "notes/a.md".into(),
                title: "notes/a.md".into(),
                snippet: None,
            }],
            hackmd_indexed: 0,
        }
    );
}

// note-index-service.test.ts: "forgets one folder's notes and keeps the others"
#[test]
fn forgetting_one_folder_keeps_the_others() {
    let Fixture { index, .. } = &service(true, &[("a.md", "apple"), ("b.md", "banana")]);
    block_on(async {
        // Queued at once: they still run in order.
        let first = index.index_vault(snapshot("vault-a", vec![vault_note("a.md")]));
        let second = index.index_vault(snapshot("vault-b", vec![vault_note("b.md")]));
        let forget = index.forget_vault("vault-b");
        first.await;
        second.await;
        forget.await;
    });
    assert!(index.search("banana", &local("vault-b"), Some(10)).matches.is_empty());
    assert_eq!(index.search("apple", &local("vault-a"), Some(10)).matches.len(), 1);
}

// note-index-service.test.ts: "resolves HackMD embeds from local data only, and only while HackMD notes are kept"
#[test]
fn hackmd_embeds_resolve_from_local_data_only_while_kept() {
    let Fixture { index, .. } = &service(true, &[]);
    let fallback = index.hackmd_fallback();
    fallback.write(
        "notes",
        &json!([{ "id": "n2", "shortId": "plan2", "permalink": "plan", "userPath": "me", "teamPath": null, "title": "Plan" }]),
    );
    fallback.write(
        "note:n1",
        &json!({ "id": "n1", "shortId": "s1", "title": "Embedding", "content": "{%hackmd @me/plan %}", "etag": null }),
    );
    let from = LinkSource::Hackmd { team_path: None, note_id: "n1".into() };

    assert_eq!(
        index.resolve_link("@me/plan", LinkKind::Embed, &from),
        Some(LinkTarget::Hackmd {
            note_id: "n2".into(),
            team_path: None,
            title: "Plan".into(),
            short_id: "plan2".into(),
            snippet: None,
        })
    );
    let target = BacklinkTarget::Hackmd {
        id: "n2".into(),
        short_id: "plan2".into(),
        permalink: Some("plan".into()),
        user_path: Some("me".into()),
        team_path: None,
    };
    assert_eq!(
        index.backlinks(&target),
        Backlinks {
            notes: vec![LinkTarget::Hackmd {
                note_id: "n1".into(),
                team_path: None,
                title: "Embedding".into(),
                short_id: "s1".into(),
                snippet: None,
            }],
            hackmd_indexed: 1,
        }
    );

    index.set_keep_hackmd_notes(false);
    assert_eq!(index.resolve_link("https://hackmd.io/@me/plan", LinkKind::Url, &from), None);
}

#[test]
fn a_damaged_store_file_is_replaced() {
    let Fixture { path, index, .. } = &service(true, &[]);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"not a database").unwrap();
    block_on(index.index_vault(snapshot("vault-1", vec![vault_note("a.md")])));
    assert_eq!(index.status().local_notes, 1);
}

#[test]
fn notes_kept_by_an_earlier_session_are_hidden_while_keeping_is_off() {
    let Fixture { _directory, path, index } = service(true, &[]);
    index.hackmd_fallback().write("note:n1", &json!({ "id": "n1", "title": "Kept", "content": "kept text" }));
    drop(index);

    let options = NoteIndexOptions {
        path,
        read_notes: Arc::new(|_: &Snapshot, _: &[NoteSummary]| Ok(Vec::new())),
        keep_hackmd_notes: false,
        log: Arc::new(|_: &str| {}),
    };
    let index = NoteIndex::new(options);
    assert_eq!(index.status().hackmd_notes, 1);
    assert_eq!(index.search("kept", &personal(), None), SearchResult::default());
    assert_eq!(index.note(&personal(), "n1"), None);
    assert_eq!(index.find_passages("kept text", &personal()), Passages::default());
    assert_eq!(index.hackmd_fallback().read("note:n1"), None);
}
