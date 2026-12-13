//! The workbench over a Local Vault folder: the sidebar tree, tabs, and saving.

mod common;

use common::{open_workbench, press, redraw};
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_gpui::workbench::{RowKind, Workbench};
use std::fs;

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    // Written newest last, so the folder's most-recent-first order differs from name order.
    fs::write(dir.path().join("alpha.md"), "alpha").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(dir.path().join("Plan.md"), "# Plan\n").unwrap();
    fs::create_dir(dir.path().join("Projects")).unwrap();
    fs::write(dir.path().join("Projects/Ideas.md"), "ideas").unwrap();
    dir
}

fn labels(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| {
        window
            .read(app)
            .unwrap()
            .rows()
            .into_iter()
            .map(|r| format!("{}{}", "  ".repeat(r.depth), r.label))
            .collect()
    })
}

fn note_id(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, title: &str) -> String {
    cx.update(|app| {
        let snapshot = window.read(app).unwrap().snapshot().unwrap();
        snapshot.notes.iter().find(|n| n.title == title).unwrap().id.clone()
    })
}

fn open(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>, title: &str) {
    let id = note_id(cx, window, title);
    cx.update(|app| window.update(app, |w, window, cx| w.open_note(&id, window, cx)).unwrap());
    redraw(cx, window);
}

#[test]
fn the_sidebar_lists_folders_first_then_notes_by_name() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    assert_eq!(labels(&mut cx, window), ["Projects", "alpha", "Plan"]);
    cx.update(|app| window.update(app, |w, _, cx| w.toggle_folder("Projects", cx)).unwrap());
    assert_eq!(labels(&mut cx, window), ["Projects", "  Ideas", "alpha", "Plan"]);
    let open = cx.update(|app| window.read(app).unwrap().rows()[0].kind.clone());
    assert_eq!(open, RowKind::Folder { path: "Projects".into(), open: true });
}

#[test]
fn a_note_opens_once_in_a_tab_and_tabs_cycle_and_close() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    open(&mut cx, window, "Plan");
    open(&mut cx, window, "alpha");
    open(&mut cx, window, "Plan");
    let tabs = |cx: &mut HeadlessAppContext| {
        cx.update(|app| {
            let w = window.read(app).unwrap();
            (w.tabs.iter().map(|t| t.title.clone()).collect::<Vec<_>>(), w.active)
        })
    };
    assert_eq!(tabs(&mut cx), (vec!["Plan".into(), "alpha".into()], Some(0)));
    press(&mut cx, window, "ctrl-tab");
    assert_eq!(tabs(&mut cx).1, Some(1));
    press(&mut cx, window, "ctrl-w");
    assert_eq!(tabs(&mut cx), (vec!["Plan".into()], Some(0)));
}

#[test]
fn typing_then_saving_writes_the_note() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    open(&mut cx, window, "alpha");
    press(&mut cx, window, "end ! ctrl-s");
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "alpha!");
    // Saved again later, over the revision the first save left.
    press(&mut cx, window, "? ctrl-s");
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "alpha!?");
}

#[test]
fn a_note_changed_on_disk_is_not_overwritten() {
    let dir = vault();
    let (mut cx, window) = open_workbench(dir.path());
    open(&mut cx, window, "alpha");
    fs::write(dir.path().join("alpha.md"), "changed elsewhere").unwrap();
    press(&mut cx, window, "end ! ctrl-s ctrl-w");
    assert_eq!(fs::read_to_string(dir.path().join("alpha.md")).unwrap(), "changed elsewhere");
    // The tab stays open with its edit, rather than losing it.
    let open_tabs = cx.update(|app| window.read(app).unwrap().tabs.len());
    assert_eq!(open_tabs, 1);
}
