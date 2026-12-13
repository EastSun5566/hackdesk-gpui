//! Ported from HackDesk's `hackmd-offline-cache.test.ts`. A fake [`Transport`] plays HackMD; a new
//! `HackmdService` over the same store plays a restart.

use super::*;
use futures::FutureExt;
use futures::channel::oneshot;
use futures::executor::block_on;
use futures::future::BoxFuture;
use futures::poll;
use hackdesk_hackmd::{Fetched, HackmdService, Options, Request, Response, Transport, UpdateNote};
use serde_json::json;
use std::collections::HashMap;
use std::pin::pin;
use std::time::Duration;

type Answer = BoxFuture<'static, std::result::Result<Response, String>>;
type Handler = Box<dyn FnMut(&Request) -> Answer + Send>;

#[derive(Clone)]
struct Fake(Arc<Mutex<Handler>>);

impl Transport for Fake {
    fn send(&self, request: Request) -> Answer {
        (self.0.lock().unwrap())(&request)
    }
}

fn respond(body: &Value, etag: Option<&str>) -> Response {
    let mut headers = vec![("Content-Type".to_owned(), "application/json".to_owned())];
    headers.extend(etag.map(|etag| ("ETag".to_owned(), etag.to_owned())));
    Response { status: 200, status_text: "OK".into(), headers, body: body.to_string().into_bytes() }
}

fn not_found() -> Response {
    Response {
        status: 404,
        status_text: "Not Found".into(),
        headers: Vec::new(),
        body: br#"{"message":"Not found"}"#.to_vec(),
    }
}

/// `GET /notes/n1` and the like, from a request.
fn route(request: &Request) -> String {
    let path = request.url.strip_prefix("https://api.test/v1").unwrap_or(&request.url);
    format!("{} {}", request.method.as_str(), path.split('?').next().unwrap_or_default())
}

/// A HackMD API that answers from `routes` while online and fails like a dropped connection
/// offline.
#[derive(Clone)]
struct Api {
    routes: Arc<Mutex<HashMap<String, Value>>>,
    online: Arc<AtomicBool>,
}

impl Api {
    fn new(routes: &[(&str, Value)]) -> Self {
        let routes = routes.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        Self { routes: Arc::new(Mutex::new(routes)), online: Arc::new(AtomicBool::new(true)) }
    }

    fn set(&self, route: &str, body: Value) {
        self.routes.lock().unwrap().insert(route.into(), body);
    }

    fn fake(&self) -> Fake {
        let api = self.clone();
        Fake(Arc::new(Mutex::new(Box::new(move |request: &Request| {
            if !api.online.load(Ordering::SeqCst) {
                return futures::future::ready(Err("fetch failed".to_owned())).boxed();
            }
            let answer = match api.routes.lock().unwrap().get(&route(request)) {
                Some(body) => respond(body, Some("\"e1\"")),
                None => not_found(),
            };
            futures::future::ready(Ok(answer)).boxed()
        }))))
    }
}

fn note(id: &str, content: &str) -> Value {
    json!({ "id": id, "title": format!("Title {id}"), "content": content, "tags": [], "lastChangedAt": 1 })
}

fn memory() -> Arc<Mutex<NoteStore>> {
    let log: Log = Arc::new(|_: &str| {});
    Arc::new(Mutex::new(NoteStore::open_in_memory(&log).unwrap()))
}

/// A fresh service over the same store, as after restarting the app.
fn restart(store: &Arc<Mutex<NoteStore>>, fake: Fake) -> (HackmdService, Arc<HackmdOfflineCache>) {
    let options = Options {
        base_url: "https://api.test/v1".into(),
        read_attempts: 1,
        timeout: Duration::from_secs(1),
        ..Options::default()
    };
    let service = HackmdService::new(Arc::new(fake), || Ok("token".to_owned()), options);
    let cache = Arc::new(HackmdOfflineCache::new(store.clone(), true, Arc::new(|_: &str| {})));
    service.set_durable(Some(cache.clone()));
    (service, cache)
}

fn content(store: &Arc<Mutex<NoteStore>>, workspace: &str, note_id: &str) -> Option<String> {
    lock(store).note(NoteSource::Hackmd, workspace, note_id).unwrap().map(|n| n.content)
}

fn save(content: &str) -> UpdateNote {
    UpdateNote { content: Some(content.into()), ..UpdateNote::default() }
}

// hackmd-offline-cache.test.ts: "serves opened notes and lists after a restart without a connection"
#[test]
fn opened_notes_and_lists_are_served_offline_after_a_restart() {
    let store = memory();
    let api = Api::new(&[
        ("GET /me", json!({ "id": "user-1", "name": "Fixture" })),
        ("GET /notes", json!([note("n1", ""), note("n2", "")])),
        ("GET /notes/n1", note("n1", "Offline body text")),
    ]);
    block_on(async {
        let (online, _) = restart(&store, api.fake());
        online.current_user().await;
        online.notes(None).await;
        assert!(matches!(online.note(None, "n1").await, Fetched::Remote(_)));

        api.online.store(false, Ordering::SeqCst);
        let (offline, _) = restart(&store, api.fake());
        let Fetched::Failed { cached: Some(notes), .. } = offline.notes(None).await else {
            panic!("the list should come from the cache");
        };
        assert_eq!(notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["n1", "n2"]);
        let Fetched::Failed { cached: Some(document), .. } = offline.note(None, "n1").await else {
            panic!("the note should come from the cache");
        };
        assert_eq!(document.note.id, "n1");
        assert_eq!(document.content, "Offline body text");
        assert_eq!(document.etag.as_deref(), Some("\"e1\""));
        // Never opened, so never downloaded.
        assert!(matches!(offline.note(None, "n2").await, Fetched::Failed { cached: None, .. }));
    });
    let found = lock(&store).search("body text", NoteSource::Hackmd, "personal", None).unwrap();
    assert_eq!(found.matches.iter().map(|m| m.note_id.as_str()).collect::<Vec<_>>(), ["n1"]);
}

// hackmd-offline-cache.test.ts: "keeps the saved text of a note, and forgets notes HackMD no longer lists"
#[test]
fn saved_text_is_kept_and_unlisted_notes_are_forgotten() {
    let store = memory();
    let api = Api::new(&[
        ("GET /notes/n1", note("n1", "before")),
        ("PATCH /notes/n1", note("n1", "after the save")),
        ("GET /teams/team-a/notes/t1", note("t1", "team text")),
        ("GET /teams/team-a/notes", json!([note("t2", "")])),
    ]);
    let (service, _) = restart(&store, api.fake());
    block_on(async {
        service.note(None, "n1").await;
        service.update_note(None, "n1", &save("after the save")).await.unwrap();
        assert_eq!(content(&store, "personal", "n1").as_deref(), Some("after the save"));

        service.note(Some("team-a"), "t1").await;
        assert!(content(&store, "team-a", "t1").is_some());
        service.notes(Some("team-a")).await;
        assert_eq!(content(&store, "team-a", "t1"), None);

        api.set("GET /notes", json!([]));
        service.notes(None).await;
        assert_eq!(content(&store, "personal", "n1"), None);
    });
}

/// Answers that the test sends when it chooses.
type Held = Arc<Mutex<Vec<oneshot::Sender<Response>>>>;

fn held(held: &Held) -> Answer {
    let (send, answer) = oneshot::channel();
    held.lock().unwrap().push(send);
    async move { answer.await.map_err(|_| "dropped".to_owned()) }.boxed()
}

fn release(held: &Held) {
    for send in held.lock().unwrap().drain(..) {
        let _ = send.send(Response {
            status: 200,
            status_text: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
        });
    }
}

// hackmd-offline-cache.test.ts: "keeps the newest saved text when overlapping saves or a late re-read answer out of order"
#[test]
fn the_newest_save_wins_when_answers_arrive_out_of_order() {
    let store = memory();
    let pending: Arc<Mutex<Vec<oneshot::Sender<()>>>> = Arc::default();
    let fake = {
        let pending = pending.clone();
        Fake(Arc::new(Mutex::new(Box::new(move |request: &Request| {
            if route(request).starts_with("PATCH") {
                let input: Value =
                    serde_json::from_slice(request.body.as_deref().unwrap_or_default()).unwrap();
                let text = input["content"].as_str().unwrap_or_default().to_owned();
                let mut body = note("n1", &text);
                body["lastChangedAt"] = json!(if text == "newer" { 3 } else { 2 });
                let response = respond(&body, None);
                // The older save's answer arrives last.
                if text == "older" {
                    let (send, wait) = oneshot::channel();
                    pending.lock().unwrap().push(send);
                    return async move {
                        let _ = wait.await;
                        Ok(response)
                    }
                    .boxed();
                }
                return futures::future::ready(Ok(response)).boxed();
            }
            let stale = note("n1", "stale re-read");
            futures::future::ready(Ok(respond(&stale, Some("\"e0\"")))).boxed()
        }))))
    };
    let (service, _) = restart(&store, fake);
    block_on(async {
        let older_save = save("older");
        let mut older = pin!(service.update_note(None, "n1", &older_save));
        assert!(poll!(&mut older).is_pending());
        service.update_note(None, "n1", &save("newer")).await.unwrap();
        for send in pending.lock().unwrap().drain(..) {
            let _ = send.send(());
        }
        older.await.unwrap();
        assert_eq!(content(&store, "personal", "n1").as_deref(), Some("newer"));

        service.note_if_changed(None, "n1", "\"e-old\"").await.unwrap();
        assert_eq!(content(&store, "personal", "n1").as_deref(), Some("newer"));
    });
}

// hackmd-offline-cache.test.ts: "keeps the newest version when two reads of one note answer out of order"
#[test]
fn the_newest_version_wins_when_reads_arrive_out_of_order() {
    let store = memory();
    let gate: Held = Arc::default();
    let reads = Arc::new(Mutex::new(0));
    let fake = {
        let (gate, reads) = (gate.clone(), reads.clone());
        Fake(Arc::new(Mutex::new(Box::new(move |_: &Request| {
            let mut count = reads.lock().unwrap();
            *count += 1;
            // The first read saw the note before a remote edit and answers last.
            let (text, changed) = if *count == 1 { ("before the edit", 1) } else { ("after the edit", 2) };
            let mut body = note("n1", text);
            body["lastChangedAt"] = json!(changed);
            let response = respond(&body, Some(&format!("\"e{count}\"")));
            if *count == 1 {
                let wait = held(&gate);
                return async move {
                    wait.await?;
                    Ok(response)
                }
                .boxed();
            }
            futures::future::ready(Ok(response)).boxed()
        }))))
    };
    let (service, _) = restart(&store, fake);
    block_on(async {
        let mut first = pin!(service.note(None, "n1"));
        assert!(poll!(&mut first).is_pending());
        let Fetched::Remote(second) = service.note(None, "n1").await else {
            panic!("the second read should succeed")
        };
        assert_eq!(second.content, "after the edit");
        release(&gate);
        // The caller still gets what HackMD answered; only the cached copy keeps the newer one.
        let Fetched::Remote(first) = first.await else { panic!("the first read should succeed") };
        assert_eq!(first.content, "before the edit");
    });
    assert_eq!(content(&store, "personal", "n1").as_deref(), Some("after the edit"));
}

// hackmd-offline-cache.test.ts: "drops one account's notes when another signs in, and everything when turned off"
#[test]
fn another_account_or_turning_off_drops_the_notes() {
    let store = memory();
    let api =
        Api::new(&[("GET /me", json!({ "id": "user-1" })), ("GET /notes/n1", note("n1", "private text"))]);
    let (service, cache) = restart(&store, api.fake());
    let hackmd_notes = || lock(&store).status().unwrap().hackmd_notes;
    block_on(async {
        service.current_user().await;
        service.note(None, "n1").await;
        api.set("GET /me", json!({ "id": "user-2" }));
        service.current_user().await;
        assert_eq!(hackmd_notes(), 0);
        assert_eq!(lock(&store).meta("account_id").unwrap().as_deref(), Some("user-2"));

        service.note(None, "n1").await;
        cache.set_enabled(false);
        assert_eq!(hackmd_notes(), 0);
        service.note(None, "n1").await;
        assert_eq!(hackmd_notes(), 0);
    });
}
