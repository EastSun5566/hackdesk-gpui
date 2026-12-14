//! HackMD workspaces against a fake HackMD: switching, the note list, opening and saving.

mod common;

use common::{open_workbench, press, redraw};
use futures::channel::oneshot;
use gpui::{HeadlessAppContext, WindowHandle};
use hackdesk_gpui::hackmd::{Account, Method, Request, Response, TokenOrigin, Transport, Workspace};
use hackdesk_gpui::palette::Mode;
use hackdesk_gpui::workbench::{CHANGED_ON_HACKMD, LOCAL_ONLY, Workbench};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

const SWITCH: &str = if cfg!(target_os = "macos") { "cmd-shift-o" } else { "ctrl-shift-o" };
const SAVE: &str = if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" };
const QUICK_OPEN: &str = if cfg!(target_os = "macos") { "cmd-p" } else { "ctrl-p" };
const NEW_NOTE: &str = if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-n" };
const CLOSE: &str = if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-w" };

/// A note on the fake HackMD: its team (`None` for My Workspace), title, content and version.
#[derive(Clone)]
struct Stored {
    team: Option<&'static str>,
    title: &'static str,
    content: String,
    version: u32,
}

/// A fake HackMD with one user, one team and a few notes. Notes answer with an ETag that changes
/// with every change, and a read with the current ETag answers 304, as HackMD does.
#[derive(Clone, Default)]
struct FakeHackmd {
    notes: Arc<Mutex<BTreeMap<String, Stored>>>,
    requests: Arc<Mutex<Vec<String>>>,
    /// While set, changes are kept but their answers wait for [`FakeHackmd::release`].
    held: Arc<Mutex<Option<Vec<oneshot::Sender<()>>>>>,
}

impl FakeHackmd {
    fn new() -> Self {
        let fake = Self::default();
        let note = |team, title, content: &str| Stored { team, title, content: content.into(), version: 1 };
        let mut notes = fake.notes.lock().unwrap();
        notes.insert("n1".into(), note(None, "Plan", "# Plan\n"));
        notes.insert("n2".into(), note(None, "Diary", "# Diary\n"));
        notes.insert("t1".into(), note(Some("lab"), "Lab notes", "# Lab notes\n"));
        drop(notes);
        fake
    }

    fn content(&self, id: &str) -> String {
        self.notes.lock().unwrap()[id].content.clone()
    }

    /// Someone else changes the note on HackMD.
    fn edit_elsewhere(&self, id: &str, content: &str) {
        let mut notes = self.notes.lock().unwrap();
        let note = notes.get_mut(id).unwrap();
        note.content = content.into();
        note.version += 1;
    }

    /// Holds the answers to changes until [`FakeHackmd::release`].
    fn hold(&self) {
        *self.held.lock().unwrap() = Some(Vec::new());
    }

    fn release(&self) {
        for answer in self.held.lock().unwrap().take().unwrap_or_default() {
            answer.send(()).unwrap();
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn answer(&self, request: &Request) -> Response {
        assert_eq!(request.header("Authorization"), Some("Bearer secret"));
        let path = request.url.strip_prefix("https://api.hackmd.io/v1").unwrap();
        let path = path.split('?').next().unwrap();
        self.requests.lock().unwrap().push(format!("{:?} {path}", request.method));
        let (team, rest) = match path.strip_prefix("/teams/lab") {
            Some(rest) => (Some("lab"), rest),
            None => (None, path),
        };
        let mut notes = self.notes.lock().unwrap();
        match (request.method, rest) {
            (Method::Get, "/me") => {
                json_response(json!({"id": "u1", "name": "Ada", "userPath": "ada"}), None)
            }
            (Method::Get, "/teams") => {
                json_response(json!([{"id": "lab-id", "path": "lab", "name": "Lab"}]), None)
            }
            (Method::Get, "/notes") => {
                let list: Vec<Value> = notes
                    .iter()
                    .filter(|(_, n)| n.team == team)
                    .map(|(id, n)| json!({"id": id, "title": n.title}))
                    .collect();
                json_response(Value::Array(list), None)
            }
            (method, rest) => {
                let id = rest.strip_prefix("/notes/").expect("a note path");
                let note = notes.get_mut(id).filter(|n| n.team == team).expect("a known note");
                let etag = format!("\"v{}\"", note.version);
                match method {
                    Method::Get if request.header("If-None-Match") == Some(etag.as_str()) => {
                        Response { status: 304, status_text: "Not Modified".into(), ..Default::default() }
                    }
                    Method::Get => json_response(
                        json!({"id": id, "title": note.title, "content": note.content}),
                        Some(etag),
                    ),
                    Method::Patch => {
                        let body: Value = serde_json::from_slice(request.body.as_deref().unwrap()).unwrap();
                        note.content = body["content"].as_str().unwrap().to_owned();
                        note.version += 1;
                        Response { status: 202, status_text: "Accepted".into(), ..Default::default() }
                    }
                    other => panic!("unexpected {other:?} {path}"),
                }
            }
        }
    }
}

fn json_response(body: Value, etag: Option<String>) -> Response {
    Response {
        status: 200,
        status_text: "OK".into(),
        headers: etag.into_iter().map(|e| ("ETag".to_owned(), e)).collect(),
        body: serde_json::to_vec(&body).unwrap(),
    }
}

impl Transport for FakeHackmd {
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Result<Response, String>> + Send>> {
        let response = self.answer(&request);
        match self.held.lock().unwrap().as_mut() {
            Some(held) if request.method == Method::Patch => {
                let (send, wait) = oneshot::channel();
                held.push(send);
                Box::pin(async move {
                    wait.await.ok();
                    Ok(response)
                })
            }
            _ => Box::pin(ready(Ok(response))),
        }
    }
}

/// A workbench over an empty folder, signed in to the fake HackMD.
fn signed_in() -> (tempfile::TempDir, FakeHackmd, HeadlessAppContext, WindowHandle<Workbench>) {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeHackmd::new();
    let (mut cx, window) = open_workbench(dir.path());
    let account = Account::new(Arc::new(fake.clone()), "secret".into(), TokenOrigin::Env);
    update(&mut cx, window, |w, _, cx| w.set_account(Some(account), cx));
    (dir, fake, cx, window)
}

fn update<R>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workbench>,
    f: impl FnOnce(&mut Workbench, &mut gpui::Window, &mut gpui::Context<Workbench>) -> R,
) -> R {
    let result = cx.update(|app| window.update(app, f).unwrap());
    redraw(cx, window);
    result
}

fn read<R>(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workbench>,
    f: impl FnOnce(&Workbench, &gpui::App) -> R,
) -> R {
    cx.update(|app| f(window.read(app).unwrap(), app))
}

fn labels(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Vec<String> {
    read(cx, window, |w, _| w.rows().into_iter().map(|r| r.label).collect())
}

fn status(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Option<String> {
    read(cx, window, |w, _| w.status().map(str::to_owned))
}

fn is_dirty(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> bool {
    read(cx, window, |w, app| w.tabs[w.active.unwrap()].editor.read(app).is_dirty())
}

/// Switches to My Workspace and opens the note "Plan".
fn open_plan(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    update(cx, window, |w, window, cx| w.switch_workspace(Workspace::personal(), window, cx));
    update(cx, window, |w, window, cx| w.open_note("n1", window, cx));
}

#[test]
fn the_switcher_lists_the_hackmd_workspaces_and_shows_their_notes() {
    let (_dir, _fake, mut cx, window) = signed_in();
    let names =
        read(&mut cx, window, |w, _| w.workspaces().iter().map(|w| w.name().to_owned()).collect::<Vec<_>>());
    assert_eq!(names, ["Local Vault", "My Workspace", "Lab"]);

    press(&mut cx, window, SWITCH);
    let mode = read(&mut cx, window, |w, app| w.palette().map(|p| p.read(app).mode));
    assert_eq!(mode, Some(Mode::Workspaces));
    press(&mut cx, window, "down down enter");
    assert_eq!(read(&mut cx, window, |w, _| w.workspace().name().to_owned()), "Lab");
    assert_eq!(labels(&mut cx, window), ["Lab notes"]);

    update(&mut cx, window, |w, window, cx| w.switch_workspace(Workspace::personal(), window, cx));
    assert_eq!(labels(&mut cx, window), ["Plan", "Diary"]);
    update(&mut cx, window, |w, window, cx| w.open_note("n2", window, cx));
    let (title, text) = read(&mut cx, window, |w, app| {
        let tab = &w.tabs[w.active.unwrap()];
        (tab.title.clone(), tab.editor.read(app).doc.text.clone())
    });
    assert_eq!((title.as_str(), text.as_str()), ("Diary", "# Diary\n"));

    update(&mut cx, window, |w, window, cx| w.switch_workspace(Workspace::Local, window, cx));
    assert!(read(&mut cx, window, |w, _| w.tabs.is_empty()));
    assert_eq!(labels(&mut cx, window), Vec::<String>::new());
}

#[test]
fn without_a_token_only_the_local_vault_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cx, window) = open_workbench(dir.path());
    let names = read(&mut cx, window, |w, _| w.workspaces());
    assert_eq!(names, [Workspace::Local]);
}

#[test]
fn a_save_sends_the_text_unless_the_note_changed_on_hackmd() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "x# Plan\n");
    assert!(!is_dirty(&mut cx, window));
    assert_eq!(status(&mut cx, window), None);

    // The save read the note again for its new ETag, so a second save sends again.
    press(&mut cx, window, "y");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "xy# Plan\n");

    fake.edit_elsewhere("n1", "theirs");
    press(&mut cx, window, "z");
    press(&mut cx, window, SAVE);
    assert_eq!(fake.content("n1"), "theirs");
    assert!(is_dirty(&mut cx, window));
    assert_eq!(status(&mut cx, window), Some(format!("Not saved: {CHANGED_ON_HACKMD}")));
    let patches = fake.requests().iter().filter(|r| r.starts_with("Patch")).count();
    assert_eq!(patches, 2);
}

#[test]
fn a_changed_tab_saves_before_it_closes_and_keeps_the_workspace_until_then() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");

    update(&mut cx, window, |w, window, cx| w.switch_workspace(Workspace::Local, window, cx));
    assert_eq!(read(&mut cx, window, |w, _| w.workspace().clone()), Workspace::personal());
    assert_eq!(status(&mut cx, window).as_deref(), Some("Save the open notes before switching workspaces."));

    press(&mut cx, window, CLOSE);
    assert_eq!(fake.content("n1"), "x# Plan\n");
    assert!(read(&mut cx, window, |w, _| w.tabs.is_empty()));

    // A tab whose save fails stays open with its text.
    update(&mut cx, window, |w, window, cx| w.open_note("n1", window, cx));
    fake.edit_elsewhere("n1", "theirs");
    press(&mut cx, window, "y");
    press(&mut cx, window, CLOSE);
    assert_eq!(read(&mut cx, window, |w, _| w.tabs.len()), 1);
    assert!(is_dirty(&mut cx, window));
}

#[test]
fn local_vault_actions_say_they_are_not_here_yet() {
    let (_dir, _fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, QUICK_OPEN);
    assert!(read(&mut cx, window, |w, _| w.palette().is_none()));
    assert_eq!(status(&mut cx, window).as_deref(), Some(LOCAL_ONLY));

    update(&mut cx, window, |w, window, cx| w.switch_workspace(Workspace::Local, window, cx));
    update(&mut cx, window, |w, window, cx| w.switch_workspace(Workspace::personal(), window, cx));
    assert_eq!(status(&mut cx, window), None);
    press(&mut cx, window, NEW_NOTE);
    assert!(read(&mut cx, window, |w, _| w.tabs.is_empty()));
    assert_eq!(status(&mut cx, window).as_deref(), Some(LOCAL_ONLY));
}

#[test]
fn settings_show_where_the_token_came_from_and_who_it_signs_in() {
    let (_dir, _fake, mut cx, window) = signed_in();
    update(&mut cx, window, |w, window, cx| w.open_settings(window, cx));
    let account = read(&mut cx, window, |w, app| w.settings_dialog().unwrap().read(app).hackmd().cloned());
    let account = account.unwrap();
    assert_eq!(account.origin, TokenOrigin::Env);
    assert_eq!(account.user, Some(("Ada".into(), "ada".into())));
}

#[test]
fn edits_made_while_saving_stay_unsaved() {
    let (_dir, fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    fake.hold();
    press(&mut cx, window, "x");
    press(&mut cx, window, SAVE);
    assert_eq!(status(&mut cx, window).as_deref(), Some("Saving…"));
    press(&mut cx, window, "y");
    fake.release();
    redraw(&mut cx, window);
    assert_eq!(fake.content("n1"), "x# Plan\n");
    assert!(is_dirty(&mut cx, window));
    assert_eq!(status(&mut cx, window), None);
}

/// Writes `.local/shots/hackmd-workspace.png` and `settings-hackmd.png`.
#[test]
fn hackmd_screenshots() {
    let (_dir, _fake, mut cx, window) = signed_in();
    open_plan(&mut cx, window);
    press(&mut cx, window, "x");
    let shoot = |cx: &mut HeadlessAppContext, name: &str| {
        let image = cx.capture_screenshot(window.into()).expect("headless renderer available");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".local/shots");
        std::fs::create_dir_all(&dir).unwrap();
        image.save(dir.join(format!("{name}.png"))).unwrap();
    };
    shoot(&mut cx, "hackmd-workspace");
    update(&mut cx, window, |w, window, cx| w.open_settings(window, cx));
    cx.update(|app| {
        let dialog = window.read(app).unwrap().settings_dialog().unwrap().clone();
        dialog.update(app, |d, cx| d.show(hackdesk_gpui::settings_dialog::Page::Hackmd, cx));
    });
    redraw(&mut cx, window);
    shoot(&mut cx, "settings-hackmd");
}
