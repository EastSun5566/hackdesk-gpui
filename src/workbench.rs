//! The workbench: one window's sidebar, tabs and editors over a Local Vault folder.
//!
//! An outline of HackDesk's `ElectronHomeWorkspace`:
//! - The sidebar lists the folder as a tree (HackDesk's `FolderNavigator`): folders first, then
//!   notes, each sorted by name. Clicking a folder opens or closes it; clicking a note opens it.
//! - The tab bar holds the open notes (`DocumentTabs`). A note opens once; opening it again
//!   switches to its tab.
//! - The status line shows the note's path and whether it is saved.
//! - Cmd-P opens Quick Open and Cmd-K the command palette (see [`crate::palette`]).
//!
//! Notes are read and saved through `VaultService`. A save names the revision the note was read
//! at, so a file changed outside the app is not overwritten.

use crate::editor::{Editor, EditorEvent, Theme};
use crate::palette::{Command, Mode, Palette, PaletteEvent, Target};
use crate::vault::{Configured, Revision, Snapshot, VaultService, compare_names};
use gpui::{
    App, Context, CursorStyle, Entity, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, Render,
    SharedString, Subscription, Window, actions, deferred, div, prelude::*, px, rgb,
};
use std::collections::HashSet;
use std::path::PathBuf;

actions!(workbench, [CloseTab, NextTab, PreviousTab, QuickOpen, CommandPalette]);

/// The workbench's key bindings.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Workbench");
    let mac = cfg!(target_os = "macos");
    let secondary = |mac_keys: &'static str, keys: &'static str| if mac { mac_keys } else { keys };
    cx.bind_keys([
        KeyBinding::new(secondary("cmd-w", "ctrl-w"), CloseTab, context),
        KeyBinding::new(secondary("cmd-p", "ctrl-p"), QuickOpen, context),
        KeyBinding::new(secondary("cmd-k", "ctrl-k"), CommandPalette, context),
        KeyBinding::new(secondary("cmd-shift-p", "ctrl-shift-p"), CommandPalette, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
    ]);
}

type FolderSource = Box<dyn Fn() -> crate::vault::Result<Configured> + Send + Sync>;

/// An open note.
pub struct Tab {
    pub note_id: String,
    pub title: String,
    pub relative_path: String,
    pub editor: Entity<Editor>,
    /// The note's file as last read or saved; a save is refused if the file changed since.
    revision: Revision,
    _events: Subscription,
}

/// A row of the sidebar tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub label: String,
    pub kind: RowKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A folder, by relative path, and whether it is open.
    Folder { path: String, open: bool },
    /// A note, by id.
    Note { id: String },
}

pub struct Workbench {
    focus_handle: FocusHandle,
    vault: VaultService<FolderSource>,
    root: PathBuf,
    snapshot: Option<Snapshot>,
    /// Open folders, by relative path.
    open_folders: HashSet<String>,
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    /// The last error, shown in the status line.
    status: Option<String>,
    /// Quick Open or the command palette, while it is open.
    palette: Option<(Entity<Palette>, Subscription)>,
}

impl Workbench {
    /// A workbench over the Local Vault folder `root`.
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let folder = root.clone();
        let source: FolderSource =
            Box::new(move || Ok(Configured { active: Some(folder.clone()), all: vec![folder.clone()] }));
        let mut workbench = Self {
            focus_handle: cx.focus_handle(),
            vault: VaultService::new(source),
            root,
            snapshot: None,
            open_folders: HashSet::new(),
            tabs: Vec::new(),
            active: None,
            status: None,
            palette: None,
        };
        workbench.rescan();
        workbench
    }

    fn rescan(&mut self) {
        match self.vault.scan(&self.root) {
            Ok(snapshot) => self.snapshot = Some(snapshot),
            Err(e) => self.status = Some(format!("Cannot read the folder: {e}")),
        }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// The sidebar's rows, top to bottom: inside each folder, folders first, then notes.
    pub fn rows(&self) -> Vec<Row> {
        let Some(snapshot) = &self.snapshot else { return Vec::new() };
        let mut rows = Vec::new();
        self.push_rows(snapshot, None, 0, &mut rows);
        rows
    }

    fn push_rows(&self, snapshot: &Snapshot, parent: Option<&str>, depth: usize, rows: &mut Vec<Row>) {
        let mut folders: Vec<_> =
            snapshot.folders.iter().filter(|f| f.parent_path.as_deref() == parent).collect();
        folders.sort_by(|a, b| compare_names(&a.name, &b.name));
        for folder in folders {
            let open = self.open_folders.contains(&folder.relative_path);
            rows.push(Row {
                depth,
                label: folder.name.clone(),
                kind: RowKind::Folder { path: folder.relative_path.clone(), open },
            });
            if open {
                self.push_rows(snapshot, Some(&folder.relative_path), depth + 1, rows);
            }
        }
        let mut notes: Vec<_> =
            snapshot.notes.iter().filter(|n| n.parent_path.as_deref() == parent).collect();
        notes.sort_by(|a, b| compare_names(&a.title, &b.title));
        for note in notes {
            rows.push(Row { depth, label: note.title.clone(), kind: RowKind::Note { id: note.id.clone() } });
        }
    }

    pub fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.open_folders.remove(path) {
            self.open_folders.insert(path.to_owned());
        }
        cx.notify();
    }

    /// Opens a note in a tab, or switches to its tab, and focuses its editor.
    pub fn open_note(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.note_id == note_id) {
            return self.activate(i, window, cx);
        }
        let document = match self.vault.read_note(note_id) {
            Ok(document) => document,
            Err(e) => {
                self.status = Some(format!("Cannot open the note: {e}"));
                return cx.notify();
            }
        };
        let editor = cx.new(|cx| Editor::new(document.content, None, cx));
        let id = document.note.id.clone();
        let events = cx.subscribe_in(&editor, window, move |this, _, event, window, cx| match event {
            EditorEvent::Save => this.save(&id, window, cx),
            EditorEvent::Changed => cx.notify(),
        });
        self.tabs.push(Tab {
            note_id: document.note.id,
            title: document.note.title,
            relative_path: document.note.relative_path,
            editor,
            revision: document.note.revision,
            _events: events,
        });
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(index);
        if let Some(tab) = self.tabs.get(index) {
            window.focus(&tab.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Saves a tab's text over the revision it was read at.
    pub fn save(&mut self, note_id: &str, _: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.note_id == note_id) else { return };
        let text = tab.editor.read(cx).doc.text.clone();
        match self.vault.write_note(note_id, &text, None, &tab.revision) {
            Ok(changed) => {
                tab.revision = changed.value.note.revision;
                tab.editor.update(cx, |editor, cx| editor.mark_saved(cx));
                self.snapshot = Some(changed.snapshot);
                self.status = None;
            }
            Err(e) => self.status = Some(format!("Not saved: {e}")),
        }
        cx.notify();
    }

    /// Closes a tab, saving it first if it has changes. A tab that cannot be saved stays open.
    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else { return };
        if tab.editor.read(cx).is_dirty() {
            let id = tab.note_id.clone();
            self.save(&id, window, cx);
            if self.tabs[index].editor.read(cx).is_dirty() {
                return;
            }
        }
        self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > index || a == self.tabs.len() => Some(a - 1),
            other => other,
        };
        match self.active {
            Some(a) => self.activate(a, window, cx),
            None => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    fn close_active(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(active) = self.active {
            self.close_tab(active, window, cx);
        }
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle(1, window, cx);
    }

    fn previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle(-1, window, cx);
    }

    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(active), len) = (self.active, self.tabs.len() as isize) else { return };
        self.activate((active as isize + step).rem_euclid(len) as usize, window, cx);
    }

    /// The open palette, if any.
    pub fn palette(&self) -> Option<&Entity<Palette>> {
        self.palette.as_ref().map(|(p, _)| p)
    }

    /// Opens Quick Open or the command palette, and focuses its search box.
    pub fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let palette = cx.new(|cx| Palette::new(mode, snapshot, cx));
        let events = cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            this.close_palette(window, cx);
            if let PaletteEvent::Chose(target) = event {
                this.run(target, window, cx);
            }
        });
        window.focus(&palette.focus_handle(cx), cx);
        self.palette = Some((palette, events));
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        match self.active_tab() {
            Some(tab) => window.focus(&tab.editor.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    /// Opens or runs what was chosen in the palette.
    fn run(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Note(id) => self.open_note(id, window, cx),
            Target::Folder(path) => self.reveal_folder(path, cx),
            Target::Command(Command::QuickOpen) => self.open_palette(Mode::QuickOpen, window, cx),
            Target::Command(Command::Save) => {
                if let Some(id) = self.active_tab().map(|t| t.note_id.clone()) {
                    self.save(&id, window, cx);
                }
            }
            Target::Command(Command::CloseTab) => self.close_active(&CloseTab, window, cx),
            Target::Command(Command::NextTab) => self.cycle(1, window, cx),
            Target::Command(Command::PreviousTab) => self.cycle(-1, window, cx),
        }
    }

    /// Opens a folder and the folders around it in the sidebar.
    pub fn reveal_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut end = 0;
        for part in path.split('/') {
            end += part.len();
            self.open_folders.insert(path[..end].to_owned());
            end += 1;
        }
        cx.notify();
    }

    fn quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::QuickOpen, window, cx);
    }

    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::Commands, window, cx);
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.root.file_name().map_or("Local Vault".into(), |n| n.to_string_lossy().into_owned());
        let active_id = self.active_tab().map(|t| t.note_id.clone());
        let rows = self.rows().into_iter().enumerate().map(|(i, row)| {
            let selected = matches!(&row.kind, RowKind::Note { id } if Some(id) == active_id.as_ref());
            let glyph = match &row.kind {
                RowKind::Folder { open: true, .. } => "▾ ",
                RowKind::Folder { open: false, .. } => "▸ ",
                RowKind::Note { .. } => "",
            };
            let kind = row.kind.clone();
            div()
                .id(("row", i))
                .flex()
                .pl(px(12. + 14. * row.depth as f32 + if glyph.is_empty() { 14. } else { 0. }))
                .pr(px(8.))
                .py(px(3.))
                .rounded(px(4.))
                .when(selected, |d| d.bg(Theme::selection()))
                .hover(|d| d.bg(rgb(0xeceef1)))
                .child(SharedString::from(format!("{glyph}{}", row.label)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| match &kind {
                        RowKind::Folder { path, .. } => this.toggle_folder(path, cx),
                        RowKind::Note { id } => this.open_note(id, window, cx),
                    }),
                )
        });
        div()
            .id("sidebar")
            .flex()
            .flex_col()
            .w(px(260.))
            .h_full()
            .flex_none()
            .bg(rgb(0xf6f7f9))
            .border_r_1()
            .border_color(Theme::quote_bar())
            .p(px(8.))
            .gap(px(1.))
            .overflow_y_scroll()
            .text_size(px(14.))
            .text_color(Theme::text())
            .child(div().px(px(8.)).py(px(6.)).text_color(Theme::muted()).child(SharedString::from(name)))
            .children(rows)
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.tabs.iter().enumerate().map(|(i, tab)| {
            let active = self.active == Some(i);
            let dirty = tab.editor.read(cx).is_dirty();
            div()
                .id(("tab", i))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .h_full()
                .border_r_1()
                .border_color(Theme::quote_bar())
                .when(active, |d| d.bg(Theme::background()))
                .when(!active, |d| d.text_color(Theme::muted()))
                .child(SharedString::from(format!("{}{}", if dirty { "• " } else { "" }, tab.title)))
                .child(
                    div()
                        .id(("close", i))
                        .px(px(4.))
                        .rounded(px(3.))
                        .hover(|d| d.bg(rgb(0xe3e5e8)))
                        .child("×")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(i, window, cx);
                            }),
                        ),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.activate(i, window, cx)),
                )
        });
        div()
            .id("tabs")
            .flex()
            .flex_none()
            .h(px(36.))
            .bg(rgb(0xf6f7f9))
            .border_b_1()
            .border_color(Theme::quote_bar())
            .text_size(px(13.))
            .text_color(Theme::text())
            .overflow_x_scroll()
            .children(tabs)
    }

    fn render_status(&self, cx: &App) -> impl IntoElement {
        let text = match (&self.status, self.active_tab()) {
            (Some(error), _) => error.clone(),
            (None, Some(tab)) => {
                let state = if tab.editor.read(cx).is_dirty() { "Edited" } else { "Saved" };
                format!("{} · {state}", tab.relative_path)
            }
            (None, None) => String::new(),
        };
        div()
            .flex_none()
            .h(px(24.))
            .px(px(12.))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(Theme::quote_bar())
            .bg(rgb(0xf6f7f9))
            .text_size(px(12.))
            .text_color(if self.status.is_some() { Theme::error() } else { Theme::muted() })
            .child(SharedString::from(text))
    }
}

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.active_tab() {
            Some(tab) => format!("{}{}", if tab.editor.read(cx).is_dirty() { "• " } else { "" }, tab.title),
            None => "HackDesk".into(),
        };
        window.set_window_title(&title);
        let main = match self.active_tab() {
            Some(tab) => div().flex_1().min_h_0().child(tab.editor.clone()).into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(Theme::muted())
                .child("Open a note from the sidebar")
                .into_any_element(),
        };
        div()
            .id("workbench")
            .key_context("Workbench")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::close_active))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::quick_open))
            .on_action(cx.listener(Self::command_palette))
            .relative()
            .size_full()
            .flex()
            .bg(Theme::background())
            .font_family(Theme::sans())
            .cursor(CursorStyle::Arrow)
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_tabs(cx))
                    .child(main)
                    .child(self.render_status(cx)),
            )
            .when_some(self.palette().cloned(), |d, palette| {
                d.child(
                    deferred(
                        div()
                            .absolute()
                            .size_full()
                            .flex()
                            .justify_center()
                            .items_start()
                            .pt(px(80.))
                            .bg(gpui::hsla(0., 0., 0., 0.12))
                            .child(palette)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                            ),
                    )
                    .with_priority(1),
                )
            })
    }
}
