//! The completion menu, driven by keys as a user would.

mod common;

use common::{open, press};
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_gpui::document::completions::{Host, NoteCandidate};
use hackdesk_gpui::editor::Editor;

/// The menu's labels and the picked index, or `None` when it is closed.
fn menu(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) -> Option<(Vec<String>, usize)> {
    cx.update(|app| {
        let menu = window.read(app).unwrap().menu()?;
        Some((menu.items.iter().map(|s| s.completion.label.clone()).collect(), menu.selected))
    })
}

fn text(cx: &mut HeadlessAppContext, window: WindowHandle<Editor>) -> String {
    cx.update(|app| window.read(app).unwrap().doc.text.clone())
}

#[test]
fn typing_opens_the_menu_and_enter_applies_the_pick() {
    let (mut cx, window) = open("", 0);
    press(&mut cx, window, ": : : w a");
    let (labels, selected) = menu(&mut cx, window).unwrap();
    assert_eq!(labels[selected], "warning");
    press(&mut cx, window, "enter");
    assert_eq!(text(&mut cx, window), ":::warning\n\n:::");
    assert!(menu(&mut cx, window).is_none());
}

#[test]
fn arrows_move_the_pick_while_the_menu_is_open() {
    let (mut cx, window) = open("", 0);
    press(&mut cx, window, ": : :");
    let (labels, _) = menu(&mut cx, window).unwrap();
    press(&mut cx, window, "down");
    assert_eq!(menu(&mut cx, window).unwrap().1, 1);
    press(&mut cx, window, "up up");
    assert_eq!(menu(&mut cx, window).unwrap().1, labels.len() - 1);
    // The text and cursor stay put.
    assert_eq!(text(&mut cx, window), ":::");
    assert_eq!(cx.update(|app| window.read(app).unwrap().doc.cursor()), 3);
}

#[test]
fn escape_closes_the_menu_and_enter_then_breaks_the_line() {
    let (mut cx, window) = open("", 0);
    press(&mut cx, window, ": : : w a");
    press(&mut cx, window, "escape");
    assert!(menu(&mut cx, window).is_none());
    press(&mut cx, window, "enter");
    assert_eq!(text(&mut cx, window), ":::wa\n");
}

#[test]
fn backspace_filters_an_open_menu_but_does_not_open_one() {
    let (mut cx, window) = open("", 0);
    press(&mut cx, window, ": : : s p");
    assert_eq!(menu(&mut cx, window).unwrap().0, ["spoiler"]);
    press(&mut cx, window, "backspace");
    assert!(menu(&mut cx, window).unwrap().0.len() > 1);
    press(&mut cx, window, "escape backspace");
    assert!(menu(&mut cx, window).is_none());
}

#[test]
fn moving_the_cursor_closes_the_menu() {
    let (mut cx, window) = open("", 0);
    press(&mut cx, window, ": : :");
    press(&mut cx, window, "left");
    assert!(menu(&mut cx, window).is_none());
}

#[test]
fn ctrl_space_asks_where_typing_would_not() {
    // `[` alone waits for a letter unless asked for.
    let (mut cx, window) = open("> ", 2);
    press(&mut cx, window, "[");
    assert!(menu(&mut cx, window).is_none());
    press(&mut cx, window, "ctrl-space");
    assert!(menu(&mut cx, window).is_some_and(|(labels, _)| labels.iter().any(|l| l == "name=")));
}

#[test]
fn an_option_that_leads_on_opens_the_menu_again() {
    let (mut cx, window) = open("", 0);
    cx.update(|app| {
        window.update(app, |editor, _, _| editor.set_completion_host(Box::new(OneNote))).unwrap()
    });
    press(&mut cx, window, "{ % h a c k");
    let (labels, selected) = menu(&mut cx, window).unwrap();
    assert_eq!(labels[selected], "hackmd");
    press(&mut cx, window, "enter");
    assert!(text(&mut cx, window).starts_with("{%hackmd "));
    assert_eq!(menu(&mut cx, window).unwrap().0, ["Plan"]);
}

/// A workspace with one note that HackMD can embed.
struct OneNote;
impl Host for OneNote {
    fn candidates(&self) -> Vec<NoteCandidate> {
        vec![NoteCandidate {
            title: "Plan".into(),
            detail: "@me/plan".into(),
            link: "https://hackmd.io/@me/plan".into(),
            embed_ref: Some("@me/plan".into()),
        }]
    }
}

#[test]
fn the_cursor_starts_after_front_matter() {
    let text = "---\ntitle: a\n---\nbody";
    let mut cx = HeadlessAppContext::with_platform(
        common::text_system(),
        std::sync::Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    let window = cx
        .open_window(gpui::size(gpui::px(400.), gpui::px(300.)), |_, cx| {
            gpui::AppContext::new(cx, |cx| Editor::new(text.into(), None, cx))
        })
        .unwrap();
    assert_eq!(cx.update(|app| window.read(app).unwrap().doc.cursor()), text.find("body").unwrap());
}

#[test]
fn typing_on_keeps_the_picked_option() {
    let (mut cx, window) = open("", 0);
    press(&mut cx, window, ": : :");
    let (labels, _) = menu(&mut cx, window).unwrap();
    let target = labels.iter().rposition(|l| l.starts_with('s')).unwrap();
    for _ in 0..target {
        press(&mut cx, window, "down");
    }
    press(&mut cx, window, "s");
    let (filtered, selected) = menu(&mut cx, window).unwrap();
    assert!(selected > 0, "the pick should not be the first option: {filtered:?}");
    assert_eq!(filtered[selected], labels[target]);
}

#[test]
fn typing_past_a_list_asks_the_sources_again() {
    let (mut cx, window) = open("", 0);
    cx.update(|app| {
        window.update(app, |editor, _, _| editor.set_completion_host(Box::new(OneNote))).unwrap()
    });
    // The embed names stop at the space; the notes to embed take over.
    press(&mut cx, window, "{ % h a c k m d space");
    assert_eq!(menu(&mut cx, window).unwrap().0, ["Plan"]);
}
