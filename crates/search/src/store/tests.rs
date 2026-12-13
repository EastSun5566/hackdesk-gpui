//! Ported from HackDesk's `note-store.test.ts` and `note-passages.test.ts`.

use super::*;
use crate::passages::question_terms;
use serde_json::json;
use std::sync::Mutex;

fn quiet() -> Log {
    Arc::new(|_: &str| {})
}

fn memory() -> NoteStore {
    NoteStore::open_in_memory(&quiet()).unwrap()
}

fn note(note_id: &str, content: &str) -> StoredNote {
    StoredNote {
        source: NoteSource::Local,
        workspace: "vault-1".into(),
        note_id: note_id.into(),
        title: note_id.into(),
        content: content.into(),
        revision: Some("r1".into()),
        meta: None,
    }
}

fn hackmd(mut note: StoredNote, workspace: &str) -> StoredNote {
    note.source = NoteSource::Hackmd;
    note.workspace = workspace.into();
    note
}

fn titled(mut note: StoredNote, title: &str) -> StoredNote {
    note.title = title.into();
    note
}

fn in_workspace(mut note: StoredNote, workspace: &str) -> StoredNote {
    note.workspace = workspace.into();
    note
}

fn search(store: &NoteStore, query: &str) -> SearchResult {
    store.search(query, NoteSource::Local, "vault-1", None).unwrap()
}

fn ids(result: &SearchResult) -> Vec<&str> {
    result.matches.iter().map(|m| m.note_id.as_str()).collect()
}

fn marked(text: &str) -> String {
    format!("{MATCH_START}{text}{MATCH_END}")
}

// note-store.test.ts: "finds Chinese and English text with a marked snippet, quoting what the user typed"
#[test]
fn chinese_and_english_text_is_found_with_a_marked_snippet() {
    let mut store = memory();
    store
        .put_notes(&[
            note("meeting", "今天討論 HackDesk 的離線閱讀與全文搜尋。Offline search ships next."),
            note("other", r#"Nothing to see here "quoted" AND OR NOT"#),
        ])
        .unwrap();
    let chinese = search(&store, "離線閱讀");
    assert_eq!(ids(&chinese), ["meeting"]);
    assert!(chinese.matches[0].snippet.contains(&marked("離線閱讀")));
    assert_eq!(search(&store, "OFFLINE search").matches.len(), 1);
    assert_eq!(ids(&search(&store, r#""quoted" AND"#)), ["other"]);
    assert_eq!(search(&store, "missing words"), SearchResult { matches: Vec::new(), indexed_count: 2 });
}

// note-store.test.ts: "marks the text around a match found only in the title"
#[test]
fn a_title_only_match_shows_the_start_of_the_text() {
    let mut store = memory();
    store.put_notes(&[note("Roadmap 2027", "Plans for the roadmap ahead.")]).unwrap();
    store.put_notes(&[titled(note("Untitled", "Nothing here."), "Quarterly roadmap")]).unwrap();
    let result = search(&store, "roadmap");
    let snippet = |id: &str| result.matches.iter().find(|m| m.note_id == id).unwrap().snippet.clone();
    assert!(snippet("Roadmap 2027").contains(&marked("roadmap")));
    // No marker to show when only the title matched, and no stray text either.
    assert_eq!(snippet("Untitled"), "Nothing here.");
}

#[test]
fn a_title_only_match_on_a_long_note_shows_its_opening() {
    let mut store = memory();
    let content: String = (0..40).map(|i| format!("word{i} ")).collect();
    store.put_notes(&[titled(note("long", &content), "Roadmap")]).unwrap();
    let result = search(&store, "roadmap");
    let opening: String = content.trim().chars().take(80).collect();
    assert_eq!(result.matches[0].snippet, opening);
}

// note-store.test.ts: "counts the cache size in bytes, including Chinese text"
#[test]
fn the_cache_size_counts_bytes() {
    let mut store = memory();
    store.put_note(&hackmd(note("n1", "中文"), "personal")).unwrap();
    store.put_response("notes", &json!("中")).unwrap();
    // Two 3-byte characters, plus `"中"` as JSON: 1 + 3 + 1 bytes.
    assert_eq!(store.status().unwrap().hackmd_bytes, 6 + 5);
}

// note-store.test.ts: "falls back to scanning for one- and two-character queries"
#[test]
fn short_queries_scan_the_notes() {
    let mut store = memory();
    store.put_notes(&[note("a", "這是搜尋測試"), note("b", "plain 100% text_x")]).unwrap();
    let short = search(&store, "搜");
    assert_eq!(ids(&short), ["a"]);
    assert_eq!(short.matches[0].snippet, format!("這是{}尋測試", marked("搜")));
    // LIKE wildcards in the query are literal.
    assert_eq!(ids(&search(&store, "%")), ["b"]);
    assert_eq!(ids(&search(&store, "_x")), ["b"]);
}

// note-store.test.ts: "keeps workspaces apart, updates in place, and drops notes that left a workspace"
#[test]
fn workspaces_stay_apart_and_notes_update_in_place() {
    let mut store = memory();
    store
        .put_notes(&[
            note("a", "alpha text"),
            note("b", "beta text"),
            in_workspace(note("c", "alpha text"), "vault-2"),
        ])
        .unwrap();
    store.put_note(&StoredNote { revision: Some("r2".into()), ..note("a", "gamma text") }).unwrap();
    assert!(search(&store, "alpha").matches.is_empty());
    assert_eq!(ids(&search(&store, "gamma")), ["a"]);
    let revisions = store.revisions(NoteSource::Local, "vault-1").unwrap();
    assert_eq!(revisions, HashMap::from([("a".into(), Some("r2".into())), ("b".into(), Some("r1".into()))]));
    store.retain_notes(NoteSource::Local, "vault-1", ["a"]).unwrap();
    assert_eq!(store.note(NoteSource::Local, "vault-1", "b").unwrap(), None);
    assert!(store.note(NoteSource::Local, "vault-2", "c").unwrap().is_some());
    store.clear_workspace(NoteSource::Local, "vault-2").unwrap();
    assert_eq!(store.status().unwrap().local_notes, 1);
}

// note-store.test.ts: "keeps only the most recently opened HackMD notes and clears HackMD on request"
#[test]
fn only_the_newest_hackmd_notes_stay_and_hackmd_can_be_cleared() {
    let mut store = memory();
    for index in 0..=MAX_CACHED_HACKMD_NOTES {
        store.put_note(&hackmd(note(&format!("n{index}"), &format!("note {index}")), "personal")).unwrap();
    }
    store.put_note(&note("local", "stays")).unwrap();
    store.put_response("notes", &json!([{ "id": "n1" }])).unwrap();
    store.set_meta("account_id", "user-1").unwrap();
    assert_eq!(store.status().unwrap().hackmd_notes, MAX_CACHED_HACKMD_NOTES);
    store.clear_hackmd().unwrap();
    let status = store.status().unwrap();
    assert_eq!((status.hackmd_notes, status.local_notes), (0, 1));
    assert_eq!(store.response("notes").unwrap(), None);
    assert_eq!(store.meta("account_id").unwrap(), None);
}

// note-store.test.ts: "keeps each note's links current and answers backlinks across vaults and HackMD"
#[test]
fn links_stay_current_and_backlinks_cross_vaults_and_hackmd() {
    let mut store = memory();
    let vault_note = |id: &str, path: &str, content: &str| StoredNote {
        meta: Some(json!({ "relativePath": path })),
        ..note(id, content)
    };
    store
        .put_notes(&[
            vault_note("a", "notes/a.md", "See [B](./b.md) and https://hackmd.io/@me/plan"),
            vault_note("b", "notes/b.md", "Nothing linked."),
        ])
        .unwrap();
    store
        .put_note(&titled(hackmd(note("h1", "{%hackmd @me/plan %}"), "personal"), "Embedding note"))
        .unwrap();

    let linking = |store: &NoteStore, key: &str| -> Vec<String> {
        store.backlinks(&[key.to_owned()], 100).unwrap().into_iter().map(|n| n.title).collect()
    };
    assert_eq!(linking(&store, "local:notes/b.md"), ["a"]);
    let mut titles = linking(&store, "hackmd:named:me/plan");
    titles.sort();
    assert_eq!(titles, ["Embedding note", "a"]);

    store.put_note(&vault_note("a", "notes/a.md", "No links any more.")).unwrap();
    assert!(linking(&store, "local:notes/b.md").is_empty());
    store.delete_note(NoteSource::Hackmd, "personal", "h1").unwrap();
    assert!(linking(&store, "hackmd:named:me/plan").is_empty());
    let found = store.find_local_note_by_path("vault-1", "notes/b.md").unwrap().unwrap();
    assert_eq!((found.note_id.as_str(), found.title.as_str()), ("b", "b"));
    assert_eq!(store.find_local_note_by_path("vault-1", "notes/missing.md").unwrap(), None);
}

// note-store.test.ts: "finds HackMD notes from opened copies and from the cached workspace lists"
#[test]
fn hackmd_notes_are_found_from_opened_copies_and_cached_lists() {
    let mut store = memory();
    let summary = json!({
        "id": "long-1", "shortId": "abc", "permalink": "roadmap", "userPath": null, "teamPath": "team-a", "title": "Roadmap"
    });
    store.put_response("team:team-a:notes", &json!([summary])).unwrap();
    let find = |store: &NoteStore, note: HackmdNoteRef| store.find_hackmd_note(&note).unwrap();
    assert_eq!(
        find(&store, HackmdNoteRef::Short { id: "abc".into() }),
        Some(ResolvedHackmdNote {
            note_id: "long-1".into(),
            team_path: Some("team-a".into()),
            title: "Roadmap".into(),
            short_id: "abc".into(),
            snippet: None,
        })
    );
    let named = HackmdNoteRef::Named { owner: "TEAM-A".into(), slug: "roadmap".into() };
    assert_eq!(find(&store, named).unwrap().note_id, "long-1");
    assert_eq!(find(&store, HackmdNoteRef::Short { id: "missing".into() }), None);

    store
        .put_note(&StoredNote {
            meta: Some(summary),
            ..hackmd(note("long-1", "Roadmap body text"), "team-a")
        })
        .unwrap();
    let opened = find(&store, HackmdNoteRef::Short { id: "long-1".into() }).unwrap();
    assert_eq!(opened.snippet.as_deref(), Some("Roadmap body text"));
}

// note-store.test.ts: "is private to this account and rebuilds when its schema is outdated"
#[test]
fn the_store_is_private_and_rebuilds_when_outdated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cache").join("notes.sqlite");
    let mut first = NoteStore::open(&path, &quiet()).unwrap();
    first.put_note(&note("a", "kept text")).unwrap();
    drop(first);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&directory.path().join("cache")), 0o700);
        assert_eq!(mode(&path), 0o600);
    }

    let raw = Connection::open(&path).unwrap();
    raw.execute("update meta set value = '0' where key = 'schema_version'", []).unwrap();
    drop(raw);
    let messages = Arc::new(Mutex::new(Vec::<String>::new()));
    let log: Log = {
        let messages = messages.clone();
        Arc::new(move |message: &str| messages.lock().unwrap().push(message.to_owned()))
    };
    let second = NoteStore::open(&path, &log).unwrap();
    assert_eq!(second.status().unwrap().local_notes, 0);
    assert!(messages.lock().unwrap()[0].contains("Rebuilding the note cache"));
}

fn passages(store: &NoteStore, question: &str) -> StoredPassages {
    store.find_passages(question, NoteSource::Local, "vault-1").unwrap()
}

fn passage_ids(result: &StoredPassages) -> Vec<&str> {
    result.passages.iter().map(|p| p.note_id.as_str()).collect()
}

// note-passages.test.ts: "cuts Chinese into three-character pieces and keeps meaningful English words"
#[test]
fn questions_become_three_character_pieces_and_meaningful_words() {
    assert_eq!(question_terms("離線閱讀的結論？"), ["離線閱", "線閱讀", "閱讀的", "讀的結", "的結論"]);
    assert_eq!(
        question_terms("What did we decide about the Offline cache in Q3?"),
        ["decide", "offline", "cache"]
    );
    assert!(question_terms("會議 ok").is_empty());
}

// note-passages.test.ts: "ranks the note that answers a Chinese question first"
#[test]
fn the_note_answering_a_chinese_question_comes_first() {
    let mut store = memory();
    store
        .put_notes(&[
            titled(
                note("meeting", "# 週會\n\n議程略過。\n\n結論：離線閱讀先只支援開過的筆記，全文搜尋下一版。"),
                "產品週會",
            ),
            note("recipe", "# 晚餐\n\n今天煮咖哩。"),
            note("mention", "之後再討論閱讀體驗。"),
        ])
        .unwrap();
    let result = passages(&store, "上次討論離線閱讀的結論是什麼？");
    assert_eq!(result.indexed_count, 3);
    assert_eq!(
        (result.passages[0].note_id.as_str(), result.passages[0].title.as_str()),
        ("meeting", "產品週會")
    );
    assert!(result.passages[0].text.contains("結論：離線閱讀先只支援開過的筆記"));
    assert!(!passage_ids(&result).contains(&"recipe"));
}

// note-passages.test.ts: "weighs titles above body text, and opens a note found by its title alone"
#[test]
fn titles_weigh_more_and_a_title_match_shows_the_opening() {
    let mut store = memory();
    store
        .put_notes(&[
            note("body", "Some text that mentions the roadmap once."),
            titled(note("titled", "First line of the plan.\n\nSecond paragraph."), "Roadmap"),
        ])
        .unwrap();
    let result = passages(&store, "roadmap");
    assert_eq!(passage_ids(&result), ["titled", "body"]);
    assert_eq!(result.passages[0].text, "First line of the plan.");
}

// note-passages.test.ts: "keeps the two most relevant paragraphs in reading order, without front matter, within limits"
#[test]
fn the_two_best_paragraphs_are_kept_in_order_within_limits() {
    let mut store = memory();
    let filler: Vec<String> = (0..30).map(|i| format!("Filler paragraph {i}.")).collect();
    let long = format!(
        "---\ntitle: Long\n---\nCache design starts here.\n\n{}\n\nThe cache keeps opened notes offline.\n\n{} cache",
        filler.join("\n\n"),
        "x".repeat(5_000)
    );
    let mut notes = vec![note("long", &long)];
    notes
        .extend((0..12).map(|i| note(&format!("many-{i}"), &format!("cache offline {}", "y".repeat(3_000)))));
    store.put_notes(&notes).unwrap();
    let result = passages(&store, "offline cache");
    let long = result.passages.iter().find(|p| p.note_id == "long").unwrap();
    assert_eq!(long.text, "Cache design starts here.\n\n…\n\nThe cache keeps opened notes offline.");
    assert!(result.passages.len() <= 8);
    assert!(result.passages.iter().all(|p| p.text.chars().count() <= 2_000));
    assert!(result.passages.iter().map(|p| p.text.chars().count()).sum::<usize>() <= 16_000);
}

// note-passages.test.ts: "skips a note with no text and keeps the notes ranked below it"
#[test]
fn a_note_without_text_is_skipped() {
    let mut store = memory();
    store
        .put_notes(&[
            titled(note("empty", "---\ntags: roadmap\n---\n"), "Roadmap"),
            note("body", "The roadmap starts with offline reading."),
        ])
        .unwrap();
    assert_eq!(passage_ids(&passages(&store, "roadmap")), ["body"]);
}

// note-passages.test.ts: "searches one workspace, and finds nothing without searchable words"
#[test]
fn passages_come_from_one_workspace_and_need_searchable_words() {
    let mut store = memory();
    store
        .put_notes(&[
            note("here", "release checklist"),
            in_workspace(note("there", "release checklist"), "vault-2"),
        ])
        .unwrap();
    assert_eq!(passage_ids(&passages(&store, "release checklist")), ["here"]);
    assert_eq!(passages(&store, "is it ok?"), StoredPassages { passages: Vec::new(), indexed_count: 1 });
}
