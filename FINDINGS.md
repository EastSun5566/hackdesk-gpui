# Findings

Written at the prototype stage, before the port began; the port itself is tracked in
[MIGRATION.md](MIGRATION.md).

This prototype uses `gpui` 0.3.0 from crates.io and no GPUI component library. The results below
come from a Linux cloud container with 4 cores and no GPU (drawing uses Mesa lavapipe, a software
Vulkan driver). Nothing has been tried on macOS yet.

## The two main risks

### 1. Hide Markdown syntax on lines without the cursor, and still map the cursor and clicks to the source: works

- `display.rs` (now in `crates/markdown`) splits each line into pieces that are kept, hidden or replaced (`-` becomes `•`).
  Each piece records its source range and its display range, so offsets convert both ways. This
  is about 100 lines of pure functions that can be tested alone.
- Checked with real text shaping (`tests/editor.rs`):
  - Both sides of a hidden `**` are drawn at the same x.
  - A click just after the `o` of `bold` puts the cursor on the matching source byte.
- Driving a real window on Xvfb with xdotool: clicking, typing, Enter and saving all work. A new
  `## New heading` turns into a heading as soon as the cursor leaves its line. The saved file
  differs from the original only by what was typed.

### 2. Different font sizes on different lines of one document: works, and is simple

- GPUI's `shape_text` takes a font size on every call, so each line is shaped on its own and the
  lines are stacked. Headings, body text and code each have their own size and line height, and
  each line wraps on its own.
- A test checks that an h1 line is more than 1.5 times as tall as a body line.

**Conclusion:** the two core mechanisms of HackDesk's CodeMirror live preview work on plain GPUI
in about 1,500 lines (without tests; about 1,900 with Mermaid and math). The hard part is not
GPUI but the offset maps and Markdown ranges, which are plain Rust logic and easy to test.

## Spikes before a full migration

### A. Mermaid and math: drawn natively

![The cursor in a Mermaid block: the source above, the preview below](docs/cursor-in-mermaid.png)

- **Mermaid**: [pele-rs](https://github.com/nexmoe/pele-rs), a Rust port of pele, the renderer
  HackDesk uses in JavaScript today. It returns SVG, which resvg turns into an image for GPUI.
  Chinese labels work.
- **Math**: katex-native, a Rust implementation of KaTeX layout that ships KaTeX's fonts and can
  draw to an image.
- As in HackDesk, a block shows its picture while the cursor is outside it. With the cursor
  inside, it shows its source, with the picture as a preview below. Clicking the picture puts the
  cursor at the start of the block (test: `clicking_a_diagram_reveals_its_source`).
- Time to draw: 6–14 ms per Mermaid diagram, 0.5–0.7 ms per formula. Pictures are cached by
  source and width, so later frames only paint them. **Risk:** the first render runs on the main
  thread, so a note with many diagrams stalls when it opens. The real app should render in the
  background and show a placeholder until the picture is ready.
- Not done: inline math such as `$x$`. It must sit inside a line of text, but `shape_text` cannot
  place images in a line, so the line has to be split and laid out in pieces.

### A'. Slides: a system web view works

![A GPUI title bar above slides drawn by WebKitGTK](docs/webview-slides.png)

- reveal.js slides are not worth rewriting, so the spike embeds the system web view in the GPUI
  window with wry 0.58 (Tauri's web view library). RSCode shows VS Code web views the same way.
  Try it with `cargo run --example webview`.
- Works on Linux: a GPUI title bar above slides drawn by WebKitGTK. Arrow keys change slides;
  Chinese, emoji and CSS animation work.
- Pitfalls:
  - On X11, GPUI gives an XCB window handle but wry needs an Xlib one, so it is converted.
  - Linux needs `gtk::init` and a call to `gtk::main_iteration_do` every 16 ms.
  - No Wayland, the same as RSCode.
- Not checked yet: macOS (WKWebView) and Windows (WebView2), resizing the web view with the
  window, and moving focus between GPUI and the web view.

### B. Long notes: after virtualization, normal notes take well under a frame

Two changes:

1. `Analysis` keeps, for each line, which inline styles and syntax touch it. Before, each line
   scanned the whole document, so laying out a note took time proportional to lines squared.
2. Only lines in view, and the cursor's line, are shaped. Other lines reuse the height they had
   when last shaped (one row if never shaped) and only get a position. Zed and `gpui::list` work
   the same way, but this stays one element, so clicks and selections across lines are unchanged.

| Per keystroke (release; includes parsing and drawing) | Before | After |
|---|---|---|
| 440 lines, 8 KB | 1.8 ms | 0.8 ms |
| 4,400 lines, 82 KB | 45.5 ms | 3.2 ms |
| 44,000 lines, 821 KB | over 1 s | 45 ms |

- At 44,000 lines most of what is left is parsing the whole note on every edit (10–30 ms), then
  giving every line a position on every frame (about 5 ms, twice). Going faster needs:
  - incremental parsing, which re-parses only the blocks that changed;
  - a tree of line heights, like Zed's `SumTree`.

  HackMD notes are rarely this long, so this is later work, not a blocker.
- The test `only_lines_in_view_and_the_cursor_line_are_shaped` checks that lines out of view are
  not shaped, and that the cursor's line is still in the right place when it is out of view.
- Side effect: heights of lines not yet seen are estimates, so the scroll bar adjusts slightly
  the first time a long paragraph scrolls into view. Zed does the same.

### C. Things only a Mac can check

The cloud only has Linux. Run `cargo run` on a Mac and check:

- [ ] Zhuyin and Pinyin input: the composition is underlined, the candidate window appears next
      to the cursor (`bounds_for_range`), and the committed text is right.
- [ ] Arrow keys, Esc and Backspace during composition behave as in TextEdit and leave no stray
      characters.
- [ ] Chinese bold: `**粗體**` is really bold in PingFang. On Linux it is not, because GPUI does
      not synthesize bold.
- [ ] Cmd+C/V/Z/Shift+Z/S/A and Cmd+←/→ work. Option+arrow keys are not bound yet, on purpose.
- [ ] Mermaid and math are sharp on a Retina screen (they are drawn at 2× today).
- [ ] `cargo run --example webview`: the WKWebView slides show, change, and resize with the window.
- [ ] How typing and scrolling feel, and how fast a release build starts.

### D. Vim, Emacs, Helix and Kakoune modes

HackDesk uses four CodeMirror packages today: `@replit/codemirror-vim`,
`@replit/codemirror-emacs`, `codemirror-helix` and `codemirror-kakoune`. The Rust options:

| Option | License | Usable as is? |
|---|---|---|
| [modalkit](https://crates.io/crates/modalkit) 0.0.32 | Apache-2.0 | Yes. It has Vim, Emacs and Kakoune key maps and turns keys into abstract editing actions. |
| Zed's `crates/vim` | GPL-3.0-or-later | No. It depends on Zed's `editor` and `workspace` crates, so it can only serve as a reference. Its license is compatible with HackDesk's AGPL-3.0. |
| helix-core | MPL-2.0 | No. It is not published on crates.io, and its key maps live in helix-term, tied to its UI. |

A small modalkit test turned keys into actions:

```
vim   d2w   → Edit(Motion(WordBegin(Little, Next))), count 2
vim   ci"   → Edit(Range(Quote('"')))
emacs C-k   → Edit(Delete, Motion(LinePos(End)))
kak   w d   → Selection(Resize(Motion(WordBegin))), then Edit(Delete, Selection)
```

**Recommendation:**

- Use modalkit to turn keys into actions. This needs:
  - a conversion from GPUI's `Keystroke` to modalkit's `TerminalKey` (a crossterm type);
  - an interpreter that applies modalkit's actions to `Document`: motions, text objects,
    registers and repeats. This is most of the work.
- There is no Helix key map. Helix works much like Kakoune, so one can be derived from
  modalkit's Kakoune map.
- modalkit is still 0.0.x and its API may change. Before porting, write tests for how HackDesk's
  modes behave today (`electron/e2e/` and `helix-pending-keys.ts`), and check the port against
  them.

## Numbers

| What | Result |
|---|---|
| Code | about 1,900 lines in `src` without tests; `editor.rs` is the largest at about 970 |
| Clean release build | 4 min 16 s on 4 cores; a 40 MB binary (not stripped, with pele and KaTeX fonts) |
| Debug build after changing one file | about 12 s |
| Size of `target/` | about 8.5 GB (debug and release) |
| Per keystroke | see the table in B |

## GPUI gaps and pitfalls

- **Chinese bold is not bold on Linux.** The system CJK font (WenQuanYi) has no bold weight and
  GPUI does not synthesize one. Quiet patches GPUI for this (`0110-synthetic-bold.patch`). macOS's
  PingFang has a bold weight; check it on a Mac.
- **`KeyBinding::new("secondary-s")` panics.** `KeyBinding::new` in 0.3.0 does not accept
  `secondary-`, so the app picks `cmd-` or `ctrl-` per platform itself.
- **0.3.0 on crates.io is older than GitHub `main`.** Headless screenshots need the
  `test-support` feature; the `headless-renderer` feature and the renamed platform crates on
  `main` are not released yet. Follow `RELEASE_NOTES.md` when upgrading.
- **Headless screenshots are very useful.** `HeadlessAppContext` with
  `current_headless_renderer` draws PNGs without a screen, so an agent can check what it changed,
  like HackDesk's `pnpm render:preview`.
- Quiet's 93 GPUI patches are a list of what a mature notes app runs into: CJK line breaking,
  IME, font fallback and HTML on the clipboard may all need work after this prototype.

## Not checked or not done yet

- **Use on a Mac**: see the checklist in C.
- **Scrolling to the cursor**: the view does not follow the cursor when typing or moving out of
  view. This shows more since virtualization: moving with the arrow keys to a line out of view
  puts the cursor at the start of that line.
- **Rendering pictures in the background**, **inline math** and **incremental parsing**: see A
  and B.
- **Other features**: double-click to select a word, drag and drop, dark mode, tables, images,
  HackMD syntax and syncing are not done.
- **Selections across wrapped lines** are drawn in a simple way.

## Next steps

1. Run the checklist in C on a Mac.
2. Port against the migration ledger: see [MIGRATION.md](MIGRATION.md).
