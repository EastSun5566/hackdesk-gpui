//! The two questions this prototype exists to answer, checked on real text layout:
//! 1. With syntax hidden, do clicks and the cursor still land on the right source offsets?
//! 2. Can lines of one document have different font sizes?
//!
//! It also checks the input method flow that composes CJK text.

mod common;

use gpui::{EntityInputHandler, point, px};

#[test]
fn clicks_on_a_line_with_hidden_syntax_map_to_source() {
    let text = "a **bold** b\n\nlast";
    let (mut cx, window) = common::open(text, text.len()); // cursor on "last": line 0 is inactive
    cx.update(|app| {
        let editor = window.read(app).unwrap();
        // Both sides of the hidden `**` are drawn at the same x.
        let (before, _) = editor.caret_position(2).unwrap();
        let (after, line_height) = editor.caret_position(4).unwrap();
        assert_eq!(before.x, after.x);
        // A click just right of the "o" in "bold" puts the cursor after it in the source.
        let (o, _) = editor.caret_position(6).unwrap();
        assert_eq!(editor.offset_at(point(o.x + px(1.), o.y + line_height / 2.)), Some(6));
    });
}

#[test]
fn headings_are_taller_than_paragraphs() {
    let text = "# Big\n\nsmall";
    let (mut cx, window) = common::open(text, text.len());
    cx.update(|app| {
        let editor = window.read(app).unwrap();
        let (_, heading) = editor.caret_position(3).unwrap();
        let (_, paragraph) = editor.caret_position(text.len()).unwrap();
        assert!(heading > paragraph * 1.5, "{heading:?} vs {paragraph:?}");
    });
}

#[test]
fn input_method_composes_then_commits() {
    let (mut cx, window) = common::open("**粗**", "**粗".len());
    cx.update(|app| {
        window
            .update(app, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, "ㄊ", None, window, cx);
                editor.replace_and_mark_text_in_range(None, "體", None, window, cx);
                assert_eq!(editor.doc.text, "**粗體**");
                assert_eq!(editor.doc.marked, Some(5..8));
                editor.replace_text_in_range(None, "體", window, cx);
                assert_eq!(editor.doc.text, "**粗體**");
                assert_eq!(editor.doc.marked, None);
                assert_eq!(editor.doc.cursor(), 8);
            })
            .unwrap();
    });
}

#[test]
fn clicking_a_diagram_reveals_its_source() {
    let text = "intro\n```mermaid\ngraph LR\n  A --> B\n```\nafter";
    let (mut cx, window) = common::open(text, text.len()); // cursor on "after": the diagram shows
    let fence = text.find("```mermaid").unwrap();
    cx.update(|app| {
        let editor = window.read(app).unwrap();
        // Just above "after" is the picture.
        let (after, _) = editor.caret_position(text.len()).unwrap();
        assert_eq!(editor.offset_at(point(after.x + px(20.), after.y - px(20.))), Some(fence));
    });
}

#[test]
fn only_lines_in_view_and_the_cursor_line_are_shaped() {
    let text: String = (0..500).map(|n| format!("line {n}\n")).collect();
    let start_of = |n: usize| text.find(&format!("line {n}\n")).unwrap();
    let last = start_of(499);
    let (mut cx, window) = common::open(&text, last); // far below the 1500px window
    cx.update(|app| {
        let editor = window.read(app).unwrap();
        let (first, _) = editor.caret_position(0).unwrap();
        let (second, _) = editor.caret_position(start_of(1)).unwrap();
        let row = second.y - first.y;
        // Out of view and without the cursor: not shaped, so it has no caret position.
        assert_eq!(editor.caret_position(start_of(300)), None);
        // The cursor line is shaped wherever it is, and sits where every row above it adds up to.
        let (cursor, _) = editor.caret_position(last).unwrap();
        assert!(cursor.y > px(1500.));
        assert!((cursor.y - first.y - row * 499.).abs() < px(0.5), "{cursor:?} {first:?} {row:?}");
    });
}

#[test]
fn a_containers_markers_show_while_the_cursor_is_inside_it() {
    let text = ":::info\nbody\n:::\nafter";
    let opener_width = |cursor: usize| {
        let (mut cx, window) = common::open(text, cursor);
        cx.update(|app| {
            let editor = window.read(app).unwrap();
            editor.caret_position(7).unwrap().0.x - editor.caret_position(0).unwrap().0.x
        })
    };
    assert!(opener_width(text.find("body").unwrap()) > px(10.));
    assert_eq!(opener_width(text.find("after").unwrap()), px(0.));
}

#[test]
fn a_table_is_a_grid_until_the_cursor_enters_it() {
    let text = "Intro\n\n| Option | Description |\n| :----- | ----------: |\n| data | path |";
    let path = text.find("path").unwrap();
    let (mut cx, window) = common::open(text, 0);
    let (cell, click) = cx.update(|app| {
        let editor = window.read(app).unwrap();
        // The source lines are not drawn; the cells are.
        assert!(editor.caret_position(path).is_none());
        let cell = editor.table_cell_bounds(path).unwrap();
        let header = editor.table_cell_bounds(text.find("Option").unwrap()).unwrap();
        assert!(
            header.bottom() <= cell.top()
                && header.left() == editor.table_cell_bounds(text.find("data").unwrap()).unwrap().left()
        );
        // A click at the cell's left edge lands at the start of its source.
        (cell, editor.offset_at(gpui::point(cell.left() + px(2.), cell.center().y)))
    });
    assert!(cell.size.width > px(100.));
    assert_eq!(click, Some(path));
    cx.update(|app| window.update(app, |editor, _, _| editor.doc.move_to(path, false)).unwrap());
    common::redraw(&mut cx, window);
    cx.update(|app| {
        let editor = window.read(app).unwrap();
        assert!(editor.table_cell_bounds(path).is_none());
        assert!(editor.caret_position(path).is_some());
    });
}
