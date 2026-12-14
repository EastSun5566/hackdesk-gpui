//! Note actions: a new note, renaming a note, moving it to another folder, and moving it to the
//! trash. Each goes through `VaultService`, then the workbench takes the new snapshot, updates
//! the note's tab, and brings the finder and the note index up to date.
//!
//! As in HackDesk, renaming and moving name the revision the tab last saved, after saving its
//! changes first, so a file changed outside the app is never renamed under its new text. Moving
//! to the trash asks first.

use super::{Mode, Source, Workbench};
use crate::dialog::{Dialog, DialogEvent};
use crate::vault::{Changed, Document, Revision, Snapshot, VaultError};
use gpui::{AppContext, Context, Focusable, Window};
use std::path::Path;

/// Moves a file to the system trash. Tests use one that does not.
pub type Trash = Box<dyn Fn(&Path) -> std::io::Result<()>>;

/// The system trash.
pub(super) fn system_trash() -> Trash {
    Box::new(|path| trash::delete(path).map_err(std::io::Error::other))
}

impl Workbench {
    /// Replaces how files are moved to the trash.
    pub fn set_trash(&mut self, trash: impl Fn(&Path) -> std::io::Result<()> + 'static) {
        self.trash = Box::new(trash);
    }

    /// Creates an "Untitled" note in the open note's folder, or at the root, and opens it.
    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_in_hackmd(cx) {
            return;
        }
        if self.root.is_none() {
            self.status = Some("Add a folder in Settings › Vault first.".into());
            return cx.notify();
        }
        let parent = self.active_parent();
        let input = crate::vault::NewNote { parent_path: parent.as_deref(), ..Default::default() };
        match self.vault.create_note(input) {
            Ok(changed) => {
                let id = changed.value.note.id.clone();
                if let Some(parent) = &parent {
                    self.reveal_folder(parent, cx);
                }
                self.take_snapshot(changed.snapshot, cx);
                self.open_note(&id, window, cx);
            }
            Err(e) => self.fail("Could not create the note", &e, cx),
        }
    }

    /// The folder of the open note, as a relative path; `None` at the root or with no note.
    fn active_parent(&self) -> Option<String> {
        let id = &self.active_tab()?.note_id;
        self.snapshot.as_ref()?.notes.iter().find(|n| &n.id == id)?.parent_path.clone()
    }

    /// Asks for a new title for the open note.
    pub fn ask_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_in_hackmd(cx) {
            return;
        }
        let Some((id, title)) = self.active_tab().map(|t| (t.note_id.clone(), t.title.clone())) else {
            return self.need_note(cx);
        };
        let dialog = cx.new(|cx| {
            Dialog::prompt("Rename Note", "The note's file takes the new name.", &title, "Rename", cx)
        });
        self.open_dialog(
            dialog,
            move |this, text, window, cx| this.rename_note(&id, &text, window, cx),
            window,
            cx,
        );
    }

    /// Renames a note's file. A blank or unchanged title changes nothing.
    pub fn rename_note(&mut self, note_id: &str, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let title = title.trim();
        let current = self.snapshot.as_ref().and_then(|s| s.notes.iter().find(|n| n.id == note_id));
        if title.is_empty() || current.is_some_and(|n| n.title == title) {
            return;
        }
        let Some(expected) = self.saved_revision(note_id, window, cx) else { return };
        match self.vault.rename_note(note_id, title, expected.as_ref()) {
            Ok(changed) => self.relocated(changed, cx),
            Err(e) => self.fail("Could not rename the note", &e, cx),
        }
    }

    /// Asks for a folder to move the open note into.
    pub fn ask_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab().is_none() {
            return self.need_note(cx);
        }
        self.open_palette(Mode::MoveTo, window, cx);
    }

    /// Moves a note into a folder, by relative path (`None`: the root), keeping its name if free.
    pub fn move_note(
        &mut self,
        note_id: &str,
        parent: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(expected) = self.saved_revision(note_id, window, cx) else { return };
        match self.vault.move_note(note_id, parent, expected.as_ref()) {
            Ok(changed) => self.relocated(changed, cx),
            Err(e) => self.fail("Could not move the note", &e, cx),
        }
    }

    /// Asks before moving the open note to the trash.
    pub fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuse_in_hackmd(cx) {
            return;
        }
        let Some((id, title)) = self.active_tab().map(|t| (t.note_id.clone(), t.title.clone())) else {
            return self.need_note(cx);
        };
        let dialog = cx.new(|cx| {
            let description = "Moves the Markdown file to the system trash.";
            Dialog::confirm("Move Note to Trash", description, title, "Move to Trash", cx)
        });
        self.open_dialog(dialog, move |this, _, window, cx| this.delete_note(&id, window, cx), window, cx);
    }

    /// Moves a note's file to the trash and closes its tab, dropping changes not yet saved.
    pub fn delete_note(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.vault.trash_note(note_id, |path| (self.trash)(path)) {
            Ok(snapshot) => {
                if let Some(index) = self.tabs.iter().position(|t| t.note_id == note_id) {
                    self.remove_tab(index, window, cx);
                }
                self.take_snapshot(snapshot, cx);
            }
            Err(e) => self.fail("Could not move the note to the trash", &e, cx),
        }
    }

    /// The revision a rename or move names: the open tab's, after saving its changes; `None`
    /// for a note with no tab. The outer `None` means the tab could not be saved.
    fn saved_revision(
        &mut self,
        note_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Option<Revision>> {
        let Some(index) = self.tabs.iter().position(|t| t.note_id == note_id) else { return Some(None) };
        if self.tabs[index].editor.read(cx).is_dirty() {
            self.save(note_id, window, cx);
            if self.tabs[index].editor.read(cx).is_dirty() {
                return None;
            }
        }
        match &self.tabs[index].source {
            Source::Local(revision) => Some(Some(revision.clone())),
            Source::Hackmd(_) => None,
        }
    }

    /// Takes a renamed or moved note's new name, path and revision.
    fn relocated(&mut self, changed: Changed<Document>, cx: &mut Context<Self>) {
        let note = changed.value.note;
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.note_id == note.id) {
            tab.title = note.title;
            tab.relative_path = note.relative_path;
            tab.source = Source::Local(note.revision);
        }
        if let Some(parent) = &note.parent_path {
            self.reveal_folder(parent, cx);
        }
        self.take_snapshot(changed.snapshot, cx);
    }

    /// Shows the folder after a change, and brings the finder and the index up to date.
    fn take_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.snapshot = Some(snapshot);
        self.status = None;
        self.refresh_finder(cx);
        self.reindex(cx);
        cx.notify();
    }

    fn fail(&mut self, what: &str, error: &VaultError, cx: &mut Context<Self>) {
        self.status = Some(format!("{what}: {error}"));
        cx.notify();
    }

    fn need_note(&mut self, cx: &mut Context<Self>) {
        self.status = Some("Open a note first.".into());
        cx.notify();
    }

    /// Shows a dialog; `confirmed` runs with its text once its action is chosen.
    fn open_dialog(
        &mut self,
        dialog: gpui::Entity<Dialog>,
        confirmed: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events = cx.subscribe_in(&dialog, window, move |this, _, event, window, cx| {
            this.close_dialog(window, cx);
            if let DialogEvent::Confirmed(text) = event {
                confirmed(this, text.clone(), window, cx);
            }
        });
        window.focus(&dialog.focus_handle(cx), cx);
        self.palette = None;
        self.dialog = Some((dialog, events));
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus_content(window, cx);
        cx.notify();
    }
}
