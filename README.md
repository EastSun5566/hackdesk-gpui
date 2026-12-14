# hackdesk-gpui

A minimal Markdown live preview editor on [GPUI](https://github.com/zed-industries/gpui), built to
find out whether HackDesk could move from Electron + CodeMirror to native Rust.

The Markdown source is the only truth: the document is one `String`, saving writes it back
unchanged, and the preview is decoration on top. The line with the cursor shows its source; every
other line hides its Markdown punctuation (`**`, `# `, `](url)`), as HackDesk does today.

![Cursor in the first paragraph](docs/cursor-in-paragraph.png)

## Run

```sh
cargo run                      # the workbench, over HackDesk's Local Vault folder
cargo run -- path/to/folder    # the workbench, over this folder for this run
cargo run -- path/to/note.md   # one note in an editor
cargo run --example webview    # slides in the system web view (on Linux: X11 only)
```

Needs a recent stable Rust (GPUI tracks the latest). On Linux, install `libxkbcommon-dev`,
`libxkbcommon-x11-dev`, `libwayland-dev` and a Vulkan driver.

Keys: arrows (with Shift to select), Home/End, Cmd/Ctrl + A, C, X, V, Z, Shift+Z, S, Q.

## Download a build

The [Package workflow](.github/workflows/package.yml) builds a macOS app (Apple silicon and
Intel) and a Linux binary on every push to `main`. Download them from the run's Artifacts in the
Actions tab. A tag such as `v0.1.0` also attaches them to a GitHub release. To build the app on a
Mac yourself, run `scripts/bundle-macos.sh`; it writes `dist/HackDesk Preview.app`.

The app is called HackDesk Preview, so it sits next to HackDesk rather than replacing it. It is
not signed with a Developer ID, so macOS blocks it after a download. To open it, either:

- open it once, then choose Open Anyway in System Settings › Privacy & Security; or
- remove the download mark: `xattr -dr com.apple.quarantine "/Applications/HackDesk Preview.app"`.

It reads and saves HackDesk's settings file (`~/.hackdesk/settings.json`), but never its tokens.
To keep HackDesk's settings apart, start it from a terminal with another folder:
`HACKDESK_GPUI_HOME=/tmp/hd-try "/Applications/HackDesk Preview.app/Contents/MacOS/hackdesk-gpui"`.

## Test

```sh
cargo test                                        # logic, layout and input method tests
cargo test --test screenshot -- --nocapture       # PNGs in .local/shots/, no screen needed
cargo test --release --test perf -- --ignored --nocapture
```

## How it works

About 1,900 lines of Rust (without tests) in five modules, each starting with a comment that explains it. Read
them bottom-up:

| File | What it does |
|---|---|
| `crates/document` | The source text, the selection and undo (whole snapshots). No GUI. |
| `crates/markdown` | Runs pulldown-cmark and records, per line, the block (heading level, quote, code), and, as byte ranges, the inline styles and the syntax to hide. |
| `crates/markdown/src/display.rs` | Turns one source line into the text that is drawn, and keeps a map between source and display offsets so clicks and the cursor land on the right byte. |
| `src/rich.rs` | Draws Mermaid (pele-rs) and display math (katex-native) to images. |
| `src/editor.rs` | The GPUI view: key actions, mouse, the input method (IME) handler, and a custom element that shapes each line in view at its own font size, paints it with any diagram or formula below it, and remembers the layout for hit-testing. |

An edit goes: key or IME → `Document::replace` → `markdown::analyze` (whole document) → next
frame, for each line in view and the cursor's line, `DisplayLine::build` → `shape_text` → paint.
Lines out of view keep the height they had when last shaped.

## References

- gpui's `crates/gpui/examples/input.rs`: the input handler, UTF-16 offsets and IME marked text.
- [Quiet](https://github.com/s1dashu/quiet-md) `src/editor/text.rs`: one custom element per block
  of rich text, with a layout cache for hit-testing; the undo-by-snapshot approach.
- Zed `crates/markdown/src/parser.rs`: pulldown-cmark events with source offsets.
- HackDesk `src/components/hackmd-live-preview/inline-preview.ts`: which syntax hides on inactive
  lines.

See [FINDINGS.md](FINDINGS.md) for what this prototype answers and what it does not, and
[MIGRATION.md](MIGRATION.md) for the plan and the ledger of HackDesk tests to port
(`cargo xtask ledger ../hackdesk` refreshes it).

## License

AGPL-3.0, the same as HackDesk. See [LICENSE](LICENSE).
