//! Ported from HackDesk's `electron/src/main/hackmd-service.test.ts`; each test names the one it
//! ports. A fake [`Transport`] answers the requests.
//!
//! In HackDesk, a `fetch` that throws a plain `Error` passes its message through. Here every
//! transport failure is a network failure ("Unable to reach HackMD"), which `fetch` reports as a
//! `TypeError`. Tests that go offline therefore send reads once, so they do not wait for retries.

use super::*;
use crate::error::ErrorKind;
use crate::http::{Request, Response};
use futures::FutureExt;
use futures::channel::oneshot;
use futures::executor::block_on;
use futures::future::{BoxFuture, Shared};
use futures_timer::Delay;
use std::collections::VecDeque;
use std::pin::pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant, SystemTime};

type Answer = BoxFuture<'static, Result<Response, String>>;
type Handler = Box<dyn FnMut(&Request) -> Answer + Send>;

/// Records every request and answers with the current handler.
#[derive(Clone)]
struct Fake {
    calls: Arc<Mutex<Vec<Request>>>,
    handler: Arc<Mutex<Handler>>,
}

impl Transport for Fake {
    fn send(&self, request: Request) -> Answer {
        let answer = (self.handler.lock().unwrap())(&request);
        self.calls.lock().unwrap().push(request);
        answer
    }
}

impl Fake {
    fn new(handler: impl FnMut(&Request) -> Answer + Send + 'static) -> Self {
        Self { calls: Arc::default(), handler: Arc::new(Mutex::new(Box::new(handler))) }
    }

    /// Answers with these responses in order, then fails.
    fn queue(responses: Vec<Response>) -> Self {
        let mut responses = VecDeque::from(responses);
        Self::new(move |_| ready(responses.pop_front().ok_or_else(|| "Unexpected fetch call.".to_owned())))
    }

    fn route(&self, handler: impl FnMut(&Request) -> Answer + Send + 'static) {
        *self.handler.lock().unwrap() = Box::new(handler);
    }

    fn calls(&self) -> Vec<Request> {
        self.calls.lock().unwrap().clone()
    }

    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn call(&self, index: usize) -> Request {
        self.calls()[index].clone()
    }

    fn methods(&self) -> Vec<Method> {
        self.calls().iter().map(|c| c.method).collect()
    }
}

fn ready(result: Result<Response, String>) -> Answer {
    futures::future::ready(result).boxed()
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        207 => "Multi-Status",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "",
    }
}

fn text(status: u16, body: &str) -> Response {
    Response {
        status,
        status_text: reason(status).into(),
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
    }
}

fn json(status: u16, body: Value) -> Response {
    let mut response = text(status, &body.to_string());
    response.headers.push(("Content-Type".into(), "application/json".into()));
    response
}

fn ok(body: Value) -> Response {
    json(200, body)
}

fn with(mut response: Response, name: &str, value: &str) -> Response {
    response.headers.push((name.into(), value.into()));
    response
}

fn user() -> Response {
    ok(json!({ "id": "user", "name": "Fixture", "teams": [] }))
}

fn options() -> Options {
    Options { base_url: "https://api.test/v1".into(), timeout: Duration::from_secs(1), ..Options::default() }
}

fn service_with(fake: &Fake, options: Options) -> HackmdService {
    HackmdService::new(Arc::new(fake.clone()), || Ok("test-token".into()), options)
}

fn service(fake: &Fake) -> HackmdService {
    service_with(fake, options())
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(request.body.as_deref().unwrap_or_default()).unwrap()
}

fn failed_message<T: std::fmt::Debug>(fetched: &Fetched<T>) -> &str {
    fetched.error().expect("the read failed").message()
}

fn err<T: std::fmt::Debug>(result: Result<T>) -> String {
    result.unwrap_err().message().to_owned()
}

/// Sets a flag when dropped, to see that a cancelled request was let go.
struct OnDrop(Arc<AtomicBool>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.store(true, SeqCst);
    }
}

fn image() -> ImageUpload {
    ImageUpload { file_name: "image.png".into(), mime_type: "image/png".into(), bytes: vec![0; 4] }
}

// "bounded HackMD requests > honors Retry-After as %s before retrying a rate-limited GET"
#[test]
fn retry_after_is_honored_as_seconds_or_an_http_date() {
    let case = |hint: String, earliest: SystemTime| {
        let mut answers = 0;
        let fake = Fake::new(move |_| {
            answers += 1;
            if answers == 1 {
                return ready(Ok(with(text(429, "busy"), "Retry-After", &hint)));
            }
            assert!(SystemTime::now() >= earliest, "retried before Retry-After");
            ready(Ok(user()))
        });
        async move {
            let fetched = service(&fake).current_user().await;
            assert_eq!(fetched.data().map(|u| u.id.as_str()), Some("user"));
            assert!(fetched.error().is_none());
            assert_eq!(fake.count(), 2);
        }
    };
    let now = SystemTime::now();
    let date = httpdate::fmt_http_date(now + Duration::from_secs(2));
    let date_earliest = httpdate::parse_http_date(&date).unwrap();
    block_on(async {
        futures::join!(case("1".into(), now + Duration::from_secs(1)), case(date, date_earliest));
    });
}

// "bounded HackMD requests > does not shorten Retry-After to retry ahead of a server hint outside the budget"
#[test]
fn a_retry_after_beyond_the_budget_is_not_shortened() {
    let fake = Fake::new(|_| ready(Ok(with(text(429, "busy"), "Retry-After", "60"))));
    let fetched = block_on(service(&fake).notes(None));
    assert!(failed_message(&fetched).contains("rate limiting"));
    assert_eq!(fake.count(), 1);
}

// "bounded HackMD requests > backs off and stops after three server failures, retaining cached data"
#[test]
fn reads_back_off_and_stop_after_three_server_failures() {
    let times = Arc::new(Mutex::new(Vec::new()));
    let seen = times.clone();
    let mut first = true;
    let fake = Fake::new(move |_| {
        if std::mem::take(&mut first) {
            return ready(Ok(user()));
        }
        seen.lock().unwrap().push(Instant::now());
        ready(Ok(text(503, "busy")))
    });
    let service = service(&fake);
    block_on(service.current_user());
    let fetched = block_on(service.current_user());
    assert!(failed_message(&fetched).contains("having trouble"));
    assert_eq!(fetched.data().map(|u| u.id.as_str()), Some("user"));
    let times = times.lock().unwrap();
    assert_eq!(times.len(), 3);
    assert!(times[1] - times[0] >= Duration::from_millis(200));
    assert!(times[2] - times[1] >= Duration::from_millis(900));
}

// "bounded HackMD requests > retries a transient network failure"
#[test]
fn a_network_failure_is_retried() {
    let mut first = true;
    let fake = Fake::new(move |_| {
        if std::mem::take(&mut first) { ready(Err("fetch failed".into())) } else { ready(Ok(user())) }
    });
    assert!(matches!(block_on(service(&fake).current_user()), Fetched::Remote(_)));
    assert_eq!(fake.count(), 2);
}

// "bounded HackMD requests > does not retry a permanent %i read failure"
#[test]
fn permanent_read_failures_are_not_retried() {
    for status in [401, 403, 404] {
        let fake = Fake::new(move |_| ready(Ok(text(status, ""))));
        assert!(block_on(service(&fake).note(None, "note")).error().is_some());
        assert_eq!(fake.count(), 1, "{status}");
    }
}

// "bounded HackMD requests > cancels a backoff immediately without returning offline cached data"
#[test]
fn dropping_a_read_cancels_its_backoff() {
    let mut first = true;
    let fake = Fake::new(move |_| {
        if std::mem::take(&mut first) {
            ready(Ok(user()))
        } else {
            ready(Ok(with(text(429, "busy"), "Retry-After", "10")))
        }
    });
    let service = service(&fake);
    block_on(service.current_user());
    // The second read waits ten seconds to retry; dropping it ends the wait with no result.
    assert!(service.current_user().now_or_never().is_none());
    assert_eq!(fake.count(), 2);
}

// "bounded HackMD requests > bounds the whole read, including a stalled fetch"
#[test]
fn the_read_budget_bounds_a_stalled_request() {
    let fake = Fake::new(|_| futures::future::pending().boxed());
    let started = Instant::now();
    let options = Options { read_budget: Duration::from_millis(50), ..options() };
    let fetched = block_on(service_with(&fake, options).current_user());
    assert!(failed_message(&fetched).contains("too long"));
    assert!(started.elapsed() < Duration::from_millis(900), "stopped by the budget, not the timeout");
    assert_eq!(fake.count(), 1);
}

// "bounded HackMD requests > lets an upload outlive the ordinary request timeout and sends its bytes only once"
#[test]
fn an_upload_may_outlive_the_ordinary_timeout() {
    let fake = Fake::new(|_| {
        async {
            Delay::new(Duration::from_millis(50)).await;
            Ok(ok(json!({ "data": { "link": "https://assets.test/image.png" } })))
        }
        .boxed()
    });
    let options = Options {
        timeout: Duration::from_millis(10),
        upload_timeout: Duration::from_millis(100),
        ..options()
    };
    let link = block_on(service_with(&fake, options).upload_note_image("note", &image()));
    assert_eq!(link.unwrap(), "https://assets.test/image.png");
    assert_eq!(fake.count(), 1);
}

// "bounded HackMD requests > does not resend a timed-out upload and reports its uncertain server outcome"
#[test]
fn a_timed_out_upload_is_not_resent() {
    let fake = Fake::new(|_| futures::future::pending().boxed());
    let options = Options { upload_timeout: Duration::from_millis(50), ..options() };
    let result = block_on(service_with(&fake, options).upload_note_image("note", &image()));
    assert!(err(result).contains("It may have reached HackMD"));
    assert_eq!(fake.count(), 1);
}

// "bounded HackMD requests > cancels an in-flight upload without retrying it"
#[test]
fn dropping_an_upload_cancels_it_without_a_retry() {
    let released = Arc::new(AtomicBool::new(false));
    let flag = released.clone();
    let fake = Fake::new(move |_| {
        let guard = OnDrop(flag.clone());
        async move {
            let _guard = guard;
            futures::future::pending::<()>().await;
            unreachable!()
        }
        .boxed()
    });
    let service = service(&fake);
    assert!(service.upload_note_image("note", &image()).now_or_never().is_none());
    assert!(released.load(SeqCst));
    assert_eq!(fake.count(), 1);
}

// "bounded HackMD requests > never retries POST, PATCH, PUT or DELETE failures"
#[test]
fn writes_are_never_retried() {
    let fake = Fake::new(|_| ready(Ok(text(503, "busy"))));
    let service = service(&fake);
    block_on(async {
        assert!(err(service.create_note(None, &CreateNote::default()).await).contains("having trouble"));
        assert!(
            err(service.update_note(None, "note", &UpdateNote::default()).await).contains("having trouble")
        );
        assert!(err(service.update_folder_order(None, &FolderOrder::new()).await).contains("having trouble"));
        assert!(err(service.delete_note(None, "note").await).contains("having trouble"));
    });
    assert_eq!(fake.methods(), [Method::Post, Method::Patch, Method::Put, Method::Delete]);
}

// "hackmd-service DTO mapping > maps swagger NoteType fields to NoteSummary"
#[test]
fn note_fields_are_mapped() {
    let note = map::note(&json!({
        "id": "note-id", "title": "Roadmap", "description": "Q2 plan", "tags": ["planning", "team", 42],
        "lastChangedAt": 1_700_000_000, "createdAt": 1_700_000_000_500_i64, "publishedAt": 1_700_000_010,
        "tagsUpdatedAt": 1_700_000_020, "titleUpdatedAt": 1_700_000_030,
        "lastChangeUser": { "name": "Reviewer", "userPath": "reviewer", "photo": "https://cdn.test/reviewer.png", "biography": "Docs reviewer" },
        "content": "# Roadmap", "publishLink": "https://hackmd.io/s/note-id", "shortId": "short-id",
        "permalink": "https://hackmd.io/@team/short-id", "teamPath": "engineering", "userPath": "michael",
        "publishType": "view", "readPermission": "guest", "writePermission": "signed_in",
        "folderPaths": [{ "id": "folder-id", "name": "Projects", "icon": "folder", "color": "#27a", "parentId": "root", "clientId": "local-folder" }],
    }));
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        note,
        Note {
            id: "note-id".into(),
            title: "Roadmap".into(),
            description: "Q2 plan".into(),
            tags: vec!["planning".into(), "team".into()],
            updated_at_millis: Some(1_700_000_000_000),
            created_at_millis: Some(1_700_000_000_500),
            published_at_millis: Some(1_700_000_010_000),
            tags_updated_at_millis: Some(1_700_000_020_000),
            title_updated_at_millis: Some(1_700_000_030_000),
            content: some("# Roadmap"),
            publish_link: "https://hackmd.io/s/note-id".into(),
            short_id: "short-id".into(),
            permalink: some("https://hackmd.io/@team/short-id"),
            team_path: some("engineering"),
            user_path: some("michael"),
            publish_type: PublishType::View,
            read_permission: Permission::Guest,
            write_permission: Permission::SignedIn,
            last_change_user: Some(UserProfile {
                name: "Reviewer".into(),
                username: "reviewer".into(),
                photo: some("https://cdn.test/reviewer.png"),
                biography: some("Docs reviewer"),
            }),
            folder_paths: vec![FolderPath {
                id: "folder-id".into(),
                name: "Projects".into(),
                icon: some("folder"),
                color: some("#27a"),
                parent_id: some("root"),
                client_id: some("local-folder"),
            }],
        }
    );
}

// "hackmd-service DTO mapping > maps swagger Team and User fields"
#[test]
fn team_and_user_fields_are_mapped() {
    let some = |s: &str| Some(s.to_owned());
    let team = map::team(&json!({
        "id": "team-id", "ownerId": "owner-id", "name": "Engineering", "logo": "https://cdn.test/logo.png",
        "path": "engineering", "description": "Product engineering", "visibility": "public", "upgraded": true,
        "createdAt": 1_700_000_000,
    }));
    assert_eq!(
        team,
        Team {
            id: "team-id".into(),
            owner_id: some("owner-id"),
            name: "Engineering".into(),
            logo: some("https://cdn.test/logo.png"),
            path: "engineering".into(),
            description: some("Product engineering"),
            visibility: Visibility::Public,
            upgraded: true,
            created_at_millis: Some(1_700_000_000_000),
        }
    );
    let user = map::user(&json!({
        "id": "user-id", "email": "user@example.com", "name": "Michael", "userPath": "michael",
        "photo": "https://cdn.test/me.png", "upgraded": true,
        "teams": [{ "id": "team-id", "path": "engineering", "name": "Engineering" }],
    }));
    assert_eq!(
        (user.id.as_str(), user.email.as_deref(), user.name.as_str(), user.username.as_str()),
        ("user-id", Some("user@example.com"), "Michael", "michael")
    );
    assert_eq!((user.photo.as_deref(), user.upgraded), (Some("https://cdn.test/me.png"), true));
    let team = &user.teams[0];
    assert_eq!(
        (team.id.as_str(), team.path.as_str(), team.name.as_str()),
        ("team-id", "engineering", "Engineering")
    );
}

// "hackmd-service DTO mapping > maps OpenAPI folder fields to FolderSummary"
#[test]
fn folder_fields_are_mapped() {
    let folder = map::folder(&json!({
        "id": "folder-1", "name": "Projects", "description": "Active work", "icon": "1F525", "color": "#FF6B6B",
        "parentFolderId": "root-folder", "createdAt": 1_700_000_000, "updatedAt": 1_700_000_050,
    }));
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        folder,
        Folder {
            id: "folder-1".into(),
            name: "Projects".into(),
            description: some("Active work"),
            icon: some("1F525"),
            color: some("#FF6B6B"),
            parent_id: some("root-folder"),
            client_id: None,
            created_at_millis: Some(1_700_000_000_000),
            updated_at_millis: Some(1_700_000_050_000),
        }
    );
}

// "hackmd-service DTO mapping > normalizes timestamps, nested note responses, and common HackMD errors"
#[test]
fn timestamps_wrapped_notes_and_common_errors_are_read() {
    assert_eq!(map::to_millis(&json!(1_700_000_000)), Some(1_700_000_000_000));
    assert_eq!(map::to_millis(&json!(1_700_000_000_500_i64)), Some(1_700_000_000_500));
    assert_eq!(map::to_millis(&json!("1700000000")), Some(1_700_000_000_000));
    assert_eq!(map::to_millis(&json!("not-a-date")), None);
    assert_eq!(map::unwrap_response(json!({ "note": { "id": "nested" } })), json!({ "id": "nested" }));
    assert_eq!(
        crate::error_message(401, "Unauthorized", None),
        "Your HackMD API token is invalid or expired."
    );
    assert!(crate::error_message(429, "Too Many Requests", None).contains("rate limiting"));
}

// "hackmd-service DTO mapping > explains HackMD error bodies without hiding auth and server failures"
#[test]
fn error_bodies_are_explained_except_for_sign_in_and_server_failures() {
    let message = |status, text, body: Value| crate::error_message(status, text, Some(&body));
    let quota = json!({ "error": { "code": "quota_exceeded", "message": "Free plan note limit reached.", "upgradeUrl": "https://hackmd.io/pricing" } });
    assert_eq!(
        message(429, "Too Many Requests", quota),
        "Your HackMD workspace has reached its quota. Free plan note limit reached."
    );
    assert!(
        message(429, "Too Many Requests", json!({ "error": "Too many requests" })).contains("rate limiting")
    );
    let invalid = json!({
        "message": "Validation Failed",
        "details": { "title": { "message": "Title is too long", "value": "x" }, "permalink": { "message": "Invalid permalink" } },
    });
    assert_eq!(
        message(422, "Unprocessable Entity", invalid),
        "HackMD rejected the request: title: Title is too long; permalink: Invalid permalink"
    );
    assert_eq!(
        message(409, "Conflict", json!({ "error": "Permalink is already taken" })),
        "HackMD rejected the request: Permalink is already taken"
    );
    assert_eq!(
        message(400, "Bad Request", json!({ "error_code": "invalid_base", "message": "Unknown version" })),
        "HackMD rejected the request: Unknown version"
    );
    assert_eq!(crate::error_message(413, "Payload Too Large", None), "The file is too large for HackMD.");
    let long = message(400, "Bad Request", json!({ "error": "x".repeat(400) }));
    assert_eq!(long.chars().count(), "HackMD rejected the request: ".len() + 301);
    assert_eq!(
        message(401, "Unauthorized", json!({ "error": "token abc" })),
        "Your HackMD API token is invalid or expired."
    );
    assert!(
        message(500, "Internal Server Error", json!({ "error": "stack trace" })).contains("having trouble")
    );
}

// "hackmd-service request mapping > maps list/get/history requests with auth headers and escaped path segments"
#[test]
fn reads_send_the_token_and_escape_path_segments() {
    let fake = Fake::queue(vec![
        ok(json!([{ "id": "history-note", "title": "History", "lastChangedAt": 300 }])),
        ok(json!({ "id": "note/id?", "title": "Escaped", "content": "# Escaped" })),
    ]);
    let service = service(&fake);
    let history = block_on(service.history(25));
    let note = block_on(service.note(None, "note/id?"));
    assert_eq!(fake.call(0).url, "https://api.test/v1/history?limit=25");
    assert_eq!(fake.call(0).header("Authorization"), Some("Bearer test-token"));
    assert_eq!(fake.call(1).url, "https://api.test/v1/notes/note%2Fid%3F");
    assert!(matches!(&history, Fetched::Remote(notes) if notes[0].id == "history-note"));
    assert!(matches!(&note, Fetched::Remote(d) if d.note.id == "note/id?" && d.content == "# Escaped"));
}

// "hackmd-service request mapping > reports a missing note only for 404, keeping other read failures temporary"
#[test]
fn only_a_404_reports_a_missing_note() {
    let unavailable = || json(503, json!({ "message": "Unavailable" }));
    let fake = Fake::queue(vec![
        ok(json!({ "id": "cached", "title": "Cached", "content": "Cached body" })),
        json(404, json!({ "message": "Not Found" })),
        unavailable(),
        unavailable(),
        unavailable(),
    ]);
    let service = service(&fake);
    block_on(service.note(None, "cached"));
    let gone = block_on(service.note(None, "cached"));
    assert_eq!(failed_message(&gone), NOTE_NOT_FOUND);
    assert_eq!(gone.data().map(|d| d.note.id.as_str()), Some("cached"));
    let other = block_on(service.note(None, "other"));
    assert!(failed_message(&other).contains("having trouble"));
    assert!(other.data().is_none());
}

// "hackmd-service request mapping > maps team note creation body and nested note response"
#[test]
fn a_team_note_is_created_from_a_wrapped_response() {
    let fake = Fake::queue(vec![ok(
        json!({ "note": { "id": "team-note", "title": "Team Note", "content": "# Team Note", "teamPath": "engineering" } }),
    )]);
    let input = CreateNote {
        title: Some("Team Note".into()),
        content: Some("# Team Note".into()),
        parent_folder_id: Some("folder-1".into()),
        ..CreateNote::default()
    };
    let created = block_on(service(&fake).create_note(Some("engineering"), &input)).unwrap();
    let call = fake.call(0);
    assert_eq!(
        (call.url.as_str(), call.method),
        ("https://api.test/v1/teams/engineering/notes", Method::Post)
    );
    assert_eq!(call.header("Authorization"), Some("Bearer test-token"));
    assert_eq!(call.header("Content-Type"), Some("application/json"));
    assert_eq!(
        body(&call),
        json!({ "title": "Team Note", "content": "# Team Note", "parentFolderId": "folder-1" })
    );
    assert_eq!(
        (created.note.id.as_str(), created.note.title.as_str(), created.content.as_str()),
        ("team-note", "Team Note", "# Team Note")
    );
    assert_eq!(created.note.team_path.as_deref(), Some("engineering"));
}

// "hackmd-service request mapping > maps full note creation fields and image upload multipart body"
#[test]
fn every_note_field_is_sent_and_images_go_as_multipart() {
    let fake = Fake::queue(vec![
        ok(json!({ "note": { "id": "note-1", "title": "Spec", "content": "# Spec" } })),
        ok(json!({ "data": { "link": "https://cdn.test/spec.png" } })),
    ]);
    let service = service(&fake);
    let input = CreateNote {
        title: Some("Spec".into()),
        description: Some("API spec".into()),
        tags: Some(vec!["api".into(), "desktop".into()]),
        content: Some("# Spec".into()),
        read_permission: Some(Permission::SignedIn),
        write_permission: Some(Permission::Owner),
        comment_permission: Some(CommentPermission::SignedInUsers),
        suggest_edit_permission: Some(SuggestEditPermission::Owners),
        note_features: json!({ "custom": true }).as_object().cloned(),
        permalink: Some("spec".into()),
        parent_folder_id: Some("folder-1".into()),
        origin: Some("hackdesk".into()),
    };
    block_on(service.create_note(None, &input)).unwrap();
    let upload =
        ImageUpload { file_name: "diagram.png".into(), mime_type: "image/png".into(), bytes: vec![1, 2, 3] };
    let link = block_on(service.upload_note_image("note-1", &upload)).unwrap();

    let create = fake.call(0);
    assert_eq!((create.url.as_str(), create.method), ("https://api.test/v1/notes", Method::Post));
    assert_eq!(
        body(&create),
        json!({
            "title": "Spec", "description": "API spec", "tags": ["api", "desktop"], "content": "# Spec",
            "readPermission": "signed_in", "writePermission": "owner", "commentPermission": "signed_in_users",
            "suggestEditPermission": "owners", "noteFeatures": { "custom": true }, "permalink": "spec",
            "parentFolderId": "folder-1", "origin": "hackdesk",
        })
    );
    let image = fake.call(1);
    assert_eq!((image.url.as_str(), image.method), ("https://api.test/v1/notes/note-1/images", Method::Post));
    assert_eq!(image.header("Authorization"), Some("Bearer test-token"));
    assert!(image.header("Content-Type").unwrap().starts_with("multipart/form-data; boundary="));
    let sent = image.body.unwrap();
    let head = "Content-Disposition: form-data; name=\"image\"; filename=\"diagram.png\"\r\nContent-Type: image/png\r\n\r\n";
    let at = sent.windows(head.len()).position(|w| w == head.as_bytes()).expect("the image part");
    assert_eq!(&sent[at + head.len()..at + head.len() + 3], [1, 2, 3]);
    assert_eq!(link, "https://cdn.test/spec.png");
}

// "hackmd-service request mapping > fetches the note after PATCH returns 202 without a body"
#[test]
fn a_bodiless_202_save_reads_the_note_again() {
    let fake = Fake::queue(vec![
        text(202, ""),
        ok(json!({ "id": "note-1", "title": "Updated", "content": "# Updated" })),
    ]);
    let input = UpdateNote {
        title: Some("Updated".into()),
        content: Some("# Updated".into()),
        parent_folder_id: Some(Some("folder-2".into())),
        ..UpdateNote::default()
    };
    let updated = block_on(service(&fake).update_note(None, "note-1", &input)).unwrap();
    assert_eq!(fake.count(), 2);
    let save = fake.call(0);
    assert_eq!((save.url.as_str(), save.method), ("https://api.test/v1/notes/note-1", Method::Patch));
    assert_eq!(
        body(&save),
        json!({ "title": "Updated", "content": "# Updated", "parentFolderId": "folder-2" })
    );
    let read = fake.call(1);
    assert_eq!((read.url.as_str(), read.method), ("https://api.test/v1/notes/note-1", Method::Get));
    assert_eq!((updated.note.id.as_str(), updated.content.as_str()), ("note-1", "# Updated"));
}

// "hackmd-service request mapping > keeps the ETag from note reads and skips the body on 304"
#[test]
fn reads_keep_the_etag_and_a_304_has_no_note() {
    let fake = Fake::queue(vec![
        with(ok(json!({ "id": "note-1", "title": "Note", "content": "Body" })), "ETag", "W/\"1\""),
        with(text(304, ""), "ETag", "W/\"1\""),
        with(ok(json!({ "id": "note-1", "title": "Note", "content": "Changed" })), "ETag", "W/\"2\""),
        json(404, json!({ "message": "Not Found" })),
    ]);
    let service = service(&fake);
    let read = block_on(service.note(None, "note-1"));
    assert!(
        matches!(&read, Fetched::Remote(d) if d.content == "Body" && d.etag.as_deref() == Some("W/\"1\""))
    );
    assert_eq!(block_on(service.note_if_changed(None, "note-1", "W/\"1\"")).unwrap(), None);
    assert_eq!(fake.call(1).header("Authorization"), Some("Bearer test-token"));
    assert_eq!(fake.call(1).header("If-None-Match"), Some("W/\"1\""));
    let changed = block_on(service.note_if_changed(Some("team a"), "note-1", "W/\"1\"")).unwrap().unwrap();
    assert_eq!((changed.content.as_str(), changed.etag.as_deref()), ("Changed", Some("W/\"2\"")));
    assert_eq!(fake.call(2).url, "https://api.test/v1/teams/team%20a/notes/note-1");
    assert_eq!(err(block_on(service.note_if_changed(None, "note-1", "W/\"2\""))), NOTE_NOT_FOUND);
}

// "hackmd-service request mapping > fails a conditional read that is not 304 and has no note"
#[test]
fn a_conditional_read_without_a_note_fails() {
    let fake = Fake::queue(vec![text(200, "")]);
    assert_eq!(
        err(block_on(service(&fake).note_if_changed(None, "note-1", "W/\"1\""))),
        "HackMD returned an empty note."
    );
}

// "hackmd-service request mapping > keeps the ETag from the read after a 202 PATCH"
#[test]
fn a_202_save_keeps_the_etag_of_the_read() {
    let fake = Fake::queue(vec![
        text(202, ""),
        with(ok(json!({ "id": "note-1", "title": "Note", "content": "Saved" })), "ETag", "W/\"3\""),
    ]);
    let input = UpdateNote { content: Some("Saved".into()), ..UpdateNote::default() };
    let saved = block_on(service(&fake).update_note(None, "note-1", &input)).unwrap();
    assert_eq!((saved.content.as_str(), saved.etag.as_deref()), ("Saved", Some("W/\"3\"")));
}

// "hackmd-service request mapping > restores a personal note from the trash"
#[test]
fn a_personal_note_is_restored_from_the_trash() {
    let fake = Fake::queue(vec![text(204, "")]);
    block_on(service(&fake).restore_note("note/1")).unwrap();
    assert_eq!(
        (fake.call(0).url.as_str(), fake.call(0).method),
        ("https://api.test/v1/trash/note%2F1/restore", Method::Put)
    );
}

// "hackmd-service request mapping > lists the trash newest first with seconds and nullable removal dates"
#[test]
fn the_trash_lists_newest_first() {
    let fake = Fake::queue(vec![ok(json!([
        { "id": "old", "title": "Old", "tags": ["a", 1], "deletedAt": 1_760_000_000, "ownerId": "u", "teamId": null, "permanentDeletedAt": 1_762_592_000 },
        { "id": "new", "title": "", "tags": [], "deletedAt": 1_760_500_000_000_i64, "ownerId": "u", "teamId": null, "permanentDeletedAt": null },
    ]))]);
    let trash = block_on(service(&fake).trash(None)).unwrap();
    assert_eq!(
        trash,
        [
            TrashedNote {
                id: "new".into(),
                title: "".into(),
                tags: vec![],
                deleted_at_millis: Some(1_760_500_000_000),
                permanent_delete_at_millis: None,
            },
            TrashedNote {
                id: "old".into(),
                title: "Old".into(),
                tags: vec!["a".into()],
                deleted_at_millis: Some(1_760_000_000_000),
                permanent_delete_at_millis: Some(1_762_592_000_000),
            },
        ]
    );
    assert_eq!(fake.call(0).url, "https://api.test/v1/trash");
}

// "hackmd-service request mapping > lists team trash with an encoded team path"
#[test]
fn team_trash_escapes_the_team_path() {
    let fake = Fake::queue(vec![ok(json!([]))]);
    assert_eq!(block_on(service(&fake).trash(Some("team/with space"))).unwrap(), []);
    assert_eq!(fake.call(0).url, "https://api.test/v1/teams/team%2Fwith%20space/trash");
}

// "hackmd-service request mapping > reports team trash as admin-only on 403"
#[test]
fn team_trash_is_admin_only() {
    let fake = Fake::queue(vec![json(403, json!({ "errorCode": "forbidden", "message": "No" }))]);
    assert_eq!(err(block_on(service(&fake).trash(Some("team-a")))), TEAM_TRASH_FORBIDDEN);
}

// "hackmd-service request mapping > restores notes in one batch and reads a 207 partial result"
#[test]
fn a_batch_restore_reads_a_partial_result() {
    let fake = Fake::queue(vec![json(
        207,
        json!({
            "note-1": { "status": "success" },
            "note-2": { "status": "failure", "reason": "NOT_FOUND" },
            "note-3": { "status": "failure", "reason": "SOMETHING_NEW" },
            "extra": { "status": "success" },
        }),
    )]);
    let ids: Vec<String> = ["note-1", "note-2", "note-3", "note-4"].map(String::from).to_vec();
    let restored = block_on(service(&fake).restore_notes(&ids)).unwrap();
    assert_eq!(
        restored,
        BTreeMap::from([
            ("note-1".into(), Restored::Success),
            ("note-2".into(), Restored::Failure(RestoreFailure::NotFound)),
            ("note-3".into(), Restored::Failure(RestoreFailure::Unknown)),
            ("note-4".into(), Restored::Failure(RestoreFailure::Unknown)),
        ])
    );
    let call = fake.call(0);
    assert_eq!((call.url.as_str(), call.method), ("https://api.test/v1/trash/batch-restore", Method::Put));
    assert_eq!(body(&call), json!({ "noteIds": ["note-1", "note-2", "note-3", "note-4"] }));
}

// "hackmd-service request mapping > does not retry a failed batch restore"
#[test]
fn a_failed_batch_restore_is_not_retried() {
    let fake = Fake::queue(vec![json(503, json!({ "message": "Unavailable" }))]);
    assert!(err(block_on(service(&fake).restore_notes(&["note-1".into()]))).contains("having trouble"));
    assert_eq!(fake.count(), 1);
}

// "hackmd-service request mapping > drops cached notes and the restored note after a batch restore"
#[test]
fn a_batch_restore_drops_the_cached_list_and_note() {
    let failure = || json(400, json!({ "message": "Bad" }));
    let fake = Fake::queue(vec![
        ok(json!([{ "id": "kept", "title": "Kept" }])),
        ok(json!({ "id": "note-1", "title": "Gone", "content": "Body" })),
        ok(json!({ "note-1": { "status": "success" } })),
        failure(),
        failure(),
    ]);
    let service = service(&fake);
    block_on(async {
        service.notes(None).await;
        service.note(None, "note-1").await;
        service.restore_notes(&["note-1".into()]).await.unwrap();
        assert!(matches!(service.notes(None).await, Fetched::Failed { cached: None, .. }));
        assert!(matches!(service.note(None, "note-1").await, Fetched::Failed { cached: None, .. }));
    });
}

// "hackmd-service request mapping > lists note comments with their threads, anchors and actors"
#[test]
fn comments_come_with_threads_anchors_and_actors() {
    let head = json!({
        "id": "c-1", "threadId": "t-1", "actor": { "kind": "user", "userId": "u", "displayName": "Ada" },
        "body": "Should this be Q4?", "contentType": "plain_text",
        "commentState": { "status": "open", "reason": null, "actedBy": null, "actedAt": null }, "isPinned": false,
        "anchor": { "offset": 4, "length": 9 }, "currentAnchor": { "offset": 6, "length": 9 }, "excerpt": "ship date",
        "reactions": [], "createdAt": 1_760_000_000_000_i64, "updatedAt": 1_760_000_000_000_i64, "isThreadHead": true,
        "replyCount": 1, "threadState": { "status": "hidden", "reason": "resolved", "sourceCommentId": "c-1" },
    });
    let mut reply = head.clone();
    reply["id"] = json!("c-2");
    reply["actor"] = json!({ "kind": "deleted_user" });
    reply["body"] = json!("  Yes  ");
    reply["anchor"] = Value::Null;
    reply["currentAnchor"] = json!({ "offset": -1, "length": 2 });
    reply["excerpt"] = Value::Null;
    reply["isThreadHead"] = json!(false);
    reply.as_object_mut().unwrap().remove("threadState");
    let fake = Fake::queue(vec![ok(
        json!({ "comments": [head, reply], "pagination": { "page": 2, "limit": 100, "hasNext": true } }),
    )]);
    let page = block_on(service(&fake).note_comments("note/1", Some(2))).unwrap();
    assert_eq!((page.page, page.has_next), (2, true));
    assert_eq!(
        page.comments[0],
        Comment {
            id: "c-1".into(),
            thread_id: "t-1".into(),
            actor: CommentActor { kind: ActorKind::User, display_name: Some("Ada".into()) },
            body: "Should this be Q4?".into(),
            status: CommentStatus::Open,
            status_reason: None,
            is_thread_head: true,
            thread_status: Some(CommentStatus::Hidden),
            thread_status_reason: Some("resolved".into()),
            anchor: Some(Anchor { offset: 4, length: 9 }),
            current_anchor: Some(Anchor { offset: 6, length: 9 }),
            excerpt: Some("ship date".into()),
            created_at_millis: Some(1_760_000_000_000),
            updated_at_millis: Some(1_760_000_000_000),
        }
    );
    let reply = &page.comments[1];
    assert_eq!(reply.id, "c-2");
    assert_eq!(reply.actor, CommentActor { kind: ActorKind::DeletedUser, display_name: None });
    assert_eq!((reply.body.as_str(), reply.is_thread_head, reply.thread_status), ("  Yes  ", false, None));
    assert_eq!((reply.anchor, reply.current_anchor, reply.excerpt.as_deref()), (None, None, None));
    assert_eq!(fake.call(0).url, "https://api.test/v1/notes/note%2F1/comments?page=2&limit=100&sort=asc");
}

// "hackmd-service request mapping > reports comments as unavailable on %i"
#[test]
fn comments_are_unavailable_on_403_or_404() {
    for status in [403, 404] {
        let fake =
            Fake::queue(vec![json(status, json!({ "errorCode": "forbidden", "message": "No access" }))]);
        assert_eq!(err(block_on(service(&fake).note_comments("note-1", None))), COMMENTS_UNAVAILABLE);
    }
}

// "hackmd-service request mapping > resolves with PUT, reopens with DELETE and reports a conflict"
#[test]
fn threads_resolve_with_put_and_reopen_with_delete() {
    let fake = Fake::queue(vec![
        ok(json!({ "comment": {}, "cascade": { "threadId": "t-1" } })),
        ok(json!({ "comment": {}, "cascade": null })),
        json(
            409,
            json!({ "errorCode": "already_resolved", "message": "Already resolved", "commentState": {} }),
        ),
        json(403, json!({ "errorCode": "forbidden", "message": "No" })),
    ]);
    let service = service(&fake);
    block_on(async {
        assert_eq!(service.set_comment_resolved("note-1", "c-1", true).await, Ok(Resolution::Updated));
        assert_eq!(service.set_comment_resolved("note-1", "c-1", false).await, Ok(Resolution::Updated));
        assert_eq!(service.set_comment_resolved("note-1", "c-1", true).await, Ok(Resolution::Conflict));
        assert_eq!(
            err(service.set_comment_resolved("note-1", "c-1", true).await),
            "You can't resolve comments on this note."
        );
    });
    assert_eq!(fake.methods(), [Method::Put, Method::Delete, Method::Put, Method::Put]);
    assert_eq!(fake.call(0).url, "https://api.test/v1/notes/note-1/comments/c-1/resolution");
}

// "hackmd-service request mapping > does not retry a failed comment resolution"
#[test]
fn a_failed_resolution_is_not_retried() {
    let fake = Fake::queue(vec![json(503, json!({ "message": "Unavailable" }))]);
    assert!(
        err(block_on(service(&fake).set_comment_resolved("note-1", "c-1", true))).contains("having trouble")
    );
    assert_eq!(fake.count(), 1);
}

// "hackmd-service request mapping > returns the created note from a 207 partial create"
#[test]
fn a_207_create_returns_the_note() {
    let fake = Fake::queue(vec![json(
        207,
        json!({ "note": { "id": "partial", "title": "Partial", "content": "" }, "error": "Folder not found" }),
    )]);
    let input = CreateNote {
        title: Some("Partial".into()),
        parent_folder_id: Some("missing".into()),
        ..CreateNote::default()
    };
    assert_eq!(block_on(service(&fake).create_note(None, &input)).unwrap().note.id, "partial");
}

// "hackmd-service request mapping > surfaces the reason from a failed write"
#[test]
fn a_failed_write_explains_why() {
    let quota = json!({ "error": { "code": "quota_exceeded", "message": "Note limit reached.", "upgradeUrl": "https://hackmd.io/pricing" } });
    let fake = Fake::queue(vec![json(429, quota), text(409, "not json")]);
    let service = service(&fake);
    let input = CreateNote { title: Some("Over quota".into()), ..CreateNote::default() };
    assert_eq!(
        err(block_on(service.create_note(None, &input))),
        "Your HackMD workspace has reached its quota. Note limit reached."
    );
    let input = UpdateNote { permalink: Some("taken".into()), ..UpdateNote::default() };
    assert_eq!(err(block_on(service.update_note(None, "note-1", &input))), "HackMD returned 409 Conflict.");
}

// "hackmd-service request mapping > maps team PATCH and DELETE requests"
#[test]
fn team_notes_are_saved_and_deleted_under_the_team() {
    let fake = Fake::queue(vec![
        ok(json!({ "note": { "id": "note-1", "title": "Team Updated", "content": "# Team Updated" } })),
        text(204, ""),
    ]);
    let service = service(&fake);
    let input = UpdateNote {
        title: Some("Team Updated".into()),
        content: Some("# Team Updated".into()),
        description: Some("Updated description".into()),
        tags: Some(vec!["team".into()]),
        permalink: Some("team-updated".into()),
        read_permission: Some(Permission::SignedIn),
        write_permission: Some(Permission::Owner),
        parent_folder_id: Some(Some("folder-2".into())),
    };
    block_on(service.update_note(Some("engineering"), "note-1", &input)).unwrap();
    block_on(service.delete_note(Some("engineering"), "note-1")).unwrap();
    let save = fake.call(0);
    assert_eq!(
        (save.url.as_str(), save.method),
        ("https://api.test/v1/teams/engineering/notes/note-1", Method::Patch)
    );
    assert_eq!(
        body(&save),
        json!({
            "title": "Team Updated", "content": "# Team Updated", "description": "Updated description", "tags": ["team"],
            "permalink": "team-updated", "readPermission": "signed_in", "writePermission": "owner", "parentFolderId": "folder-2",
        })
    );
    let delete = fake.call(1);
    assert_eq!(
        (delete.url.as_str(), delete.method),
        ("https://api.test/v1/teams/engineering/notes/note-1", Method::Delete)
    );
}

// "hackmd-service request mapping > validates a token without reading the stored token"
#[test]
fn a_pasted_token_is_checked_without_the_stored_one() {
    let fake = Fake::queue(vec![ok(
        json!({ "id": "user-id", "name": "Michael", "userPath": "michael", "photo": "", "email": "michael@example.com", "teams": [] }),
    )]);
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    let service = HackmdService::new(
        Arc::new(fake.clone()),
        move || {
            counter.fetch_add(1, SeqCst);
            Ok("stored-token".into())
        },
        options(),
    );
    let user = block_on(service.validate_token(" pasted-token ")).unwrap();
    assert_eq!(reads.load(SeqCst), 0);
    assert_eq!(fake.call(0).url, "https://api.test/v1/me");
    assert_eq!(fake.call(0).header("Authorization"), Some("Bearer pasted-token"));
    assert_eq!((user.id.as_str(), user.username.as_str()), ("user-id", "michael"));
}

// "hackmd-service request mapping > maps folder list/create/order/update/delete requests"
#[test]
fn folders_are_listed_created_ordered_updated_and_deleted() {
    let fake = Fake::queue(vec![
        ok(json!([{ "id": "folder-2", "name": "Zeta" }, { "id": "folder-1", "name": "Alpha" }])),
        ok(json!({ "root": ["folder-1"] })),
        ok(json!({ "id": "folder-1", "name": "Alpha", "description": "Personal folder" })),
        ok(json!({ "id": "team-folder", "name": "Team Folder" })),
        ok(json!({ "folder": { "id": "folder-3", "name": "Roadmap", "parentFolderId": "folder-1" } })),
        text(204, ""),
        ok(
            json!({ "id": "folder-3", "name": "Roadmap Updated", "description": "Updated", "icon": "1F4C1", "color": "#2F80ED" }),
        ),
        ok(json!({ "id": "folder-3", "name": "Team Roadmap Updated" })),
        text(204, ""),
    ]);
    let service = service(&fake);
    block_on(async {
        let folders = service.folders(None).await;
        let names: Vec<_> =
            folders.data().unwrap().iter().map(|f| (f.id.as_str(), f.name.as_str())).collect();
        assert_eq!(names, [("folder-1", "Alpha"), ("folder-2", "Zeta")]);
        assert_eq!(
            service.folder_order(None).await,
            Fetched::Remote(FolderOrder::from([("root".into(), vec!["folder-1".into()])]))
        );
        let personal = service.folder(None, "folder-1").await.into_data().unwrap();
        assert_eq!(
            (personal.id.as_str(), personal.description.as_deref()),
            ("folder-1", Some("Personal folder"))
        );
        let team = service.folder(Some("engineering"), "team-folder").await.into_data().unwrap();
        assert_eq!((team.id.as_str(), team.name.as_str()), ("team-folder", "Team Folder"));
        let input = CreateFolder {
            name: "Roadmap".into(),
            parent_folder_id: Some("folder-1".into()),
            ..CreateFolder::default()
        };
        let created = service.create_folder(None, &input).await.unwrap();
        assert_eq!(
            (created.id.as_str(), created.name.as_str(), created.parent_id.as_deref()),
            ("folder-3", "Roadmap", Some("folder-1"))
        );
        let order = FolderOrder::from([("root".into(), vec!["folder-1".into(), "folder-3".into()])]);
        service.update_folder_order(None, &order).await.unwrap();
        let input = UpdateFolder {
            name: Some("Roadmap Updated".into()),
            description: Some(Some("Updated".into())),
            icon: Some(Some("1F4C1".into())),
            color: Some(Some("#2F80ED".into())),
            parent_folder_id: Some(None),
        };
        let updated = service.update_folder(None, "folder-3", &input).await.unwrap();
        assert_eq!(
            (updated.name.as_str(), updated.description.as_deref()),
            ("Roadmap Updated", Some("Updated"))
        );
        let input = UpdateFolder { name: Some("Team Roadmap Updated".into()), ..UpdateFolder::default() };
        let updated = service.update_folder(Some("engineering"), "folder-3", &input).await.unwrap();
        assert_eq!(updated.name, "Team Roadmap Updated");
        service.delete_folder(Some("engineering"), "folder-3").await.unwrap();
    });
    let urls: Vec<(String, Method)> = fake.calls().into_iter().map(|c| (c.url, c.method)).collect();
    let expected = [
        ("folders", Method::Get),
        ("folders/folder-order", Method::Get),
        ("folders/folder-1", Method::Get),
        ("teams/engineering/folders/team-folder", Method::Get),
        ("folders", Method::Post),
        ("folders/folder-order", Method::Put),
        ("folders/folder-3", Method::Patch),
        ("teams/engineering/folders/folder-3", Method::Patch),
        ("teams/engineering/folders/folder-3", Method::Delete),
    ]
    .map(|(path, method)| (format!("https://api.test/v1/{path}"), method));
    assert_eq!(urls, expected);
    assert_eq!(body(&fake.call(4)), json!({ "name": "Roadmap", "parentFolderId": "folder-1" }));
    assert_eq!(body(&fake.call(5)), json!({ "order": { "root": ["folder-1", "folder-3"] } }));
    assert_eq!(
        body(&fake.call(6)),
        json!({ "name": "Roadmap Updated", "description": "Updated", "icon": "1F4C1", "color": "#2F80ED", "parentFolderId": null })
    );
}

// "hackmd-service request mapping > does not share cached account data between service instances"
#[test]
fn accounts_do_not_share_cached_data() {
    let a = Fake::new(|_| ready(Ok(ok(json!([{ "id": "note-a", "title": "Account A" }])))));
    let b = Fake::new(|_| ready(Err("offline".into())));
    let once = || Options { read_attempts: 1, ..options() };
    assert!(matches!(block_on(service_with(&a, once()).notes(None)), Fetched::Remote(_)));
    let fetched = block_on(service_with(&b, once()).notes(None));
    assert!(
        matches!(&fetched, Fetched::Failed { cached: None, error } if *error.kind() == ErrorKind::Network)
    );
}

fn named() -> Value {
    json!({
        "id": "v-2", "name": "Before launch", "name_source": "user", "description": "Ready", "created_at": "2026-10-14T10:30:00.000Z",
        "created_by": { "user_id": "u-1", "display_name": "Michael", "photo": "https://cdn.test/m.png" }, "authorship": [], "content_available": true,
    })
}

fn automatic() -> Value {
    json!({
        "id": "v-1", "name": "", "name_source": "system", "description": null, "created_at": "2026-10-13T08:00:00Z",
        "created_by": null, "authorship": [], "content_available": false,
    })
}

fn merged(mut base: Value, extra: Value) -> Value {
    base.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    base
}

const OCT_14_10_30: i64 = 1_791_973_800_000;
const OCT_13_08_00: i64 = 1_791_878_400_000;

// "hackmd-service note versions > reads ISO timestamps as well as epoch values"
#[test]
fn iso_times_and_epoch_values_are_read() {
    assert_eq!(map::parse_timestamp(&json!("2026-10-14T10:30:00.000Z")), Some(OCT_14_10_30));
    assert_eq!(map::parse_timestamp(&json!(1_700_000_000)), Some(1_700_000_000_000));
    assert_eq!(map::parse_timestamp(&json!("not a date")), None);
}

// "hackmd-service note versions > lists a page of versions with the requested filters"
#[test]
fn versions_are_listed_with_the_requested_filters() {
    let fake = Fake::queue(vec![ok(
        json!({ "data": [named(), automatic()], "meta": { "page": 2, "total_pages": 3, "total": 45, "limit": 20 } }),
    )]);
    let query = VersionsQuery { named_only: true, page: Some(2), limit: Some(20) };
    let page = block_on(service(&fake).note_versions("note/1", &query)).unwrap();
    assert_eq!(
        fake.call(0).url,
        "https://api.test/v1/notes/note%2F1/versions?named_only=true&page=2&limit=20"
    );
    assert_eq!(
        page,
        NoteVersionPage {
            page: 2,
            total_pages: 3,
            total: 45,
            versions: vec![
                NoteVersion {
                    id: "v-2".into(),
                    name: "Before launch".into(),
                    name_source: NameSource::User,
                    description: Some("Ready".into()),
                    created_at_millis: Some(OCT_14_10_30),
                    created_by: Some(VersionAuthor {
                        user_id: "u-1".into(),
                        display_name: "Michael".into(),
                        photo: Some("https://cdn.test/m.png".into()),
                    }),
                    content_available: true,
                },
                NoteVersion {
                    id: "v-1".into(),
                    name: "".into(),
                    name_source: NameSource::System,
                    description: None,
                    created_at_millis: Some(OCT_13_08_00),
                    created_by: None,
                    content_available: false,
                },
            ],
        }
    );
}

// "hackmd-service note versions > reads a version and its content only when HackMD has it"
#[test]
fn a_version_has_content_only_when_hackmd_keeps_it() {
    let fake = Fake::queue(vec![
        ok(merged(named(), json!({ "content": "# Before" }))),
        ok(merged(automatic(), json!({ "content": "stale" }))),
    ]);
    let service = service(&fake);
    let kept = block_on(service.note_version("note-1", "v-2")).unwrap();
    assert_eq!((kept.version.id.as_str(), kept.content.as_deref()), ("v-2", Some("# Before")));
    let gone = block_on(service.note_version("note-1", "v-1")).unwrap();
    assert_eq!((gone.version.id.as_str(), gone.content), ("v-1", None));
    assert_eq!(fake.call(0).url, "https://api.test/v1/notes/note-1/versions/v-2");
}

// "hackmd-service note versions > compares a version with the live note"
#[test]
fn a_version_is_compared_with_the_live_note() {
    let fake = Fake::queue(vec![ok(json!({ "unified_diff": "@@ -1 +1 @@\n-a\n+b\n" }))]);
    let diff = block_on(service(&fake).compare_note_versions(
        "note-1",
        &VersionRef::Version("v-2".into()),
        &VersionRef::NoteContent,
    ));
    assert_eq!(diff.unwrap(), "@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(
        fake.call(0).url,
        "https://api.test/v1/notes/note-1/versions/compare?base=version%3Av-2&target=note_content"
    );
}

// "hackmd-service note versions > reports version history as unavailable on %i"
#[test]
fn version_history_is_unavailable_on_403_or_404() {
    for status in [403, 404] {
        let fake =
            Fake::queue(vec![json(status, json!({ "error_code": "forbidden", "message": "No access" }))]);
        assert_eq!(
            err(block_on(service(&fake).note_versions("note-1", &VersionsQuery::default()))),
            VERSIONS_UNAVAILABLE
        );
    }
}

// "hackmd-service note versions > names the current content as a version, sent once"
#[test]
fn the_current_content_is_named_as_a_version() {
    let fake = Fake::queue(vec![json(201, named())]);
    let input = CreateVersion { name: "Before launch".into(), description: Some("Ready".into()), base: None };
    let created = block_on(service(&fake).create_note_version("note-1", &input)).unwrap();
    assert!(
        matches!(created, CreatedVersion::Created(v) if v.id == "v-2" && v.name_source == NameSource::User)
    );
    let call = fake.call(0);
    assert_eq!((call.url.as_str(), call.method), ("https://api.test/v1/notes/note-1/versions", Method::Post));
    assert_eq!(
        body(&call),
        json!({ "base": "note_content", "name": "Before launch", "description": "Ready" })
    );
}

// "hackmd-service note versions > reports the conflicts HackMD returns instead of failing"
#[test]
fn naming_conflicts_are_results_not_errors() {
    let fake = Fake::queue(vec![
        json(
            409,
            json!({ "error_code": "no_content_change", "message": "Nothing new", "latest_version_id": "v-2", "latest_name_source": "user" }),
        ),
        json(
            409,
            json!({ "error_code": "version_already_named", "message": "Named", "version_id": "v-3", "name": "x" }),
        ),
    ]);
    let service = service(&fake);
    let input = CreateVersion { name: "Again".into(), description: None, base: None };
    assert_eq!(
        block_on(service.create_note_version("note-1", &input)),
        Ok(CreatedVersion::NoContentChange { latest_version_id: Some("v-2".into()) })
    );
    assert_eq!(
        block_on(service.create_note_version("note-1", &input)),
        Ok(CreatedVersion::VersionAlreadyNamed { latest_version_id: Some("v-3".into()) })
    );
}

// "hackmd-service note versions > names an auto-saved version by sending it as the base"
#[test]
fn an_auto_saved_version_is_named_through_its_base() {
    let fake = Fake::queue(vec![json(
        201,
        merged(automatic(), json!({ "name": "Draft A", "name_source": "user" })),
    )]);
    let input = CreateVersion {
        name: "Draft A".into(),
        description: None,
        base: Some(VersionRef::Version("v-1".into())),
    };
    let created = block_on(service(&fake).create_note_version("note-1", &input)).unwrap();
    assert!(matches!(created, CreatedVersion::Created(v) if v.id == "v-1" && v.name == "Draft A"));
    assert_eq!(body(&fake.call(0)), json!({ "base": "version:v-1", "name": "Draft A" }));
}

// "hackmd-service note versions > edits a named version with PATCH, sent once"
#[test]
fn a_named_version_is_edited_with_patch() {
    let fake = Fake::queue(vec![ok(merged(named(), json!({ "name": "Launch v2", "description": null })))]);
    let input = UpdateVersion { name: "Launch v2".into(), description: "".into() };
    let version = block_on(service(&fake).update_note_version("note-1", "v-2", &input)).unwrap();
    assert_eq!((version.id.as_str(), version.name.as_str(), version.description), ("v-2", "Launch v2", None));
    assert_eq!(fake.count(), 1);
    let call = fake.call(0);
    assert_eq!(
        (call.url.as_str(), call.method),
        ("https://api.test/v1/notes/note-1/versions", Method::Patch)
    );
    assert_eq!(body(&call), json!({ "base": "version:v-2", "name": "Launch v2", "description": "" }));
}

// "hackmd-service note versions > reads the version back when the edit answer has no id"
#[test]
fn an_edit_without_an_id_reads_the_version_back() {
    let fake = Fake::queue(vec![text(200, ""), ok(merged(named(), json!({ "name": "Launch v2" })))]);
    let input = UpdateVersion { name: "Launch v2".into(), description: "Ready".into() };
    let version = block_on(service(&fake).update_note_version("note-1", "v-2", &input)).unwrap();
    assert_eq!((version.id.as_str(), version.name.as_str()), ("v-2", "Launch v2"));
    assert_eq!(fake.call(1).url, "https://api.test/v1/notes/note-1/versions/v-2");
}

// "hackmd-service note versions > explains editing a version that has no name, and missing history"
#[test]
fn editing_an_unnamed_version_and_missing_history_are_explained() {
    let fake = Fake::queue(vec![
        json(422, json!({ "error_code": "version_not_named", "message": "Not named", "version_id": "v-1" })),
        json(404, json!({ "message": "Nope" })),
        json(503, json!({ "message": "Unavailable" })),
    ]);
    let service = service(&fake);
    let input = UpdateVersion { name: "x".into(), description: "".into() };
    let edit = || block_on(service.update_note_version("note-1", "v-1", &input));
    assert_eq!(err(edit()), VERSION_NOT_NAMED);
    assert_eq!(err(edit()), VERSIONS_UNAVAILABLE);
    assert!(err(edit()).contains("having trouble"));
    assert_eq!(fake.count(), 3);
}

// "hackmd-service note versions > does not retry a failed version write"
#[test]
fn a_failed_version_write_is_not_retried() {
    let fake = Fake::queue(vec![json(503, json!({ "message": "Unavailable" }))]);
    let input = CreateVersion { name: "x".into(), description: None, base: None };
    assert!(err(block_on(service(&fake).create_note_version("note-1", &input))).contains("having trouble"));
    assert_eq!(fake.count(), 1);
}

// "hackmd-service note versions > retries a version read after a transient failure"
#[test]
fn a_version_read_is_retried_after_a_transient_failure() {
    let fake = Fake::queue(vec![
        with(json(503, json!({ "message": "Unavailable" })), "Retry-After", "0"),
        ok(json!({ "data": [], "meta": { "page": 1, "total_pages": 1, "total": 0 } })),
    ]);
    let page = block_on(service(&fake).note_versions("note-1", &VersionsQuery::default())).unwrap();
    assert_eq!((page.versions.len(), page.total_pages), (0, 1));
    assert_eq!(fake.count(), 2);
}

/// A service whose reads are sent once, so going offline answers at once.
fn routed(fake: &Fake) -> HackmdService {
    service_with(fake, Options { read_attempts: 1, ..options() })
}

fn offline(_: &Request) -> Answer {
    ready(Err("offline".into()))
}

fn note_json(id: &str, title: &str) -> Value {
    json!({ "id": id, "title": title, "content": format!("{title} body") })
}

/// Answers reads from `paths`; a delete with 204 and any other write with the note `n1` updated.
fn by_path(paths: Vec<(&'static str, Value)>) -> impl FnMut(&Request) -> Answer + Send + 'static {
    move |request| {
        let path = request.url.trim_start_matches("https://api.test/v1");
        let response = match request.method {
            Method::Delete => text(204, ""),
            Method::Get => match paths.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => ok(body.clone()),
                None => return ready(Err(format!("Unexpected {path}"))),
            },
            _ => ok(note_json("n1", "Updated")),
        };
        ready(Ok(response))
    }
}

fn ids(notes: Option<&Vec<Note>>) -> Vec<&str> {
    notes.into_iter().flatten().map(|n| n.id.as_str()).collect()
}

// "hackmd-service fallback cache consistency > keeps separate fallback values for different history limits"
#[test]
fn each_history_limit_has_its_own_fallback() {
    let fake = Fake::new(by_path(vec![
        ("/history?limit=20", json!([note_json("a", "a")])),
        ("/history?limit=50", json!([note_json("a", "a"), note_json("b", "b")])),
    ]));
    let service = routed(&fake);
    block_on(async {
        service.history(20).await;
        service.history(50).await;
        fake.route(offline);
        assert_eq!(ids(service.history(20).await.data()), ["a"]);
        assert_eq!(ids(service.history(50).await.data()), ["a", "b"]);
    });
}

// "hackmd-service fallback cache consistency > invalidates note lists, the document and history after %s"
#[test]
fn saving_or_deleting_a_note_drops_its_lists_document_and_history() {
    for delete in [false, true] {
        let fake = Fake::new(by_path(vec![
            ("/notes", json!([note_json("n1", "n1")])),
            ("/notes/n1", note_json("n1", "n1")),
            ("/history?limit=20", json!([note_json("n1", "n1")])),
        ]));
        let service = routed(&fake);
        block_on(async {
            futures::join!(service.notes(None), service.note(None, "n1"), service.history(20));
            if delete {
                service.delete_note(None, "n1").await.unwrap();
            } else {
                let input = UpdateNote { content: Some("Updated".into()), ..UpdateNote::default() };
                service.update_note(None, "n1", &input).await.unwrap();
            }
            fake.route(offline);
            assert!(matches!(service.notes(None).await, Fetched::Failed { cached: None, .. }));
            // The saved document is the newest copy, so it becomes the note's fallback.
            let content = service.note(None, "n1").await.into_data().map(|d| d.content);
            assert_eq!(content, (!delete).then(|| "Updated body".to_owned()));
            assert!(matches!(service.history(20).await, Fetched::Failed { cached: None, .. }));
        });
    }
}

// "hackmd-service fallback cache consistency > invalidates team note lists, the team document and history after a team update"
#[test]
fn a_team_save_drops_the_team_list_document_and_history() {
    let fake = Fake::new(by_path(vec![
        ("/teams/design/notes", json!([note_json("n1", "n1")])),
        ("/teams/design/notes/n1", note_json("n1", "n1")),
        ("/history?limit=20", json!([note_json("n1", "n1")])),
        ("/notes", json!([note_json("other", "other")])),
    ]));
    let service = routed(&fake);
    block_on(async {
        futures::join!(
            service.notes(Some("design")),
            service.note(Some("design"), "n1"),
            service.history(20),
            service.notes(None)
        );
        let input = UpdateNote { content: Some("Updated".into()), ..UpdateNote::default() };
        service.update_note(Some("design"), "n1", &input).await.unwrap();
        fake.route(offline);
        assert!(matches!(service.notes(Some("design")).await, Fetched::Failed { cached: None, .. }));
        let content = service.note(Some("design"), "n1").await.into_data().map(|d| d.content);
        assert_eq!(content.as_deref(), Some("Updated body"));
        assert!(matches!(service.history(20).await, Fetched::Failed { cached: None, .. }));
        assert_eq!(ids(service.notes(None).await.data()), ["other"]);
    });
}

type Gate = Shared<oneshot::Receiver<()>>;

fn gate() -> (oneshot::Sender<()>, Gate) {
    let (open, wait) = oneshot::channel();
    (open, wait.shared())
}

// "hackmd-service fallback cache consistency > does not let a late list response %s restore stale data"
#[test]
fn a_late_list_response_does_not_bring_back_stale_data() {
    for list_first in [true, false] {
        let (open_list, list_gate) = gate();
        let (open_update, update_gate) = gate();
        let fake = Fake::new(move |request| {
            let (gate, response) = if request.method == Method::Patch {
                (update_gate.clone(), ok(note_json("n1", "Updated")))
            } else {
                (list_gate.clone(), ok(json!([note_json("n1", "Stale")])))
            };
            async move {
                let _ = gate.await;
                Ok(response)
            }
            .boxed()
        });
        let service = routed(&fake);
        let input = UpdateNote { content: Some("Updated".into()), ..UpdateNote::default() };
        block_on(async {
            let mut list = pin!(service.notes(None));
            let mut update = pin!(service.update_note(None, "n1", &input));
            // A read starts when it is first polled.
            if list_first {
                assert!(futures::poll!(list.as_mut()).is_pending());
                assert!(futures::poll!(update.as_mut()).is_pending());
            } else {
                assert!(futures::poll!(update.as_mut()).is_pending());
                assert!(futures::poll!(list.as_mut()).is_pending());
            }
            open_list.send(()).unwrap();
            list.await;
            open_update.send(()).unwrap();
            update.await.unwrap();
            fake.route(offline);
            assert!(
                matches!(service.notes(None).await, Fetched::Failed { cached: None, .. }),
                "list first: {list_first}"
            );
        });
    }
}

// "hackmd-service fallback cache consistency > does not cache a response from the previous credentials after the cache is cleared"
#[test]
fn a_response_for_old_credentials_is_not_cached_after_clearing() {
    let (open, wait) = gate();
    let fake = Fake::new(move |_| {
        let wait = wait.clone();
        async move {
            let _ = wait.await;
            Ok(ok(json!([note_json("old-account", "old-account")])))
        }
        .boxed()
    });
    let service = routed(&fake);
    block_on(async {
        let mut list = pin!(service.notes(None));
        assert!(futures::poll!(list.as_mut()).is_pending());
        service.clear_cache();
        open.send(()).unwrap();
        list.await;
        fake.route(offline);
        assert!(matches!(service.notes(None).await, Fetched::Failed { cached: None, .. }));
    });
}
