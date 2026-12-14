# Migration

The goal is a native HackDesk that does everything the Electron app does, written as idiomatic
Rust. HackDesk's tests describe what the app does, so they are the checklist: every test is listed
in the ledger, [`migration/tests.csv`](migration/tests.csv), with the area it belongs to and
whether its behaviour has been ported.

## The ledger

Each row is one HackDesk test:

| Column | Meaning |
|---|---|
| `area` | The feature area, from [`migration/areas.txt`](migration/areas.txt) |
| `kind` | `e2e` (Playwright, `electron/e2e/`) or `unit` (Vitest) |
| `file`, `test` | Where the test is, and its full name (`describe > test`) |
| `status` | `todo`, `done` or `dropped` |
| `note` | For `done`, the Rust test that covers the behaviour; for `dropped`, why |

A test is **done** when a Rust test checks the same behaviour. The Rust test does not have to
match the HackDesk test one to one; one Rust test may cover several rows. Put its name in `note`,
for example `crates/vault: renaming_keeps_the_note_id`.

A test is **dropped** when it checks something the native app does not have, such as Electron
IPC or a React hook. Whole areas can be dropped in `areas.txt`; single tests by hand, with a reason.

### Updating it

Edit `status` and `note` by hand as behaviour is ported. To pick up tests added to HackDesk since
the last run, point the script at a HackDesk checkout:

```sh
cargo xtask ledger ../hackdesk
```

It adds new tests, removes deleted ones, keeps your `status` and `note` for the rest, and refreshes
the table below. It fails if a test file matches no area, so add a pattern to `areas.txt` first.

## Status

<!-- ledger:start -->
From HackDesk `41fc9c0`.

| Area | E2E tests | Unit tests | Done | Dropped | To do |
|---|--:|--:|--:|--:|--:|
| editor-input | 4 | 131 | 44 | 0 | 91 |
| editor-ai | 5 | 82 | 0 | 0 | 87 |
| dictation | 3 | 17 | 0 | 0 | 20 |
| editor-preview | 3 | 138 | 65 | 3 | 73 |
| slides-and-books | 4 | 37 | 0 | 0 | 41 |
| hackmd-account-and-api | 3 | 140 | 70 | 10 | 63 |
| saving-and-recovery | 25 | 94 | 0 | 0 | 119 |
| local-vault | 7 | 120 | 54 | 0 | 73 |
| search | 2 | 41 | 39 | 0 | 4 |
| note-actions | 0 | 132 | 0 | 0 | 132 |
| trash-and-versions | 5 | 37 | 0 | 0 | 42 |
| links-templates-comments | 5 | 33 | 7 | 0 | 31 |
| agent-bridge | 2 | 90 | 0 | 0 | 92 |
| quick-capture | 3 | 26 | 0 | 0 | 29 |
| settings-and-appearance | 3 | 200 | 78 | 1 | 124 |
| app-and-os | 6 | 116 | 0 | 0 | 122 |
| navigation-and-shortcuts | 2 | 352 | 0 | 0 | 354 |
| tabs-panes-windows | 55 | 529 | 0 | 0 | 584 |
| electron-plumbing | 1 | 88 | 0 | 89 | 0 |
| react-primitives | 0 | 35 | 0 | 35 | 0 |
| js-build-and-release | 0 | 54 | 0 | 54 | 0 |
| **Total** | 138 | 2492 | 357 | 192 | 2081 |
<!-- ledger:end -->

## Where each area goes

The app becomes a Cargo workspace of small crates. Everything except `app` works without a window,
so most behaviour can be ported and tested before there is any UI for it.

| Crate | What it holds | Areas |
|---|---|---|
| `markdown` | Markdown analysis, HackMD syntax, the source↔display map | editor-preview, slides-and-books (parsing) |
| `document` | Text, selection, undo, completions, editor modes | editor-input |
| `settings` | The settings file, defaults, recovery from a damaged file | settings-and-appearance |
| `vault` | Local Vault notes and folders on disk, drafts and their recovery | local-vault, saving-and-recovery, note-actions, trash-and-versions, links-templates-comments |
| `hackmd` | The HackMD API, accounts, token storage, offline cache, conflict checks | hackmd-account-and-api, saving-and-recovery |
| `search` | The note index, text search, links between notes, the HackMD disk cache, fuzzy matching | search, links-templates-comments (note links) |
| `ai` | AI providers (Claude CLI, Codex) and inline edits | editor-ai |
| `agent-bridge` | The local server agents use to read notes and propose edits | agent-bridge |
| `app` | GPUI views, windows, menus, shortcuts, OS integration | tabs-panes-windows, navigation-and-shortcuts, quick-capture, app-and-os, dictation, and the UI side of every other area |

The prototype's document, Markdown analysis and display map now live in `crates/document` and
`crates/markdown`; the root crate keeps the GPUI editor.

## Order

1. **`settings`, `vault`, `hackmd`, `search`.** They hold the user's data, have the most
   unit tests that port directly, and need no UI. Saving and recovery (`saving-and-recovery`) are
   the riskiest behaviour in the app, so they come early.
2. **`markdown` and `document`**, growing the prototype editor to cover `editor-preview` and
   `editor-input`, including the editor modes (see FINDINGS.md, D).
3. **`app`**: the workbench (sidebar, tabs, panes, dialogs, shortcuts), then quick capture and
   OS integration. Most E2E tests land here, as headless GPUI tests where possible.
4. **`ai`, `agent-bridge`, dictation, slides** (slides in a web view; see FINDINGS.md, A').

Within an area, port the E2E tests' behaviour first: they describe what a user sees, and the
unit tests under them often test one way of building it.

## Known differences

- **`app` (first outline)**
  - `cargo run -- <folder>` opens the workbench over a Local Vault folder: sidebar tree, tabs,
    editor and status line.
  - Notes save on Save and when their tab closes. HackDesk's autosave, drafts and the prompt for
    a note changed on disk are not ported yet: such a save is refused and the tab stays open.
  - The folder is read on the main thread, and is not watched for changes yet.
  - Quick Open (Cmd-P) and the command palette (Cmd-K, Cmd-Shift-P) rank with the ported fuzzy
    search. Recent notes, Note Finder, matched-letter highlights and most commands are not ported
    yet. The search box reads key presses, so it has no IME, cursor or selection yet.
  - `cargo run` reads HackDesk's own settings file (`~/.hackdesk/settings.json`; set
    `HACKDESK_RS_HOME` to use another folder) and opens its Local Vault folder. The settings
    dialog (Cmd-,) lists HackDesk's pages; General (window title), Editor (mode), Appearance
    (theme mode) and Vault (open, add, forget folders) work. The theme mode switches between a
    light and a dark palette (HackMD Neo's dark tokens; System follows the OS); presets, custom
    colours and typography are not applied yet. Editor modes are saved but not applied yet. Each change saves at once, as in HackDesk; the title saves on every key rather
    than after a pause. Tokens are not supported yet: the keyring reads as unavailable.
  - The Note Finder at the top of the sidebar (`/` from the sidebar, or Focus Note Finder) finds
    notes by title, folder and text, with HackDesk's ordering and snippets. The note index is
    kept in `~/.hackdesk/cache/notes-rs.sqlite`, not HackDesk's `notes.sqlite`, while this is a
    prototype. It searches on every key, on the main thread, where HackDesk waits 150 ms and asks
    its main process. The finder's filters, sort modes, folder scope and batched list are not
    ported yet.
  - Note actions: New Note (Cmd-N) makes "Untitled" in the open note's folder; Rename Note,
    Move Note to Folder… and Delete Note act on the open note from the command palette. Rename
    and move save the tab first and name its revision; delete asks, then uses the system trash.
    HackDesk renames from the note's title field and starts a new note as an unsaved draft; here
    rename uses a dialog and a new note is a file at once. The sidebar's context menu, drag and
    drop, and folder actions are not ported yet.
  - HackMD workspaces: the token comes from `HACKMD_API_TOKEN` or hackmd-cli's
    `~/.hackmd/config.json`, read at start and never saved. HackDesk's own token is encrypted
    with the system keyring, which is not ported, so it is not read. Settings › HackMD shows the
    token's source and the signed-in user. Switch Workspace… (Cmd-Shift-O) is a palette list of
    Local Vault, My Workspace and the teams, where HackDesk has a switcher in the sidebar. A
    HackMD workspace lists its notes flat (no folders), opens them, and saves on Save and when
    the tab closes. A save first checks the note's ETag and is refused if the note changed on
    HackMD. When HackMD accepts a save without sending the note back, the note is read again
    for its new ETag. History, folders, Quick Open, the Note
    Finder, note actions, comments, sharing and offline drafts are not ported for HackMD yet.

Places where a ported crate does not do exactly what HackDesk does, and why.

- **`vault`**
  - Folder names sort with a lowercase compare. HackDesk uses `localeCompare`, so a few
    accented or non-Latin names may sort differently.
  - The folder walk runs on one thread; note reads still run 16 at a time, as in HackDesk.
  - The crate does not log failed background scans. The watcher passes each scan result to its
    caller, which decides what to show or log.
- **`hackmd`**
  - The client is async and tied to no runtime. A request is cancelled by dropping its future,
    which replaces `AbortSignal` and the per-window request ids.
  - Every transport failure counts as a network failure, so reads retry it. HackDesk retries only
    `fetch`'s `TypeError` and passes other errors through; `fetch` throws `TypeError` for network
    failures, so the two match in practice.
  - Personal and team calls share one method that takes `team: Option<&str>`. Team paths are
    trimmed for writes as well as reads.
  - An ISO time without a zone reads as UTC; JavaScript reads it as local time. HackMD sends `Z`.
  - Not ported yet: the OpenAPI contract check (an xtask later). The disk cache under the
    fallback values is `search`'s `HackmdOfflineCache`, given to the service through `Durable`.
- **`search`**
  - The note store is SQLite with an FTS5 trigram index, as in HackDesk, through `rusqlite` with
    SQLite built in. The schema is the same, so the file format matches.
  - Vault updates run in order on the index's own thread instead of a promise queue. Reads lock
    the store, and a vault is indexed in batches of 200 so searches can run between them.
  - A read that fails is logged and answers empty, as when there is no store. HackDesk passes
    the error to the window.
  - Snippet, passage and chunk lengths count characters; JavaScript counts UTF-16 units, so text
    with emoji may cut a little later.
  - Fuzzy matching computes Fuse.js's score with an edit distance instead of Fuse's Bitap search.
    Both find the query inside a field with up to 35% typos and weigh fields the same way. Fuse's
    rule that a fuzzy match needs two matching letters in a row is not copied.
  - In note links, code fences and the "not an image" check are plain code. HackDesk uses a
    back-reference and a look-behind there, which Rust's `regex` crate does not support.
  - Not ported yet: the `useNoteTextSearch` hook (typing pauses, stale results) and the offline
    search E2E tests, which belong to `app`.
- **`markdown`**
  - HackMD's syntax rules (`hfm`) use `fancy-regex`, which supports the look-behind and
    back-references they need. JavaScript's `\b` and `\w` are written as ASCII classes, which is
    what they mean in JavaScript.
  - Ranges are byte offsets into the line, not UTF-16 offsets.
  - CodeMirror class names are enums: `MarkKind`, `LineKind` and `BlockKind`. Block line numbers
    count from 1, as before.
  - An image is only its source, alt, title and size. Where it sits on the line belongs to the
    editor, which knows the line.
  - Emoji shortcodes come from the `emojis` crate, which uses GitHub's gemoji list like the
    `gemoji` package in HackDesk. The two versions may differ by a few recent names.
  - Code fences, quotes and code lines come from pulldown-cmark instead of CodeMirror's syntax
    tree. Both follow CommonMark.
  - Code language names come from a table generated from `@codemirror/language-data`
    (`xtask/scripts/code-languages.mjs`), so labels match. Highlighting is not ported yet.
  - Image sizes are computed by `image_box` instead of being set on an `<img>` element.
  - The editor draws HackMD's inline marks with HackDesk's theme, except what a run of one
    size cannot show: sub- and superscript and `<small>` are plain text, and `||spoiler||` is
    blacked out rather than blurred. Emoji shortcodes show the emoji away from the cursor.
  - Alerts get a coloured edge and their title; containers get HackDesk's tints, and their
    markers hide away from the block. The alert title takes the accent colour, not the alert's
    own, and the icon before it is not drawn yet.
  - Tables come from pulldown-cmark's GFM tables, as HackDesk's come from the parser's `Table`
    node. The grid draws cells with HackDesk's cell rules (`tables::cell_line`). Columns start
    at their widest cell, at least 8rem, and scale together to the width instead of scrolling
    sideways. Not yet: editing in the grid (a click puts the cursor in the source instead),
    and a link's open button.
  - `analyze_cached` keeps each line's HackMD decorations by line text, like
    `hfm-document-index.ts`, so an edit recognizes only the lines it changed.
- **`document`**
  - Completions are plain data: a source returns options, and each option works out its edit
    from the document when it is chosen. The editor draws the list and calls `apply`.
  - Filtering ranks a prefix, then a substring, then the letters in order, and keeps a source's
    listed order among equal matches. CodeMirror's fuzzy score is not copied, so the order of
    looser matches can differ.
  - The host gives the local time for `[time=]`; the colour for `[color=]` is picked with the
    standard library's random hash keys.
  - A pasted URL's formats come from `paste_formats`. Watching for the paste, the one-second
    window and reading the page title belong to the editor.
  - Bracket pairing follows CodeMirror's `closeBrackets` with HackDesk's brackets, except the two
    rules that read the syntax tree: pairing a mark typed where a syntax node starts, and not
    pairing a quote inside a string. A same-character mark pairs between non-word characters.
  - Undo forgets which closers were added; CodeMirror maps them through the undo.
  - The GPUI editor's menu (`src/completion.rs`) uses CodeMirror's default keys: Ctrl-Space
    (and Alt-` on macOS) opens it, Up and Down move, Enter applies, Escape closes. Page Up and
    Page Down are not bound. The menu shows eight rows around the pick instead of scrolling.
  - Paste formats are not wired into the editor yet.
  - Not ported yet: the editor's own tests (most of `MarkdownEditor.test.tsx`: widgets, editor
    modes, search, the active line), rich previews (math, Mermaid, CSV), syntax highlighting and
    local image URLs. They need the GPUI editor and come with it.
