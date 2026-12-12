//! A rough number for FINDINGS.md: how long one frame takes for a long note, given that this
//! prototype re-parses and lays out every line on every edit. `cargo test --release --test perf -- --ignored --nocapture`

mod common;

use gpui::EntityInputHandler;
use std::time::Instant;

#[test]
#[ignore]
fn typing_in_a_long_note() {
    let sample = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/sample.md")).unwrap();
    for copies in [10, 100] {
        let text = sample.repeat(copies);
        let (mut cx, window) = common::open(&text, 0);
        let start = Instant::now();
        let keys = 20;
        for _ in 0..keys {
            cx.update(|app| {
                window.update(app, |e, w, cx| e.replace_text_in_range(None, "a", w, cx)).unwrap();
            });
            common::redraw(&mut cx, window);
        }
        let per_key = start.elapsed() / keys;
        println!("{} lines, {} KB: {per_key:?} per keystroke", text.lines().count(), text.len() / 1024);
    }
}
