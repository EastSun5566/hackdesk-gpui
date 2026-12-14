//! Rough numbers for FINDINGS.md: how long one frame takes for a long note. Each edit re-parses
//! the whole note; each frame shapes only the lines in view. `cargo test --release --test perf -- --ignored --nocapture`

mod common;

use gpui::EntityInputHandler;
use std::time::Instant;

#[test]
#[ignore]
fn typing_in_a_long_note() {
    let sample = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/sample.md")).unwrap();
    for copies in [10, 100, 1000] {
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

#[test]
#[ignore]
fn rendering_rich_blocks() {
    use hackdesk_rs::rich::{Kind, render};
    let cases = [
        (Kind::Mermaid, "graph LR\n  A[打開筆記] --> B{有網路?}\n  B -->|有| C[同步]\n  B -->|沒有| D[本機]"),
        (Kind::Mermaid, "sequenceDiagram\n  Alice->>Bob: Hi\n  Bob-->>Alice: Hello"),
        (Kind::Math, r"\int_0^1 x^2\,dx = \frac{1}{3}"),
    ];
    for (kind, source) in cases {
        render(kind, source, 700., false).unwrap(); // warm up fonts
        let start = Instant::now();
        render(kind, source, 700., false).unwrap();
        println!("{kind:?} {:?}: {:?}", source.lines().next().unwrap(), start.elapsed());
    }
}

#[test]
#[ignore]
fn analysis_alone() {
    let sample = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/sample.md")).unwrap();
    for copies in [100, 1000] {
        let text = sample.repeat(copies);
        let mut cache = hackdesk_rs::markdown::LineCache::default();
        let start = Instant::now();
        let analysis = hackdesk_rs::markdown::analyze_cached(&text, &mut cache);
        let parse = start.elapsed();
        // After an edit, only the changed line is recognized again. (The sample repeats, so even
        // the first analysis reuses lines; a note of distinct lines takes longer to open.)
        let edited = format!("a{text}");
        let start = Instant::now();
        hackdesk_rs::markdown::analyze_cached(&edited, &mut cache);
        println!("{} lines: analyze again after an edit {:?}", text.lines().count(), start.elapsed());
        let ranges = hackdesk_rs::markdown::line_ranges(&text);
        let start = Instant::now();
        for (n, r) in ranges.iter().enumerate() {
            let _ = hackdesk_rs::display::DisplayLine::build(&text, n, r.clone(), &analysis, false);
        }
        println!("{} lines: analyze {parse:?}, build every display line {:?}", ranges.len(), start.elapsed());
    }
}
