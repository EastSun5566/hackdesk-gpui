//! hackdesk-rs: an experimental native port of HackDesk on GPUI.
//!
//! `cargo run` opens the workbench over the Local Vault folder HackDesk's settings open
//! (`~/.hackdesk/settings.json`, shared with HackDesk). `cargo run -- path/to/folder` opens that
//! folder instead, for this run only; `cargo run -- path/to/note.md` opens one note on its own.
//! Set `HACKDESK_RS_HOME` to use the settings in another folder than your home folder.
//! The modules are described in `lib.rs`.

use gpui::{App, AppContext, Bounds, Focusable, KeyBinding, WindowBounds, WindowOptions, actions, px, size};
use hackdesk_rs::editor::*;
use hackdesk_rs::hackmd::Account;
use hackdesk_rs::workbench::{self, Workbench};
use hackdesk_rs::{palette, settings_dialog};
use std::path::PathBuf;

actions!(app, [Quit]);

macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

fn main() {
    let path = std::env::args().nth(1).map(PathBuf::from);
    let home = std::env::var_os("HACKDESK_RS_HOME")
        .map(PathBuf::from)
        .or_else(std::env::home_dir)
        .expect("a home folder");

    gpui_platform::application().run(move |cx: &mut App| {
        bind_keys(cx);
        workbench::bind_keys(cx);
        palette::bind_keys(cx);
        settings_dialog::bind_keys(cx);
        hackdesk_rs::dialog::bind_keys(cx);
        cx.bind_keys([KeyBinding::new(secondary!("q"), Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
        let options =
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        match path {
            Some(note) if !note.is_dir() => {
                let text = std::fs::read_to_string(&note).unwrap_or_default();
                cx.open_window(options, |window, cx| {
                    let editor = cx.new(|cx| Editor::new(text, Some(note), cx));
                    window.focus(&editor.focus_handle(cx), cx);
                    editor
                })
                .detach();
            }
            folder => {
                cx.open_window(options, move |window, cx| {
                    let workbench = cx.new(|cx| {
                        let mut workbench = Workbench::new(&home, folder, cx);
                        workbench.set_account(Account::connect(&home), cx);
                        workbench
                    });
                    workbench.update(cx, |workbench, cx| workbench.follow_appearance(window, cx));
                    window.focus(&workbench.focus_handle(cx), cx);
                    workbench
                })
                .detach();
            }
        }
        cx.activate(true);
    });
}
