//! The Note Finder: notes found by title, folder and text, from the sidebar.

mod common;

use common::{open_workbench, press, redraw};
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_gpui::workbench::Workbench;
use std::fs;
use std::time::{Duration, Instant};

const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Budget.md"), "# Budget\n\nNumbers for the year.\n").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(dir.path().join("Trip.md"), "# Trip\n\nRemember the budget for hotels.\n").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(dir.path().join("Ideas.md"), "# Ideas\n\nNothing yet.\n").unwrap();
    dir
}

/// Waits for the note index to catch up with the folder.
fn wait_for_index(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    let start = Instant::now();
    loop {
        redraw(cx, window);
        if !cx.update(|app| window.read(app).unwrap().is_indexing()) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the index did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Each result as "title: snippet text".
fn results(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| {
        window
            .read(app)
            .unwrap()
            .finder_results
            .iter()
            .map(|r| {
                let snippet = r.snippet.as_deref().map(|s| hackdesk_gpui::finder::split_snippet(s).0);
                format!("{}: {}", r.title, snippet.unwrap_or_default())
            })
            .collect()
    })
}

fn tab_titles(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| window.read(app).unwrap().tabs.iter().map(|t| t.title.clone()).collect())
}

#[test]
fn slash_from_the_sidebar_finds_notes_by_title_and_text() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    wait_for_index(&mut cx, window);
    press(&mut cx, window, "/ b u d g e t");
    let found = results(&mut cx, window);
    // Newest first: Trip matches by its text, Budget by its title (and text).
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("Trip: ") && found[0].contains("the budget for"), "{found:?}");
    assert!(found[1].starts_with("Budget: "), "{found:?}");

    press(&mut cx, window, "down enter");
    assert_eq!(tab_titles(&mut cx, window), ["Budget"]);
}

#[test]
fn escape_clears_the_finder_and_slash_still_types_in_a_note() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    wait_for_index(&mut cx, window);
    press(&mut cx, window, "/ i d e");
    assert_eq!(results(&mut cx, window).len(), 1);
    press(&mut cx, window, "enter");
    assert_eq!(tab_titles(&mut cx, window), ["Ideas"]);

    // The note has the keyboard now; the query is still there until Escape in the finder.
    press(&mut cx, window, "/");
    let text = cx.update(|app| window.read(app).unwrap().tabs[0].editor.read(app).doc.text.clone());
    assert!(text.contains('/'), "{text:?}");
    let query = cx.update(|app| window.read(app).unwrap().finder().read(app).text().to_owned());
    assert_eq!(query, "ide");

    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let field = w.finder().clone();
                window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx), cx);
            })
            .unwrap()
    });
    press(&mut cx, window, "escape");
    let query = cx.update(|app| window.read(app).unwrap().finder().read(app).text().to_owned());
    assert_eq!(query, "");
    assert!(results(&mut cx, window).is_empty());
    // Back in the note.
    press(&mut cx, window, "q");
    let text = cx.update(|app| window.read(app).unwrap().tabs[0].editor.read(app).doc.text.clone());
    assert!(text.contains('q'), "{text:?}");
}

#[test]
fn a_saved_note_is_found_by_its_new_text() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    wait_for_index(&mut cx, window);
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let id = w.snapshot().unwrap().notes.iter().find(|n| n.title == "Ideas").unwrap().id.clone();
                w.open_note(&id, window, cx);
            })
            .unwrap()
    });
    press(&mut cx, window, "z e b r a");
    press(&mut cx, window, SAVE);
    wait_for_index(&mut cx, window);

    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let field = w.finder().clone();
                window.focus(&gpui::Focusable::focus_handle(field.read(cx), cx), cx);
            })
            .unwrap()
    });
    press(&mut cx, window, "z e b");
    let found = results(&mut cx, window);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("Ideas: ") && found[0].contains("zebra"), "{found:?}");
}
