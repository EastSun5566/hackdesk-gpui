//! The settings dialog, and the Local Vault folders it opens in the workbench.

mod common;

use common::{open_workbench_with, press, redraw};
use gpui::{Focusable, HeadlessAppContext, WindowHandle};
use hackdesk_rs::settings::{AppSettings, EditorMode, ThemeMode};
use hackdesk_rs::settings_dialog::{Page, SettingsDialog};
use hackdesk_rs::theme::ActiveTheme;
use hackdesk_rs::workbench::Workbench;
use std::fs;
use std::path::Path;

const SETTINGS: &str = if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," };

fn folder(notes: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for note in notes {
        fs::write(dir.path().join(format!("{note}.md")), format!("# {note}\n")).unwrap();
    }
    dir
}

/// The settings as saved in `home`.
fn saved(home: &Path) -> hackdesk_rs::settings::SafeSettings {
    AppSettings::open(home).unwrap().saved().clone()
}

fn with_dialog(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workbench>,
    f: impl FnOnce(&mut SettingsDialog, &mut gpui::Context<SettingsDialog>),
) {
    cx.update(|app| {
        let dialog = window.read(app).unwrap().settings_dialog().expect("the dialog is open").clone();
        dialog.update(app, f);
    });
    redraw(cx, window);
}

fn note_titles(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    cx.update(|app| window.read(app).unwrap().rows().into_iter().map(|r| r.label).collect())
}

fn dialog_is_open(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> bool {
    cx.update(|app| window.read(app).unwrap().settings_dialog().is_some())
}

#[test]
fn the_window_title_saves_as_it_is_typed_but_never_empty() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    assert!(dialog_is_open(&mut cx, window));
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let field = w.settings_dialog().unwrap().read(cx).title_field().clone();
                window.focus(&field.focus_handle(cx), cx);
            })
            .unwrap()
    });
    press(&mut cx, window, "backspace backspace backspace backspace backspace backspace backspace backspace");
    assert_eq!(saved(home.path()).title, "H", "an empty title is not saved");
    assert_eq!(cx.update(|app| window.read(app).unwrap().status().map(str::to_owned)), None);
    press(&mut cx, window, "N o t e s");
    assert_eq!(saved(home.path()).title, "Notes");

    press(&mut cx, window, "escape");
    assert!(!dialog_is_open(&mut cx, window));
    let title = cx.update(|app| window.read(app).unwrap().title(app));
    assert_eq!(title, "Notes");
}

#[test]
fn editor_and_theme_modes_save() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| {
        d.show(Page::Editor, cx);
        d.set_editor_mode(EditorMode::Vim, cx);
    });
    with_dialog(&mut cx, window, |d, cx| {
        d.show(Page::Appearance, cx);
        d.set_theme_mode(ThemeMode::Dark, cx);
    });
    let settings = saved(home.path());
    assert_eq!(settings.editor.mode, EditorMode::Vim);
    assert_eq!(settings.appearance.theme, ThemeMode::Dark);
}

fn is_dark(cx: &mut HeadlessAppContext) -> bool {
    cx.update(|app| app.colors().dark)
}

#[test]
fn the_theme_mode_switches_the_colours() {
    let home = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench_with(home.path(), None);
    assert!(!is_dark(&mut cx), "System follows the OS, light here");
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.set_theme_mode(ThemeMode::Dark, cx));
    assert!(is_dark(&mut cx));
    with_dialog(&mut cx, window, |d, cx| d.set_theme_mode(ThemeMode::Light, cx));
    assert!(!is_dark(&mut cx));
    with_dialog(&mut cx, window, |d, cx| d.set_theme_mode(ThemeMode::Dark, cx));

    // The next start opens in the saved mode.
    let (mut cx, _) = open_workbench_with(home.path(), None);
    assert!(is_dark(&mut cx));
}

#[test]
fn folders_chosen_in_the_settings_open_in_the_workbench() {
    let home = tempfile::tempdir().unwrap();
    let (a, b) = (folder(&["Alpha"]), folder(&["Beta"]));
    let (mut cx, window) = open_workbench_with(home.path(), None);
    assert!(cx.update(|app| window.read(app).unwrap().root().is_none()));

    press(&mut cx, window, SETTINGS);
    let a_path = a.path().to_str().unwrap().to_owned();
    let b_path = b.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&a_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&b_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);

    let vaults = saved(home.path()).local_vault;
    assert_eq!(vaults.vaults.len(), 2);
    let a_id = vaults.vaults[0].id.clone();
    with_dialog(&mut cx, window, |d, cx| d.open_vault(&a_id, cx));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    // Forgetting the open folder opens the one left.
    with_dialog(&mut cx, window, |d, cx| d.forget_vault(&a_id, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);
    assert_eq!(saved(home.path()).local_vault.vaults.len(), 1);
}

#[test]
fn switching_folders_saves_open_notes_first_and_keeps_a_note_that_cannot_be_saved() {
    let home = tempfile::tempdir().unwrap();
    let (a, b) = (folder(&["Alpha"]), folder(&["Beta"]));
    let (mut cx, window) = open_workbench_with(home.path(), None);
    press(&mut cx, window, SETTINGS);
    let a_path = a.path().to_str().unwrap().to_owned();
    let b_path = b.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&a_path, cx));
    press(&mut cx, window, "escape");

    let open_alpha = |cx: &mut HeadlessAppContext| {
        cx.update(|app| {
            window
                .update(app, |w, window, cx| {
                    let id = w.snapshot().unwrap().notes[0].id.clone();
                    w.open_note(&id, window, cx);
                })
                .unwrap()
        });
        redraw(cx, window);
    };
    open_alpha(&mut cx);
    press(&mut cx, window, "x");
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&b_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);
    assert!(fs::read_to_string(a.path().join("Alpha.md")).unwrap().contains('x'), "saved before switching");

    // A note changed on disk cannot be saved, so the folder stays.
    let b_id = saved(home.path()).local_vault.vaults[1].id.clone();
    let a_id = saved(home.path()).local_vault.vaults[0].id.clone();
    with_dialog(&mut cx, window, |d, cx| d.open_vault(&a_id, cx));
    press(&mut cx, window, "escape");
    open_alpha(&mut cx);
    press(&mut cx, window, "y");
    fs::write(a.path().join("Alpha.md"), "changed elsewhere").unwrap();
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.open_vault(&b_id, cx));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    assert_eq!(cx.update(|app| window.read(app).unwrap().tabs.len()), 1);
}

#[test]
fn a_folder_given_at_start_is_not_added_to_the_settings() {
    let home = tempfile::tempdir().unwrap();
    let a = folder(&["Alpha"]);
    let (mut cx, window) = open_workbench_with(home.path(), Some(a.path()));
    assert_eq!(note_titles(&mut cx, window), ["Alpha"]);
    cx.update(|app| {
        window
            .update(app, |w, window, cx| {
                let id = w.snapshot().unwrap().notes[0].id.clone();
                w.open_note(&id, window, cx);
            })
            .unwrap()
    });
    assert_eq!(cx.update(|app| window.read(app).unwrap().tabs.len()), 1, "the folder's notes open");
    press(&mut cx, window, SETTINGS);
    with_dialog(&mut cx, window, |d, cx| d.show(Page::Vault, cx));
    assert!(saved(home.path()).local_vault.vaults.is_empty());

    // A folder chosen in the settings replaces it.
    let b = folder(&["Beta"]);
    let b_path = b.path().to_str().unwrap().to_owned();
    with_dialog(&mut cx, window, |d, cx| d.choose_folder(&b_path, cx));
    assert_eq!(note_titles(&mut cx, window), ["Beta"]);
}
