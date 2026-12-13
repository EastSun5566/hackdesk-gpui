//! hackdesk-gpui: a minimal raw-Markdown live preview editor on GPUI.
//!
//! `cargo run -- path/to/folder` opens a Local Vault folder in the workbench;
//! `cargo run -- path/to/note.md` opens one note; without a path it opens `fixtures/sample.md`.
//! The modules are described in `lib.rs`.

use gpui::{App, AppContext, Bounds, Focusable, KeyBinding, WindowBounds, WindowOptions, actions, px, size};
use hackdesk_gpui::editor::*;
use hackdesk_gpui::palette;
use hackdesk_gpui::workbench::{self, Workbench};
use std::path::PathBuf;

actions!(app, [Quit]);

macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) }
    };
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/sample.md"));

    gpui_platform::application().run(move |cx: &mut App| {
        bind_keys(cx);
        workbench::bind_keys(cx);
        palette::bind_keys(cx);
        cx.bind_keys([KeyBinding::new(secondary!("q"), Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
        let options =
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        if path.is_dir() {
            cx.open_window(options, |window, cx| {
                let workbench = cx.new(|cx| Workbench::new(path, cx));
                window.focus(&workbench.focus_handle(cx), cx);
                workbench
            })
            .detach();
        } else {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            cx.open_window(options, |window, cx| {
                let editor = cx.new(|cx| Editor::new(text, Some(path), cx));
                window.focus(&editor.focus_handle(cx), cx);
                editor
            })
            .detach();
        }
        cx.activate(true);
    });
}
