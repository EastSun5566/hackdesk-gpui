//! Renders `fixtures/sample.md` without a screen and writes PNGs to `.local/shots/`, one per
//! cursor position, so a person (or an agent) can look at the result.
//!
//! Run with `cargo test --test screenshot -- --nocapture`. On Linux it needs a Vulkan driver
//! (Mesa's lavapipe works without a GPU); on macOS it uses Metal.

mod common;

use hackdesk_rs::settings::ThemeMode;
use hackdesk_rs::theme;
use std::path::PathBuf;

/// Render the sample with the cursor at the start of `cursor_at` and save it as `name`.png.
fn shoot(name: &str, cursor_at: &str) {
    shoot_after_keys(name, cursor_at, "");
}

/// Like `shoot`, after pressing `keys` (see `common::press`).
fn shoot_after_keys(name: &str, cursor_at: &str, keys: &'static str) {
    shoot_part(name, "", cursor_at, keys);
}

/// Like `shoot_after_keys`, with the sample from the first `start_at` on, for a part that would
/// be out of view.
fn shoot_part(name: &str, start_at: &str, cursor_at: &str, keys: &'static str) {
    shoot_in(ThemeMode::Light, name, start_at, cursor_at, keys);
}

fn shoot_in(mode: ThemeMode, name: &str, start_at: &str, cursor_at: &str, keys: &'static str) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(root.join("fixtures/sample.md")).unwrap();
    let text = &text[text.find(start_at).expect("start text is in the sample")..];
    let cursor = text.find(cursor_at).expect("cursor text is in the sample");
    let (mut cx, window) = common::open(text, cursor);
    if !keys.is_empty() {
        common::press(&mut cx, window, keys);
    }
    cx.update(|app| theme::apply(mode, app));
    common::redraw(&mut cx, window);

    let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
    save(&image, name);
}

/// Writes a shot to `.local/shots/<name>.png`, making the folder if needed.
fn save(image: &image::RgbaImage, name: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".local/shots");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.png"));
    image.save(&path).unwrap();
    println!("wrote {}", path.display());
}

#[test]
fn screenshots() {
    shoot("cursor-in-paragraph", "A paragraph with");
    shoot("cursor-in-heading", "Lists");
    shoot("cursor-in-cjk", "這是一段中文");
    shoot_part("cursor-in-mermaid", "### Code", "  A[打開筆記]", "");
    shoot("hackmd-marks-hidden", "A paragraph with");
    shoot("hackmd-marks-active", "Marks:");
    shoot("panels-in-container", "A container, tinted");
    shoot("table-in-source", "| **Tables**");
    shoot_after_keys("completion-menu", "A paragraph with", "enter enter up : : :");
    shoot_in(ThemeMode::Dark, "code-and-math-dark", "### Code", "### Code", "down");
}

#[test]
fn workbench_screenshot() {
    workbench_shot(ThemeMode::System, "workbench");
}

#[test]
fn workbench_dark_screenshot() {
    workbench_shot(ThemeMode::Dark, "workbench-dark");
}

fn workbench_shot(mode: ThemeMode, name: &str) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let temp = tempfile::tempdir().unwrap();
    // The sidebar shows the folder's name.
    let dir = temp.path().join("Notes");
    std::fs::create_dir(&dir).unwrap();
    std::fs::copy(root.join("fixtures/sample.md"), dir.join("HackDesk on GPUI.md")).unwrap();
    std::fs::write(dir.join("Meeting notes.md"), "# Meeting notes\n\n- [ ] Ship the workbench\n").unwrap();
    std::fs::create_dir(dir.join("Projects")).unwrap();
    std::fs::write(dir.join("Projects/Roadmap.md"), "# Roadmap\n").unwrap();
    let (mut cx, window) = common::open_workbench(&dir);
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                w.toggle_folder("Projects", cx);
                let ids: Vec<String> = w.snapshot().unwrap().notes.iter().map(|n| n.id.clone()).collect();
                for id in ids.iter().rev() {
                    w.open_note(id, window, cx);
                }
                let sample = w.tabs.iter().position(|t| t.title == "HackDesk on GPUI").unwrap();
                let id = w.tabs[sample].note_id.clone();
                w.open_note(&id, window, cx);
            })
            .unwrap()
    });
    cx.update(|app| theme::apply(mode, app));
    common::redraw(&mut cx, window);
    let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
    save(&image, name);
}

#[test]
fn palette_screenshot() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(root.join("fixtures/sample.md"), dir.path().join("HackDesk on GPUI.md")).unwrap();
    std::fs::write(dir.path().join("Meeting notes.md"), "# Meeting notes\n").unwrap();
    std::fs::create_dir(dir.path().join("Projects")).unwrap();
    std::fs::write(dir.path().join("Projects/Roadmap.md"), "# Roadmap\n").unwrap();
    std::fs::write(dir.path().join("Projects/Retro.md"), "# Retro\n").unwrap();
    let (mut cx, window) = common::open_workbench(dir.path());
    let quick_open = if cfg!(target_os = "macos") { "cmd-p" } else { "ctrl-p" };
    common::press(&mut cx, window, quick_open);
    common::press(&mut cx, window, "r o");
    let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
    save(&image, "quick-open");
}

#[test]
fn settings_screenshot() {
    let home = tempfile::tempdir().unwrap();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(a.path().join("Plan.md"), "# Plan\n").unwrap();
    let (mut cx, window) = common::open_workbench_with(home.path(), None);
    common::press(&mut cx, window, if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," });
    let shoot = |cx: &mut gpui::HeadlessAppContext, name: &str| {
        let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
        save(&image, name);
    };
    shoot(&mut cx, "settings-general");
    let paths = [b.path(), a.path()].map(|p| p.to_str().unwrap().to_owned());
    cx.update(|app| {
        let dialog = window.read(app).unwrap().settings_dialog().unwrap().clone();
        dialog.update(app, |d, cx| {
            d.show(hackdesk_rs::settings_dialog::Page::Vault, cx);
            for path in &paths {
                d.choose_folder(path, cx);
            }
        });
    });
    common::redraw(&mut cx, window);
    shoot(&mut cx, "settings-vault");
}

#[test]
fn finder_screenshot() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(root.join("fixtures/sample.md"), dir.path().join("HackDesk on GPUI.md")).unwrap();
    std::fs::write(
        dir.path().join("Meeting notes.md"),
        "# Meeting notes\n\nShip the table grid next week.\n",
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("Projects")).unwrap();
    std::fs::write(dir.path().join("Projects/Tables.md"), "# Tables\n").unwrap();
    let (mut cx, window) = common::open_workbench(dir.path());
    let start = std::time::Instant::now();
    while cx.update(|app| window.read(app).unwrap().is_indexing()) {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(5));
        common::redraw(&mut cx, window);
    }
    common::press(&mut cx, window, "/ t a b l e");
    let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
    save(&image, "note-finder");
}

#[test]
fn note_dialogs_screenshot() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Meeting notes.md"), "# Meeting notes\n\nShip the table grid.\n").unwrap();
    let (mut cx, window) = common::open_workbench(dir.path());
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let id = w.snapshot().unwrap().notes[0].id.clone();
                w.open_note(&id, window, cx);
                w.ask_rename(window, cx);
            })
            .unwrap()
    });
    common::redraw(&mut cx, window);
    save(&cx.capture_screenshot(window.into()).expect("headless renderer available"), "rename-note");
    common::press(&mut cx, window, "escape");
    cx.update(|app| window.update(app, |w, window, cx| w.ask_delete(window, cx)).unwrap());
    common::redraw(&mut cx, window);
    save(&cx.capture_screenshot(window.into()).expect("headless renderer available"), "delete-note");
}
