//! Quick Open and the command palette: one search box over the notes, folders and commands.
//!
//! An outline of HackDesk's `CommandPaletteDialog`:
//! - Quick Open (Cmd-P) lists notes, most recently changed first. Typing ranks them with
//!   [`fuzzy`](crate::search::fuzzy), by title and then by folder, and adds the folders that
//!   match. Each group shows at most [`RESULT_LIMIT`] rows.
//! - The command palette (Cmd-K, Cmd-Shift-P) lists the workbench's commands, ranked the same way
//!   by label, description and keywords.
//! - Move Note to Folder… lists the folders, Root first, to move the open note into.
//! - Switch Workspace… (Cmd-Shift-O) lists Local Vault, then My Workspace and the teams on
//!   HackMD. HackDesk shows these in a switcher at the top of the sidebar.
//! - Up and Down move the selection, Enter chooses it, Escape closes the palette. Escape in a
//!   Quick Open opened from the command palette goes back to the commands.
//!
//! The ranking ([`results`]) is plain data, so tests can check it without a window.

use crate::editor::Theme;
use crate::hackmd::Workspace;
use crate::search::fuzzy::{FuzzySearch, SearchFields};
use crate::text_field::{TextField, TextFieldEvent};
use crate::vault::Snapshot;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyBinding, MouseButton, Render,
    SharedString, Subscription, Window, actions, div, prelude::*, px,
};

actions!(palette, [SelectPrevious, SelectNext, Choose, Dismiss]);

/// The palette's key bindings.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Palette");
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("enter", Choose, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

/// HackDesk shows at most this many notes, and as many folders.
pub const RESULT_LIMIT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    QuickOpen,
    Commands,
    /// The folders to move the open note into.
    MoveTo,
    /// Local Vault and the HackMD workspaces.
    Workspaces,
}

/// A command the palette can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    QuickOpen,
    Save,
    CloseTab,
    NextTab,
    PreviousTab,
    OpenSettings,
    FocusNoteFinder,
    NewNote,
    RenameNote,
    MoveNote,
    DeleteNote,
    SwitchWorkspace,
}

struct CommandInfo {
    command: Command,
    label: &'static str,
    description: &'static str,
    keywords: &'static [&'static str],
    shortcut: &'static str,
}

/// The commands, in the order the palette lists them. Labels and descriptions follow HackDesk's
/// `electron-actions.ts`.
const COMMANDS: &[CommandInfo] = &[
    CommandInfo {
        command: Command::QuickOpen,
        label: "Quick Open",
        description: "Search notes and folders.",
        keywords: &["notes", "folders", "files", "search", "open"],
        shortcut: "⌘P",
    },
    CommandInfo {
        command: Command::NewNote,
        label: "New Note",
        description: "Create a note in the current workspace or folder.",
        keywords: &["create", "document"],
        shortcut: "⌘N",
    },
    CommandInfo {
        command: Command::RenameNote,
        label: "Rename Note",
        description: "Edit the title of the note in the active pane.",
        keywords: &["title", "rename", "name"],
        shortcut: "",
    },
    CommandInfo {
        command: Command::MoveNote,
        label: "Move Note to Folder…",
        description: "Choose a folder for the selected note.",
        keywords: &["move", "folder", "organize", "file"],
        shortcut: "",
    },
    CommandInfo {
        command: Command::DeleteNote,
        label: "Delete Note",
        description: "Delete the selected note.",
        keywords: &["remove", "trash"],
        shortcut: "",
    },
    CommandInfo {
        command: Command::Save,
        label: "Save Note",
        description: "Save the current note.",
        keywords: &["write", "file"],
        shortcut: "⌘S",
    },
    CommandInfo {
        command: Command::CloseTab,
        label: "Close Tab",
        description: "Close the current tab.",
        keywords: &["tabs", "close"],
        shortcut: "⌘W",
    },
    CommandInfo {
        command: Command::NextTab,
        label: "Next Tab",
        description: "Switch to the next tab.",
        keywords: &["tabs", "switch"],
        shortcut: "⌃Tab",
    },
    CommandInfo {
        command: Command::PreviousTab,
        label: "Previous Tab",
        description: "Switch to the previous tab.",
        keywords: &["tabs", "switch"],
        shortcut: "⌃⇧Tab",
    },
    CommandInfo {
        command: Command::OpenSettings,
        label: "Open Settings",
        description: "Manage the HackDesk title, appearance, and HackMD API token.",
        keywords: &["preferences", "token", "appearance", "theme"],
        shortcut: "⌘,",
    },
    CommandInfo {
        command: Command::SwitchWorkspace,
        label: "Switch Workspace…",
        description: "Open the workspace switcher at the top of the sidebar.",
        keywords: &["workspace", "workspaces", "team", "switch", "local vault", "history"],
        shortcut: "⇧⌘O",
    },
    CommandInfo {
        command: Command::FocusNoteFinder,
        label: "Focus Note Finder",
        description: "Focus workspace note search.",
        keywords: &["search", "filter", "find", "workspace", "notes"],
        shortcut: "/",
    },
];

/// What a result opens or runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A note, by id.
    Note(String),
    /// A folder, by relative path.
    Folder(String),
    Command(Command),
    /// A folder to move the open note into, by relative path; `None` is the root.
    MoveTo(Option<String>),
    Workspace(Workspace),
}

/// One row of the results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The heading of the row's group, such as "Notes".
    pub group: &'static str,
    pub title: String,
    /// The note's folder, the folder's path, or the command's shortcut.
    pub meta: String,
    pub target: Target,
}

/// The rows for `query`, grouped as the palette shows them.
pub fn results(mode: Mode, query: &str, snapshot: Option<&Snapshot>, workspaces: &[Workspace]) -> Vec<Item> {
    match mode {
        Mode::QuickOpen => snapshot.map_or_else(Vec::new, |s| quick_open(s, query)),
        Mode::Commands => commands(query),
        Mode::MoveTo => snapshot.map_or_else(Vec::new, |s| move_to(s, query)),
        Mode::Workspaces => switch_to(workspaces, query),
    }
}

/// The workspaces, ranked by name.
fn switch_to(workspaces: &[Workspace], query: &str) -> Vec<Item> {
    let search = FuzzySearch::new(
        workspaces.iter().map(|w| SearchFields { primary: vec![w.name()], secondary: Vec::new() }),
    );
    search
        .search(query)
        .into_iter()
        .map(|i| {
            let workspace = &workspaces[i];
            Item {
                group: if workspace.is_hackmd() { "HackMD" } else { "Local" },
                title: workspace.name().into(),
                meta: String::new(),
                target: Target::Workspace(workspace.clone()),
            }
        })
        .collect()
}

/// The root, then every folder, ranked by name and path.
fn move_to(snapshot: &Snapshot, query: &str) -> Vec<Item> {
    let names = std::iter::once(("Root", ""))
        .chain(snapshot.folders.iter().map(|f| (f.name.as_str(), f.relative_path.as_str())));
    let names: Vec<_> = names.collect();
    let search = FuzzySearch::new(
        names.iter().map(|&(name, path)| SearchFields { primary: vec![name, path], secondary: Vec::new() }),
    );
    search
        .search(query)
        .into_iter()
        .map(|i| {
            let (name, path) = names[i];
            Item {
                group: "Move to",
                title: name.into(),
                meta: path.into(),
                target: Target::MoveTo((i > 0).then(|| path.to_owned())),
            }
        })
        .collect()
}

fn quick_open(snapshot: &Snapshot, query: &str) -> Vec<Item> {
    let folder_of = |parent: &Option<String>| parent.clone().unwrap_or_else(|| "Root".into());
    let notes = FuzzySearch::new(snapshot.notes.iter().map(|n| SearchFields {
        primary: vec![n.title.as_str()],
        // "Root" is shown for a note at the root, but not searched, as in HackDesk.
        secondary: n.parent_path.as_deref().into_iter().collect(),
    }));
    let mut items: Vec<Item> = notes
        .search(query)
        .into_iter()
        .take(RESULT_LIMIT)
        .map(|i| {
            let note = &snapshot.notes[i];
            Item {
                group: "Notes",
                title: note.title.clone(),
                meta: folder_of(&note.parent_path),
                target: Target::Note(note.id.clone()),
            }
        })
        .collect();
    // HackDesk lists folders only once something is typed.
    if !query.trim().is_empty() {
        let folders = FuzzySearch::new(snapshot.folders.iter().map(|f| SearchFields {
            primary: vec![f.name.as_str(), f.relative_path.as_str()],
            secondary: Vec::new(),
        }));
        items.extend(folders.search(query).into_iter().take(RESULT_LIMIT).map(|i| {
            let folder = &snapshot.folders[i];
            Item {
                group: "Folders",
                title: folder.name.clone(),
                meta: folder.relative_path.clone(),
                target: Target::Folder(folder.relative_path.clone()),
            }
        }));
    }
    items
}

fn commands(query: &str) -> Vec<Item> {
    let search = FuzzySearch::new(COMMANDS.iter().map(|c| SearchFields {
        primary: vec![c.label],
        secondary: std::iter::once(c.description).chain(c.keywords.iter().copied()).collect(),
    }));
    let group = if query.trim().is_empty() { "Commands" } else { "Actions" };
    search
        .search(query)
        .into_iter()
        .map(|i| Item {
            group,
            title: COMMANDS[i].label.into(),
            meta: COMMANDS[i].shortcut.into(),
            target: Target::Command(COMMANDS[i].command),
        })
        .collect()
}

fn placeholder(mode: Mode) -> &'static str {
    match mode {
        Mode::QuickOpen => "Search notes and folders…",
        Mode::Commands => "Search commands…",
        Mode::MoveTo => "Move to folder…",
        Mode::Workspaces => "Switch workspace…",
    }
}

/// What the palette tells the workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    Chose(Target),
    /// Closed without a choice.
    Dismissed,
}

/// The palette's search box and results.
pub struct Palette {
    field: Entity<TextField>,
    _field_events: Subscription,
    pub mode: Mode,
    pub query: String,
    pub items: Vec<Item>,
    pub selected: usize,
    /// The notes and folders at the time the palette opened.
    snapshot: Option<Snapshot>,
    workspaces: Vec<Workspace>,
    /// Escape goes back to the commands, as in a Quick Open run from the command palette.
    back_to_commands: bool,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(
        mode: Mode,
        snapshot: Option<Snapshot>,
        workspaces: Vec<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextField::new("", placeholder(mode), cx));
        let field_events = cx.subscribe(&field, |this, field, TextFieldEvent::Changed, cx| {
            this.query = field.read(cx).text().to_owned();
            this.refresh();
            cx.notify();
        });
        let mut palette = Self {
            field,
            _field_events: field_events,
            mode,
            query: String::new(),
            items: Vec::new(),
            selected: 0,
            snapshot,
            workspaces,
            back_to_commands: false,
        };
        palette.refresh();
        palette
    }

    fn refresh(&mut self) {
        self.items = results(self.mode, &self.query, self.snapshot.as_ref(), &self.workspaces);
        self.selected = 0;
    }

    fn switch(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.back_to_commands = self.mode == Mode::Commands && mode == Mode::QuickOpen;
        self.mode = mode;
        self.query.clear();
        self.field.update(cx, |field, cx| {
            field.set_placeholder(placeholder(mode));
            field.set_text("", cx);
        });
        self.refresh();
        cx.notify();
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        if !self.items.is_empty() {
            self.selected = (self.selected as isize + step).rem_euclid(self.items.len() as isize) as usize;
            cx.notify();
        }
    }

    fn choose(&mut self, _: &Choose, _: &mut Window, cx: &mut Context<Self>) {
        self.choose_at(self.selected, cx);
    }

    fn choose_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index) else { return };
        match item.target {
            // Quick Open from the palette stays in the palette, as in HackDesk.
            Target::Command(Command::QuickOpen) => self.switch(Mode::QuickOpen, cx),
            ref target => cx.emit(PaletteEvent::Chose(target.clone())),
        }
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        if self.back_to_commands {
            self.switch(Mode::Commands, cx);
        } else {
            cx.emit(PaletteEvent::Dismissed);
        }
    }

    fn render_row(&self, index: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = index == self.selected;
        div()
            .id(("result", index))
            .flex()
            .justify_between()
            .gap(px(12.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .when(selected, |d| d.bg(Theme::selection()))
            .child(div().truncate().child(SharedString::from(item.title.clone())))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(Theme::muted())
                    .child(SharedString::from(item.meta.clone())),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.choose_at(index, cx)))
    }
}

impl Focusable for Palette {
    /// The search box's, so typing goes to it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col().p(px(6.)).gap(px(1.));
        let mut group = "";
        for (i, item) in self.items.iter().enumerate() {
            if item.group != group {
                group = item.group;
                list = list.child(
                    div()
                        .px(px(10.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .text_size(px(12.))
                        .text_color(Theme::muted())
                        .child(group),
                );
            }
            list = list.child(self.render_row(i, item, cx));
        }
        if self.items.is_empty() {
            list = list.child(div().px(px(10.)).py(px(8.)).text_color(Theme::muted()).child("No results"));
        }
        div()
            .id("palette")
            .key_context("Palette")
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::choose))
            .on_action(cx.listener(Self::dismiss))
            .w(px(560.))
            .max_h(px(440.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .bg(Theme::background())
            .border_1()
            .border_color(Theme::quote_bar())
            .rounded(px(10.))
            .shadow_lg()
            .text_size(px(14.))
            .text_color(Theme::text())
            .child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(Theme::quote_bar())
                    .child(self.field.clone()),
            )
            .child(list)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commands_rank_by_label_then_keywords() {
        let titles = |q| commands(q).into_iter().map(|i| i.title).collect::<Vec<_>>();
        assert_eq!(titles("").len(), COMMANDS.len());
        assert_eq!(commands("")[0].group, "Commands");
        assert_eq!(titles("close"), ["Close Tab"]);
        assert_eq!(commands("close")[0].group, "Actions");
        // A keyword match ranks first; looser matches in other commands follow.
        assert_eq!(titles("folders")[0], "Quick Open");
        assert_eq!(titles("preferences"), ["Open Settings"]);
    }
}
