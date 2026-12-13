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
| editor-input | 4 | 131 | 0 | 0 | 135 |
| editor-ai | 5 | 82 | 0 | 0 | 87 |
| dictation | 3 | 17 | 0 | 0 | 20 |
| editor-preview | 3 | 138 | 0 | 0 | 141 |
| slides-and-books | 4 | 37 | 0 | 0 | 41 |
| hackmd-account-and-api | 3 | 140 | 70 | 10 | 63 |
| saving-and-recovery | 25 | 94 | 0 | 0 | 119 |
| local-vault | 7 | 120 | 54 | 0 | 73 |
| search | 2 | 41 | 0 | 0 | 43 |
| note-actions | 0 | 132 | 0 | 0 | 132 |
| trash-and-versions | 5 | 37 | 0 | 0 | 42 |
| links-templates-comments | 5 | 33 | 0 | 0 | 38 |
| agent-bridge | 2 | 90 | 0 | 0 | 92 |
| quick-capture | 3 | 26 | 0 | 0 | 29 |
| settings-and-appearance | 3 | 200 | 78 | 1 | 124 |
| app-and-os | 6 | 116 | 0 | 0 | 122 |
| navigation-and-shortcuts | 2 | 352 | 0 | 0 | 354 |
| tabs-panes-windows | 55 | 529 | 0 | 0 | 584 |
| electron-plumbing | 1 | 88 | 0 | 89 | 0 |
| react-primitives | 0 | 35 | 0 | 35 | 0 |
| js-build-and-release | 0 | 54 | 0 | 54 | 0 |
| **Total** | 138 | 2492 | 202 | 189 | 2239 |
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
| `search` | The note index and text search | search |
| `ai` | AI providers (Claude CLI, Codex) and inline edits | editor-ai |
| `agent-bridge` | The local server agents use to read notes and propose edits | agent-bridge |
| `app` | GPUI views, windows, menus, shortcuts, OS integration | tabs-panes-windows, navigation-and-shortcuts, quick-capture, app-and-os, dictation, and the UI side of every other area |

The prototype's `src/document.rs`, `src/markdown.rs` and `src/display.rs` become the start of
`document` and `markdown`.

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
  - Not ported yet: the OpenAPI contract check (an xtask later) and the disk cache under the
    fallback values (with `search`, through the `Durable` trait).
