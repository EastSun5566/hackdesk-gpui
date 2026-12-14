//! The workbench: one window's sidebar, tabs and editors over a Local Vault folder.
//!
//! An outline of HackDesk's `ElectronHomeWorkspace`:
//! - The sidebar lists the folder as a tree (HackDesk's `FolderNavigator`): folders first, then
//!   notes, each sorted by name. Clicking a folder opens or closes it; clicking a note opens it.
//! - The tab bar holds the open notes (`DocumentTabs`). A note opens once; opening it again
//!   switches to its tab.
//! - The status line shows the note's path and whether it is saved.
//! - Cmd-P opens Quick Open and Cmd-K the command palette (see [`crate::palette`]).
//! - The Note Finder at the top of the sidebar (`/` from the sidebar) finds notes by title, folder
//!   and text (see [`crate::finder`]). The text is searched in the note index, which is updated
//!   after each scan of the folder and each save.
//! - Cmd-N makes a new note; the command palette also renames, moves and deletes the open note
//!   (see [`notes`]).
//! - Cmd-, opens the settings (see [`crate::settings_dialog`]). The folder shown is the Local Vault
//!   folder the settings open, unless the app was started with a folder.
//! - Cmd-Shift-O switches to My Workspace or a team on HackMD, and back (see [`hackmd`]).
//!
//! Notes are read and saved through `VaultService`. A save names the revision the note was read
//! at, so a file changed outside the app is not overwritten.

mod hackmd;
mod notes;

pub use hackmd::{CHANGED_ON_HACKMD, LOCAL_ONLY};

use crate::dialog::Dialog;
use crate::editor::{Editor, EditorEvent};
use crate::finder::{self, FinderResult};
use crate::hackmd::{Account, Note as HackmdNote, Team, User, Workspace};
use crate::palette::{Command, Mode, Palette, PaletteEvent, Target};
use crate::search::{NoteIndex, NoteIndexOptions, ReadNotes, Scope};
use crate::settings::{AppSettings, ThemeMode, Update};
use crate::settings_dialog::{HackmdAccount, SettingsDialog, SettingsDialogEvent};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme::{self, ActiveTheme, Theme};
use crate::ui;
use crate::vault::{Configured, Revision, Snapshot, VaultService, compare_names};
use gpui::{
    App, Context, CursorStyle, Entity, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, Render,
    SharedString, StyledText, Subscription, Task, Window, actions, div, prelude::*, px,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

actions!(
    workbench,
    [
        CloseTab,
        NextTab,
        PreviousTab,
        QuickOpen,
        CommandPalette,
        OpenSettings,
        FocusNoteFinder,
        FinderNext,
        FinderPrevious,
        FinderOpen,
        FinderLeave,
        NewNote,
        SwitchWorkspace,
    ]
);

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
        KeyBinding::new(secondary("cmd-,", "ctrl-,"), OpenSettings, context),
        KeyBinding::new(secondary("cmd-n", "ctrl-n"), NewNote, context),
        KeyBinding::new(secondary("cmd-shift-o", "ctrl-shift-o"), SwitchWorkspace, context),
        // Only from the sidebar, so `/` still types in a note, as in HackDesk.
        KeyBinding::new("/", FocusNoteFinder, Some("Sidebar")),
        KeyBinding::new("down", FinderNext, Some("NoteFinder")),
        KeyBinding::new("up", FinderPrevious, Some("NoteFinder")),
        KeyBinding::new("enter", FinderOpen, Some("NoteFinder")),
        KeyBinding::new("escape", FinderLeave, Some("NoteFinder")),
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
    source: Source,
    _events: Subscription,
}

/// Where a tab's note is saved.
enum Source {
    /// A Local Vault file, at the revision last read or saved; a save is refused if the file
    /// changed since.
    Local(Revision),
    Hackmd(hackmd::Remote),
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
    /// The folders `vault` may open: the settings' folders, and the one the app started with.
    folders: Arc<RwLock<Configured>>,
    /// The folder the app was started with, until another one is opened from the settings.
    started_with: Option<PathBuf>,
    /// The folder shown, if any.
    root: Option<PathBuf>,
    settings: Option<AppSettings>,
    snapshot: Option<Snapshot>,
    /// Open folders, by relative path.
    open_folders: HashSet<String>,
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    /// The last error, shown in the status line.
    status: Option<String>,
    /// Quick Open or the command palette, while it is open.
    palette: Option<(Entity<Palette>, Subscription)>,
    settings_dialog: Option<(Entity<SettingsDialog>, Subscription)>,
    /// The full-text index of the folder's notes; `None` without a settings folder to keep it in.
    index: Option<NoteIndex>,
    /// The index update in progress.
    indexing: Option<Task<()>>,
    finder: Entity<TextField>,
    _finder_events: Subscription,
    /// Notes whose text matched the finder's query: note id → snippet.
    text_matches: HashMap<String, String>,
    pub finder_results: Vec<FinderResult>,
    pub finder_selected: usize,
    /// A rename or delete dialog, while it is open.
    dialog: Option<(Entity<Dialog>, Subscription)>,
    trash: notes::Trash,
    account: Option<Account>,
    user: Option<User>,
    teams: Vec<Team>,
    /// Reading the account's user and teams.
    account_task: Option<Task<()>>,
    workspace: Workspace,
    /// The notes of the HackMD workspace shown.
    hackmd_notes: Vec<HackmdNote>,
    /// Reading a HackMD workspace's notes, or a note.
    loading: Option<Task<()>>,
    /// Watches the OS's light or dark appearance, for the System theme mode.
    _appearance: Option<Subscription>,
}

impl Workbench {
    /// A workbench with the settings in `home`, over the folder they open, or over `folder` if
    /// given. A folder given is opened for this run only; it is not added to the settings.
    pub fn new(home: &Path, folder: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let (settings, status) = match AppSettings::open(home) {
            Ok(settings) => (Some(settings), None),
            Err(e) => (None, Some(format!("Cannot read the settings: {e}"))),
        };
        let folders = Arc::new(RwLock::new(Configured::default()));
        let shared = folders.clone();
        let source: FolderSource = Box::new(move || Ok(shared.read().expect("folder list lock").clone()));
        let index = Self::open_index(home, folders.clone());
        let finder = cx.new(|cx| TextField::new("", "Search notes", cx));
        let finder_events =
            cx.subscribe(&finder, |this, _, TextFieldEvent::Changed, cx| this.refresh_finder(cx));
        let mut workbench = Self {
            focus_handle: cx.focus_handle(),
            vault: VaultService::new(source),
            folders,
            started_with: folder,
            root: None,
            settings,
            snapshot: None,
            open_folders: HashSet::new(),
            tabs: Vec::new(),
            active: None,
            status,
            palette: None,
            settings_dialog: None,
            index,
            indexing: None,
            finder,
            _finder_events: finder_events,
            text_matches: HashMap::new(),
            finder_results: Vec::new(),
            finder_selected: 0,
            dialog: None,
            trash: notes::system_trash(),
            account: None,
            user: None,
            teams: Vec::new(),
            account_task: None,
            workspace: Workspace::Local,
            hackmd_notes: Vec::new(),
            loading: None,
            _appearance: None,
        };
        theme::apply(workbench.theme_mode(), cx);
        workbench.root = workbench.update_folders();
        workbench.rescan(cx);
        workbench
    }

    /// The note index, in its own file next to HackDesk's (`~/.hackdesk/cache`), so the two apps
    /// never share one while this port is a prototype.
    fn open_index(home: &Path, folders: Arc<RwLock<Configured>>) -> Option<NoteIndex> {
        let reader: FolderSource = Box::new(move || Ok(folders.read().expect("folder list lock").clone()));
        let reader = VaultService::new(reader);
        let read_notes: Arc<ReadNotes> = Arc::new(move |snapshot, notes| {
            reader.read_notes_for_index(snapshot, notes).map_err(|e| e.to_string())
        });
        Some(NoteIndex::new(NoteIndexOptions {
            path: home.join(".hackdesk").join("cache").join("notes-rs.sqlite"),
            read_notes,
            keep_hackmd_notes: false,
            log: Arc::new(|message: &str| eprintln!("{message}")),
        }))
    }

    /// Brings the index up to date with the snapshot, then searches again.
    fn reindex(&mut self, cx: &mut Context<Self>) {
        let (Some(index), Some(snapshot)) = (&self.index, &self.snapshot) else { return };
        let done = index.index_vault(snapshot.clone());
        self.indexing = Some(cx.spawn(async move |this, cx| {
            done.await;
            this.update(cx, |this, cx| {
                this.indexing = None;
                this.refresh_finder(cx);
            })
            .ok();
        }));
    }

    /// Whether the index is being updated.
    pub fn is_indexing(&self) -> bool {
        self.indexing.is_some()
    }

    /// The finder's search box.
    pub fn finder(&self) -> &Entity<TextField> {
        &self.finder
    }

    /// Finds the notes that match the finder's query.
    fn refresh_finder(&mut self, cx: &mut Context<Self>) {
        let query = self.finder.read(cx).text().trim().to_owned();
        self.text_matches.clear();
        if let (Some(index), Some(snapshot)) = (&self.index, &self.snapshot)
            && !query.is_empty()
        {
            let scope = Scope::Local { vault_id: snapshot.vault_id.clone() };
            let found = index.search(&query, &scope, None);
            self.text_matches = found.matches.into_iter().map(|m| (m.note_id, m.snippet)).collect();
        }
        self.finder_results = self
            .snapshot
            .as_ref()
            .map(|s| finder::results(s, &query, &self.text_matches))
            .unwrap_or_default();
        self.finder_selected = 0;
        cx.notify();
    }

    fn focus_note_finder(&mut self, _: &FocusNoteFinder, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_in_hackmd(cx) {
            return;
        }
        window.focus(&self.finder.focus_handle(cx), cx);
        cx.notify();
    }

    fn finder_next(&mut self, _: &FinderNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step_finder(1, cx);
    }

    fn finder_previous(&mut self, _: &FinderPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step_finder(-1, cx);
    }

    fn step_finder(&mut self, step: isize, cx: &mut Context<Self>) {
        let len = self.finder_results.len() as isize;
        if len > 0 {
            self.finder_selected = (self.finder_selected as isize + step).rem_euclid(len) as usize;
            cx.notify();
        }
    }

    fn finder_open(&mut self, _: &FinderOpen, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(result) = self.finder_results.get(self.finder_selected) {
            let id = result.note_id.clone();
            self.open_note(&id, window, cx);
        }
    }

    /// Clears the finder and goes back to the note, or to the sidebar.
    fn finder_leave(&mut self, _: &FinderLeave, window: &mut Window, cx: &mut Context<Self>) {
        self.finder.update(cx, |field, cx| field.set_text("", cx));
        self.refresh_finder(cx);
        self.focus_content(window, cx);
    }

    /// Tells `vault` which folders it may open, and returns the one to show.
    fn update_folders(&mut self) -> Option<PathBuf> {
        let mut configured =
            self.settings.as_ref().map(|s| Configured::from(&s.saved().local_vault)).unwrap_or_default();
        if let Some(folder) = &self.started_with {
            configured.active = Some(folder.clone());
            configured.all.push(folder.clone());
        }
        let active = configured.active.clone();
        *self.folders.write().expect("folder list lock") = configured;
        active
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        self.snapshot = None;
        if let Some(root) = &self.root {
            match self.vault.scan(root) {
                Ok(snapshot) => self.snapshot = Some(snapshot),
                Err(e) => self.status = Some(format!("Cannot read the folder: {e}")),
            }
        }
        self.refresh_finder(cx);
        self.reindex(cx);
    }

    /// The last error, as the status line shows it.
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// The folder shown, if any.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// The sidebar's rows, top to bottom: inside each folder, folders first, then notes.
    pub fn rows(&self) -> Vec<Row> {
        if self.workspace.is_hackmd() {
            let row = |n: &HackmdNote| Row {
                depth: 0,
                label: n.title.clone(),
                kind: RowKind::Note { id: n.id.clone() },
            };
            return self.hackmd_notes.iter().map(row).collect();
        }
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
        if self.workspace.is_hackmd() {
            return self.open_hackmd_note(note_id, window, cx);
        }
        let document = match self.vault.read_note(note_id) {
            Ok(document) => document,
            Err(e) => {
                self.status = Some(format!("Cannot open the note: {e}"));
                return cx.notify();
            }
        };
        let note = document.note;
        let source = Source::Local(note.revision);
        self.push_tab(note.id, note.title, note.relative_path, document.content, source, window, cx);
    }

    /// Opens a tab with a note's text, and switches to it.
    #[allow(clippy::too_many_arguments)]
    fn push_tab(
        &mut self,
        note_id: String,
        title: String,
        relative_path: String,
        content: String,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| Editor::new(content, None, cx));
        let id = note_id.clone();
        let events = cx.subscribe_in(&editor, window, move |this, _, event, window, cx| match event {
            EditorEvent::Save => this.save(&id, window, cx),
            EditorEvent::Changed => cx.notify(),
        });
        self.tabs.push(Tab { note_id, title, relative_path, editor, source, _events: events });
        self.status = None;
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(index);
        if let Some(tab) = self.tabs.get(index) {
            window.focus(&tab.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Saves a tab's text: a Local Vault note over the revision it was read at, a HackMD note in
    /// the background.
    pub fn save(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.note_id == note_id) else { return };
        let tab = &mut self.tabs[index];
        let Source::Local(revision) = &mut tab.source else { return self.save_hackmd(index, window, cx) };
        let text = tab.editor.read(cx).doc.text.clone();
        match self.vault.write_note(note_id, &text, None, revision) {
            Ok(changed) => {
                *revision = changed.value.note.revision;
                tab.editor.update(cx, |editor, cx| editor.mark_saved(cx));
                self.snapshot = Some(changed.snapshot);
                self.status = None;
                self.reindex(cx);
            }
            Err(e) => self.status = Some(format!("Not saved: {e}")),
        }
        cx.notify();
    }

    /// Closes a tab, saving it first if it has changes. A tab that cannot be saved stays open.
    /// A HackMD tab closes once its save succeeds.
    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else { return };
        if let Source::Hackmd(_) = tab.source {
            return self.close_hackmd_tab(index, window, cx);
        }
        if tab.editor.read(cx).is_dirty() {
            let id = tab.note_id.clone();
            self.save(&id, window, cx);
            if self.tabs[index].editor.read(cx).is_dirty() {
                return;
            }
        }
        self.remove_tab(index, window, cx);
    }

    /// Closes a tab without saving it.
    fn remove_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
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
        if matches!(mode, Mode::QuickOpen | Mode::MoveTo) && self.refuse_in_hackmd(cx) {
            return;
        }
        let snapshot = self.snapshot.clone();
        let workspaces = self.workspaces();
        let palette = cx.new(|cx| Palette::new(mode, snapshot, workspaces, cx));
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
        self.focus_content(window, cx);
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
            Target::Command(Command::OpenSettings) => self.open_settings(window, cx),
            Target::Command(Command::FocusNoteFinder) => self.focus_note_finder(&FocusNoteFinder, window, cx),
            Target::Command(Command::NewNote) => self.new_note(window, cx),
            Target::Command(Command::RenameNote) => self.ask_rename(window, cx),
            Target::Command(Command::MoveNote) => self.ask_move(window, cx),
            Target::Command(Command::DeleteNote) => self.ask_delete(window, cx),
            Target::Command(Command::SwitchWorkspace) => self.open_palette(Mode::Workspaces, window, cx),
            Target::Workspace(workspace) => self.switch_workspace(workspace.clone(), window, cx),
            Target::MoveTo(parent) => {
                if let Some(id) = self.active_tab().map(|t| t.note_id.clone()) {
                    self.move_note(&id, parent.as_deref(), window, cx);
                }
            }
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

    /// The window title: the open note, marked if it has changes, or else the title the settings
    /// give the app.
    pub fn title(&self, cx: &App) -> String {
        match self.active_tab() {
            Some(tab) => format!("{}{}", if tab.editor.read(cx).is_dirty() { "• " } else { "" }, tab.title),
            None => self.settings.as_ref().map_or("HackDesk".into(), |s| s.saved().title.clone()),
        }
    }

    /// The open rename or delete dialog, if any.
    pub fn dialog(&self) -> Option<&Entity<Dialog>> {
        self.dialog.as_ref().map(|(d, _)| d)
    }

    fn new_note_action(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        self.new_note(window, cx);
    }

    /// The open settings dialog, if any.
    pub fn settings_dialog(&self) -> Option<&Entity<SettingsDialog>> {
        self.settings_dialog.as_ref().map(|(d, _)| d)
    }

    /// Opens the settings dialog.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &self.settings else { return };
        let saved = settings.saved().clone();
        let dialog = cx.new(|cx| SettingsDialog::new(saved, cx));
        let hackmd = self.hackmd_account();
        dialog.update(cx, |dialog, cx| dialog.set_hackmd(hackmd, cx));
        let events = cx.subscribe_in(&dialog, window, |this, dialog, event, window, cx| match event {
            SettingsDialogEvent::Update(update) => this.apply(dialog, (**update).clone(), window, cx),
            SettingsDialogEvent::Close => {
                this.settings_dialog = None;
                this.focus_content(window, cx);
                cx.notify();
            }
        });
        window.focus(&dialog.focus_handle(cx), cx);
        self.palette = None;
        self.settings_dialog = Some((dialog, events));
        cx.notify();
    }

    /// The settings' theme mode: System, Light or Dark.
    fn theme_mode(&self) -> ThemeMode {
        self.settings.as_ref().map(|s| s.saved().appearance.theme).unwrap_or_default()
    }

    /// Follows the OS's appearance in `window` while the theme mode is System.
    pub fn follow_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._appearance =
            Some(cx.observe_window_appearance(window, |this, _, cx| theme::apply(this.theme_mode(), cx)));
    }

    /// Saves a change from the settings dialog, and opens another folder if it chose one.
    fn apply(
        &mut self,
        dialog: &Entity<SettingsDialog>,
        update: Update,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = &mut self.settings else { return };
        let changes_folder = update.vault.is_some();
        match settings.update(update) {
            Ok(saved) => {
                let saved = saved.clone();
                theme::apply(saved.appearance.theme, cx);
                dialog.update(cx, |dialog, cx| dialog.set_settings(saved, cx));
                self.status = None;
            }
            Err(e) => self.status = Some(format!("Settings not saved: {e}")),
        }
        if changes_folder {
            // A folder chosen in the settings replaces the one the app started with.
            self.started_with = None;
            let root = self.update_folders();
            if root != self.root {
                self.show_folder(root, window, cx);
            }
        }
        cx.notify();
    }

    /// Shows another folder. Open tabs are saved and closed first; if one cannot be saved, the
    /// folder stays as it is.
    fn show_folder(&mut self, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        while !self.tabs.is_empty() {
            let count = self.tabs.len();
            self.close_tab(count - 1, window, cx);
            if self.tabs.len() == count {
                return;
            }
        }
        self.root = root;
        self.open_folders.clear();
        self.rescan(cx);
        cx.notify();
    }

    fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab() {
            Some(tab) => window.focus(&tab.editor.focus_handle(cx), cx),
            None => window.focus(&self.focus_handle, cx),
        }
    }

    fn open_settings_action(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    fn quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::QuickOpen, window, cx);
    }

    fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::Commands, window, cx);
    }

    fn switch_workspace_action(&mut self, _: &SwitchWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(Mode::Workspaces, window, cx);
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active?)
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = match &self.workspace {
            Workspace::Local => self
                .root
                .as_ref()
                .and_then(|r| r.file_name())
                .map_or("Local Vault".into(), |n| n.to_string_lossy().into_owned()),
            workspace => workspace.name().to_owned(),
        };
        let hackmd = self.workspace.is_hackmd();
        let active_id = self.active_tab().map(|t| t.note_id.clone());
        let rows = self.rows().into_iter().enumerate().map(|(i, row)| {
            let selected = matches!(&row.kind, RowKind::Note { id } if Some(id) == active_id.as_ref());
            let glyph = match &row.kind {
                RowKind::Folder { open: true, .. } => "▾ ",
                RowKind::Folder { open: false, .. } => "▸ ",
                RowKind::Note { .. } => "",
            };
            let kind = row.kind.clone();
            ui::list_item(("row", i), selected, cx)
                .flex()
                .pl(px(12. + 14. * row.depth as f32 + if glyph.is_empty() { 14. } else { 0. }))
                .pr(px(8.))
                .py(px(3.))
                .child(SharedString::from(format!("{glyph}{}", row.label)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| match &kind {
                        RowKind::Folder { path, .. } => this.toggle_folder(path, cx),
                        RowKind::Note { id } => this.open_note(id, window, cx),
                    }),
                )
                .into_any_element()
        });
        let searching = !self.finder.read(cx).text().trim().is_empty();
        let list: Vec<gpui::AnyElement> =
            if searching { self.render_finder_results(&active_id, cx) } else { rows.collect() };
        let colors = cx.colors().clone();
        div()
            .id("sidebar")
            .key_context("Sidebar")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::focus_note_finder))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .flex()
            .flex_col()
            .w(px(260.))
            .h_full()
            .flex_none()
            .bg(colors.background_muted)
            .border_r_1()
            .border_color(colors.border_default)
            .p(px(8.))
            .gap(px(1.))
            .overflow_y_scroll()
            .text_size(px(Theme::UI_TEXT))
            .text_color(colors.text_default)
            .child(div().px(px(8.)).py(px(6.)).text_color(colors.text_subtle).child(SharedString::from(name)))
            .when(!hackmd, |d| {
                d.child(
                    div()
                        .key_context("NoteFinder")
                        .on_action(cx.listener(Self::finder_next))
                        .on_action(cx.listener(Self::finder_previous))
                        .on_action(cx.listener(Self::finder_open))
                        .on_action(cx.listener(Self::finder_leave))
                        .mx(px(4.))
                        .mb(px(6.))
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(Theme::RADIUS))
                        .bg(colors.background_default)
                        .border_1()
                        .border_color(colors.border_default)
                        .child(self.finder.clone()),
                )
            })
            .when(hackmd && self.hackmd_notes.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_color(colors.text_subtle)
                        .child(if self.loading.is_some() { "Loading notes…" } else { "No notes" }),
                )
            })
            .children(list)
    }

    fn render_finder_results(
        &self,
        active_id: &Option<String>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        if self.finder_results.is_empty() {
            return vec![ui::subtle("No matching notes", cx).px(px(8.)).py(px(6.)).into_any_element()];
        }
        let match_style = gpui::HighlightStyle {
            color: Some(cx.colors().text_default),
            font_weight: Some(gpui::FontWeight::BOLD),
            ..Default::default()
        };
        let colors = cx.colors().clone();
        self.finder_results
            .iter()
            .enumerate()
            .map(|(i, result)| {
                let current = Some(&result.note_id) == active_id.as_ref();
                let id = result.note_id.clone();
                let snippet = result.snippet.as_deref().map(|snippet| {
                    let (text, matches) = finder::split_snippet(snippet);
                    div()
                        .text_size(px(Theme::UI_TEXT_SMALL))
                        .text_color(colors.text_subtle)
                        .line_clamp(2)
                        .child(
                            StyledText::new(text)
                                .with_highlights(matches.into_iter().map(|r| (r, match_style))),
                        )
                });
                ui::list_item(("result", i), current, cx)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .py(px(5.))
                    .when(i == self.finder_selected && !current, |d| d.bg(colors.background_hover))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().truncate().child(SharedString::from(result.title.clone())))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(Theme::UI_TEXT_SMALL))
                                    .text_color(colors.text_subtle)
                                    .child(SharedString::from(result.folder.clone())),
                            ),
                    )
                    .children(snippet)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| this.open_note(&id, window, cx)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.colors().clone();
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
                .border_color(colors.border_default)
                .when(active, |d| d.bg(colors.background_default))
                .when(!active, |d| d.text_color(colors.text_subtle))
                .child(SharedString::from(format!("{}{}", if dirty { "• " } else { "" }, tab.title)))
                .child(
                    div()
                        .id(("close", i))
                        .px(px(4.))
                        .rounded(px(3.))
                        .hover(|d| d.bg(colors.element_hover))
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
            .bg(colors.background_muted)
            .border_b_1()
            .border_color(colors.border_default)
            .text_size(px(13.))
            .text_color(colors.text_default)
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
        let colors = cx.colors();
        div()
            .flex_none()
            .h(px(24.))
            .px(px(12.))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(colors.border_default)
            .bg(colors.background_muted)
            .text_size(px(Theme::UI_TEXT_SMALL))
            .text_color(if self.status.is_some() { colors.destructive_default } else { colors.text_subtle })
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
        window.set_window_title(&self.title(cx));
        let main = match self.active_tab() {
            Some(tab) => div().flex_1().min_h_0().child(tab.editor.clone()).into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.colors().text_subtle)
                .child(if self.root.is_some() || self.workspace.is_hackmd() {
                    "Open a note from the sidebar"
                } else {
                    "Add a folder in Settings › Vault (⌘,)"
                })
                .into_any_element(),
        };
        div()
            .id("workbench")
            .key_context("Workbench")
            .on_action(cx.listener(Self::close_active))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::quick_open))
            .on_action(cx.listener(Self::command_palette))
            .on_action(cx.listener(Self::open_settings_action))
            .on_action(cx.listener(Self::new_note_action))
            .on_action(cx.listener(Self::switch_workspace_action))
            .relative()
            .size_full()
            .flex()
            .bg(cx.colors().background_default)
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
                d.child(ui::overlay(
                    palette,
                    true,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                    cx,
                ))
            })
            .when_some(self.settings_dialog().cloned(), |d, dialog| {
                d.child(ui::overlay(
                    dialog,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.settings_dialog = None;
                        this.focus_content(window, cx);
                        cx.notify();
                    }),
                    cx,
                ))
            })
            .when_some(self.dialog().cloned(), |d, dialog| {
                d.child(ui::overlay(
                    dialog,
                    false,
                    cx.listener(|this, _, window, cx| this.close_dialog(window, cx)),
                    cx,
                ))
            })
    }
}
