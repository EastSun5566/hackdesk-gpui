//! hackdesk-gpui: a minimal raw-Markdown live preview editor on GPUI.
//!
//! `cargo run -- path/to/note.md` opens a note; without a path it opens `fixtures/sample.md`.
//! The modules are described in `lib.rs`.

use gpui::{App, AppContext, Bounds, Focusable, KeyBinding, WindowBounds, WindowOptions, actions, px, size};
use hackdesk_gpui::editor::*;
use std::path::PathBuf;

actions!(app, [Quit]);

/// `secondary!("s")` is Cmd-S on macOS and Ctrl-S elsewhere.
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
    let text = std::fs::read_to_string(&path).unwrap_or_default();

    gpui_platform::application().run(move |cx: &mut App| {
        bind_keys(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let bounds = Bounds::centered(None, size(px(900.), px(800.)), cx);
        let options =
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        cx.open_window(options, |window, cx| {
            let editor = cx.new(|cx| Editor::new(text, Some(path), cx));
            window.focus(&editor.focus_handle(cx), cx);
            editor
        })
        .detach();
        cx.activate(true);
    });
}

fn bind_keys(cx: &mut App) {
    let editor = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, editor),
        KeyBinding::new("delete", Delete, editor),
        KeyBinding::new("enter", Enter, editor),
        KeyBinding::new("tab", Tab, editor),
        KeyBinding::new("left", Left, editor),
        KeyBinding::new("right", Right, editor),
        KeyBinding::new("up", Up, editor),
        KeyBinding::new("down", Down, editor),
        KeyBinding::new("shift-left", SelectLeft, editor),
        KeyBinding::new("shift-right", SelectRight, editor),
        KeyBinding::new("shift-up", SelectUp, editor),
        KeyBinding::new("shift-down", SelectDown, editor),
        KeyBinding::new("home", Home, editor),
        KeyBinding::new("end", End, editor),
        KeyBinding::new(secondary!("left"), Home, editor),
        KeyBinding::new(secondary!("right"), End, editor),
        KeyBinding::new(secondary!("a"), SelectAll, editor),
        KeyBinding::new(secondary!("c"), Copy, editor),
        KeyBinding::new(secondary!("x"), Cut, editor),
        KeyBinding::new(secondary!("v"), Paste, editor),
        KeyBinding::new(secondary!("z"), Undo, editor),
        KeyBinding::new(secondary!("shift-z"), Redo, editor),
        KeyBinding::new(secondary!("s"), Save, editor),
        KeyBinding::new(secondary!("q"), Quit, None),
    ]);
}
