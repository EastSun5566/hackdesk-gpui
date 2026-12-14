//! Note actions from the keyboard and the command palette: new, rename, move, move to the trash.

mod common;

use common::{open_workbench, press, redraw};
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_gpui::workbench::Workbench;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const PALETTE: &str = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };
const NEW_NOTE: &str = if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-n" };

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("alpha.md"), "alpha").unwrap();
    fs::create_dir(dir.path().join("Projects")).unwrap();
    fs::write(dir.path().join("Projects/Ideas.md"), "ideas").unwrap();
    dir
}

fn open(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, title: &str) {
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let id = w.snapshot().unwrap().notes.iter().find(|n| n.title == title).unwrap().id.clone();
                w.open_note(&id, window, cx);
            })
            .unwrap()
    });
    redraw(cx, window);
}

fn tab_titles(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| window.read(app).unwrap().tabs.iter().map(|t| t.title.clone()).collect())
}

fn note_paths(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| {
        let mut paths: Vec<_> = window
            .read(app)
            .unwrap()
            .snapshot()
            .unwrap()
            .notes
            .iter()
            .map(|n| n.relative_path.clone())
            .collect();
        paths.sort();
        paths
    })
}

fn status(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Option<String> {
    cx.update(|app| window.read(app).unwrap().status().map(str::to_owned))
}

fn active_text(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> String {
    cx.update(|app| {
        let w = window.read(app).unwrap();
        w.tabs[w.active.unwrap()].editor.read(app).doc.text.clone()
    })
}

#[test]
fn a_new_note_goes_in_the_open_note_s_folder_and_takes_the_keyboard() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    press(&mut cx, window, NEW_NOTE);
    assert_eq!(tab_titles(&mut cx, window), ["Untitled"]);
    press(&mut cx, window, "h i");
    assert_eq!(active_text(&mut cx, window), "hi");

    open(&mut cx, window, "Ideas");
    press(&mut cx, window, NEW_NOTE);
    assert_eq!(
        note_paths(&mut cx, window),
        ["Projects/Ideas.md", "Projects/Untitled.md", "Untitled.md", "alpha.md"]
    );
    // The new note's folder opens in the sidebar.
    let labels =
        cx.update(|app| window.read(app).unwrap().rows().into_iter().map(|r| r.label).collect::<Vec<_>>());
    assert_eq!(labels, ["Projects", "Ideas", "Untitled", "alpha", "Untitled"]);
}

#[test]
fn rename_saves_first_then_renames_the_file() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    open(&mut cx, window, "alpha");
    press(&mut cx, window, "x");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "r e n a m e enter");
    let text = cx.update(|app| {
        let dialog = window.read(app).unwrap().dialog().expect("the rename dialog is open").clone();
        dialog.read(app).text(app)
    });
    assert_eq!(text, "alpha");
    press(&mut cx, window, "backspace backspace backspace backspace backspace b e t a enter");

    assert!(cx.update(|app| window.read(app).unwrap().dialog().is_none()));
    assert_eq!(tab_titles(&mut cx, window), ["beta"]);
    assert!(!dir.path().join("alpha.md").exists());
    assert!(fs::read_to_string(dir.path().join("beta.md")).unwrap().contains('x'), "saved before renaming");
    // The note keeps the keyboard.
    press(&mut cx, window, "y");
    assert!(active_text(&mut cx, window).contains('y'));
}

#[test]
fn escape_cancels_a_rename_and_a_note_changed_on_disk_is_not_renamed() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    open(&mut cx, window, "alpha");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "r e n a m e enter z escape");
    assert_eq!(tab_titles(&mut cx, window), ["alpha"]);
    assert!(dir.path().join("alpha.md").exists());

    press(&mut cx, window, "x");
    fs::write(dir.path().join("alpha.md"), "changed elsewhere").unwrap();
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let id = w.tabs[0].note_id.clone();
                w.rename_note(&id, "beta", window, cx);
            })
            .unwrap()
    });
    assert!(dir.path().join("alpha.md").exists());
    assert!(!dir.path().join("beta.md").exists());
    assert!(
        status(&mut cx, window).is_some_and(|s| s.starts_with("Not saved")),
        "{:?}",
        status(&mut cx, window)
    );
}

#[test]
fn move_note_to_folder_picks_a_folder_or_the_root() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    open(&mut cx, window, "alpha");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "m o v e enter p r o j enter");
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md", "Projects/alpha.md"]);
    let path = cx.update(|app| window.read(app).unwrap().tabs[0].relative_path.clone());
    assert_eq!(path, "Projects/alpha.md");

    // With nothing typed, Root comes first.
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "m o v e enter enter");
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md", "alpha.md"]);
}

#[test]
fn delete_asks_then_moves_the_file_to_the_trash_and_closes_its_tab() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    let trashed: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let seen = trashed.clone();
    cx.update(|app| {
        window
            .update(app, |w, _, _| {
                w.set_trash(move |path| {
                    seen.lock().unwrap().push(path.to_path_buf());
                    fs::remove_file(path)
                })
            })
            .unwrap()
    });
    open(&mut cx, window, "alpha");
    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "d e l e t e enter escape");
    assert!(dir.path().join("alpha.md").exists(), "Escape keeps the note");

    press(&mut cx, window, PALETTE);
    press(&mut cx, window, "d e l e t e enter enter");
    assert_eq!(trashed.lock().unwrap().len(), 1);
    assert!(trashed.lock().unwrap()[0].ends_with("alpha.md"));
    assert!(tab_titles(&mut cx, window).is_empty());
    assert_eq!(note_paths(&mut cx, window), ["Projects/Ideas.md"]);
}
