//! HackMD workspaces: My Workspace and each team, next to the Local Vault folder.
//!
//! - With a token (see [`crate::hackmd`]), the workbench reads the signed-in user and their
//!   teams. Switch Workspace… (Cmd-Shift-O) lists Local Vault, My Workspace and the teams.
//! - In a HackMD workspace the sidebar lists its notes, most recently changed first, as HackMD
//!   sends them. Opening one reads its content.
//! - A save first asks HackMD whether the note changed since it was read (by its ETag). If it
//!   did, the save is refused, so another person's edit is never overwritten. Otherwise the new
//!   content is sent. Requests run in the background; the tab stays editable.
//! - Switching workspaces closes the tabs. A HackMD tab with unsaved changes keeps the workspace
//!   as it is, because its save could still fail.
//!
//! Not in HackMD workspaces yet: folders, Quick Open, the Note Finder, and the note actions.

use super::{HackmdAccount, Source, Workbench};
use crate::hackmd::{Account, Document, Fetched, UpdateNote, Workspace};
use gpui::{Context, Task, Window};

/// A HackMD note's tab: where it lives, the ETag it was last read or saved at, and its save in
/// progress.
pub(super) struct Remote {
    team: Option<String>,
    etag: Option<String>,
    saving: Option<Task<()>>,
    /// Close the tab once the save in progress succeeds.
    close_after_save: bool,
}

/// What a save says when the note changed on HackMD since it was read.
pub const CHANGED_ON_HACKMD: &str = "the note changed on HackMD since it was opened. Copy your changes, \
     close the tab and open the note again.";

/// What a Local Vault action says in a HackMD workspace.
pub const LOCAL_ONLY: &str = "Not available in HackMD workspaces yet.";

impl Workbench {
    /// Uses a HackMD account, and reads its user and teams; `None` signs out. Tests pass an
    /// account with a fake transport.
    pub fn set_account(&mut self, account: Option<Account>, cx: &mut Context<Self>) {
        self.account = account;
        self.user = None;
        self.teams.clear();
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else {
            self.account_task = None;
            return cx.notify();
        };
        self.account_task = Some(cx.spawn(async move |this, cx| {
            let user = service.current_user().await;
            let teams = service.teams().await;
            this.update(cx, |this, cx| {
                if let Some(error) = user.error().or(teams.error()) {
                    this.status = Some(format!("Cannot reach HackMD: {error}"));
                }
                this.user = user.into_data();
                this.teams = teams.into_data().unwrap_or_default();
                this.account_task = None;
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }

    /// The signed-in user, once read.
    pub fn user(&self) -> Option<&crate::hackmd::User> {
        self.user.as_ref()
    }

    /// What Settings › HackMD shows.
    pub(super) fn hackmd_account(&self) -> Option<HackmdAccount> {
        let account = self.account.as_ref()?;
        let user = self.user.as_ref().map(|u| (u.name.clone(), u.username.clone()));
        Some(HackmdAccount { origin: account.origin, user })
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// The workspaces to switch to: Local Vault, then, with an account, My Workspace and the teams.
    pub fn workspaces(&self) -> Vec<Workspace> {
        let mut all = vec![Workspace::Local];
        if self.account.is_some() {
            all.push(Workspace::personal());
            all.extend(
                self.teams
                    .iter()
                    .map(|t| Workspace::Hackmd { team: Some(t.path.clone()), name: t.name.clone() }),
            );
        }
        all
    }

    /// Whether the account or a workspace's notes are being read.
    pub fn is_loading(&self) -> bool {
        self.account_task.is_some() || self.loading.is_some()
    }

    /// Shows another workspace, after closing the tabs. Local tabs are saved first; a HackMD tab
    /// with unsaved changes keeps everything as it is.
    pub fn switch_workspace(&mut self, workspace: Workspace, window: &mut Window, cx: &mut Context<Self>) {
        if workspace == self.workspace {
            return;
        }
        let unsaved =
            self.tabs.iter().any(|t| matches!(t.source, Source::Hackmd(_)) && t.editor.read(cx).is_dirty());
        if unsaved {
            self.status = Some("Save the open notes before switching workspaces.".into());
            return cx.notify();
        }
        while !self.tabs.is_empty() {
            let count = self.tabs.len();
            self.close_tab(count - 1, window, cx);
            if self.tabs.len() == count {
                return;
            }
        }
        self.workspace = workspace;
        self.hackmd_notes.clear();
        self.status = None;
        self.finder.update(cx, |field, cx| field.set_text("", cx));
        if self.workspace.is_hackmd() {
            self.load_notes(cx);
        } else {
            self.loading = None;
            self.rescan(cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Reads the notes of the HackMD workspace shown.
    pub fn load_notes(&mut self, cx: &mut Context<Self>) {
        let (Some(account), Workspace::Hackmd { team, .. }) = (&self.account, &self.workspace) else {
            return;
        };
        let (service, team) = (account.service.clone(), team.clone());
        self.loading = Some(cx.spawn(async move |this, cx| {
            let notes = service.notes(team.as_deref()).await;
            this.update(cx, |this, cx| {
                if this.workspace_team() == Some(&team) {
                    if let Some(error) = notes.error() {
                        this.status = Some(format!("Cannot read the notes: {error}"));
                    }
                    this.hackmd_notes = notes.into_data().unwrap_or_default();
                }
                this.loading = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The team of the HackMD workspace shown: `Some(None)` for My Workspace.
    fn workspace_team(&self) -> Option<&Option<String>> {
        match &self.workspace {
            Workspace::Hackmd { team, .. } => Some(team),
            Workspace::Local => None,
        }
    }

    /// Reads a HackMD note and opens it in a tab.
    pub(super) fn open_hackmd_note(&mut self, note_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(account), Some(team)) = (&self.account, self.workspace_team()) else { return };
        let (service, team, id) = (account.service.clone(), team.clone(), note_id.to_owned());
        let place = self.workspace.name().to_owned();
        self.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let fetched = service.note(team.as_deref(), &id).await;
            this.update_in(cx, |this, window, cx| {
                this.loading = None;
                // Opening the note twice while it loads gives one tab.
                if this.tabs.iter().any(|t| t.note_id == id) || this.workspace_team() != Some(&team) {
                    return cx.notify();
                }
                match fetched {
                    Fetched::Remote(document) => {
                        let remote =
                            Remote { team, etag: document.etag, saving: None, close_after_save: false };
                        let Document { note, content, .. } = document;
                        this.push_tab(
                            note.id,
                            note.title,
                            place,
                            content,
                            Source::Hackmd(remote),
                            window,
                            cx,
                        );
                    }
                    // A copy from the cache could be stale; editing it could overwrite newer text.
                    Fetched::Failed { error, .. } => {
                        this.status = Some(format!("Cannot open the note: {error}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
    }

    /// Saves a HackMD tab in the background: checks the note did not change on HackMD, then sends
    /// the text. Edits made while it saves stay unsaved.
    pub(super) fn save_hackmd(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.account.as_ref().map(|a| a.service.clone()) else { return };
        let tab = &mut self.tabs[index];
        let text = tab.editor.read(cx).doc.text.clone();
        let id = tab.note_id.clone();
        let Source::Hackmd(remote) = &mut tab.source else { return };
        if remote.saving.is_some() {
            return;
        }
        let (team, etag) = (remote.team.clone(), remote.etag.clone());
        remote.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let team = team.as_deref();
            let result = async {
                if let Some(etag) = &etag
                    && service.note_if_changed(team, &id, etag).await.map_err(|e| e.to_string())?.is_some()
                {
                    return Err(CHANGED_ON_HACKMD.to_owned());
                }
                let change = UpdateNote { content: Some(text.clone()), ..Default::default() };
                service.update_note(team, &id, &change).await.map_err(|e| e.to_string())
            }
            .await;
            this.update_in(cx, |this, window, cx| this.saved_hackmd(&id, &text, result, window, cx)).ok();
        }));
        self.status = Some("Saving…".into());
        cx.notify();
    }

    fn saved_hackmd(
        &mut self,
        note_id: &str,
        sent: &str,
        result: Result<Document, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|t| t.note_id == note_id) else { return };
        let tab = &mut self.tabs[index];
        let Source::Hackmd(remote) = &mut tab.source else { return };
        remote.saving = None;
        let close = std::mem::take(&mut remote.close_after_save);
        match result {
            Ok(document) => {
                // A note HackMD sends back with the change has no ETag; the next save then
                // cannot check for other edits.
                remote.etag = document.etag;
                tab.title = document.note.title;
                let current = tab.editor.read(cx).doc.text == sent;
                if current {
                    tab.editor.update(cx, |editor, cx| editor.mark_saved(cx));
                }
                self.status = None;
                if close && current {
                    self.remove_tab(index, window, cx);
                }
                self.load_notes(cx);
            }
            Err(e) => self.status = Some(format!("Not saved: {e}")),
        }
        cx.notify();
    }

    /// Closes a HackMD tab once its changes are saved.
    pub(super) fn close_hackmd_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let dirty = self.tabs[index].editor.read(cx).is_dirty();
        let Source::Hackmd(remote) = &mut self.tabs[index].source else { return };
        if !dirty && remote.saving.is_none() {
            return self.remove_tab(index, window, cx);
        }
        remote.close_after_save = true;
        self.save_hackmd(index, window, cx);
    }

    /// Says a Local Vault action is not available here; true in a HackMD workspace.
    pub(super) fn refuse_in_hackmd(&mut self, cx: &mut Context<Self>) -> bool {
        if self.workspace.is_hackmd() {
            self.status = Some(LOCAL_ONLY.into());
            cx.notify();
        }
        self.workspace.is_hackmd()
    }
}
