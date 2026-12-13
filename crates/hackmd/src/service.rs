//! The HackMD API as HackDesk uses it.
//!
//! Reads of lists and notes return [`Fetched`]: on failure they fall back to the last value seen.
//! Writes return [`Result`] and are sent once, never retried, because HackMD may already have
//! applied a write whose answer was lost. Every write drops the cached values it can make stale,
//! before and after it runs.
//!
//! A `team` argument names a team workspace by its path; `None` is the personal workspace.

use crate::cache::{Durable, FallbackCache, Fetched, Key};
use crate::error::{
    COMMENTS_UNAVAILABLE, Error, NOTE_NOT_FOUND, Result, TEAM_TRASH_FORBIDDEN, VERSION_NOT_NAMED,
    VERSIONS_UNAVAILABLE,
};
use crate::http::{Body, Call, Client, Method, Options, TokenSource, Transport, encode_segment, query};
use crate::map;
use crate::model::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const COMMENT_PAGE_SIZE: u64 = 100;

fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A team path, trimmed; blank means the personal workspace.
fn team_of(team: Option<&str>) -> Option<String> {
    team.map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned)
}

/// `/teams/{team}` or nothing.
fn prefix(team: &Option<String>) -> String {
    team.as_deref().map(|t| format!("/teams/{}", encode_segment(t))).unwrap_or_default()
}

fn note_path(team: &Option<String>, note_id: &str) -> String {
    format!("{}/notes/{}", prefix(team), encode_segment(note_id))
}

fn folder_path(team: &Option<String>, folder_id: &str) -> String {
    format!("{}/folders/{}", prefix(team), encode_segment(folder_id))
}

/// Newest first; notes without a time last. Equal times keep HackMD's order.
fn sort_notes(mut notes: Vec<Note>) -> Vec<Note> {
    notes.sort_by_key(|note| std::cmp::Reverse(note.updated_at_millis.unwrap_or(0)));
    notes
}

/// By name, ignoring case.
fn sort_folders(mut folders: Vec<Folder>) -> Vec<Folder> {
    folders.sort_by_cached_key(|folder| folder.name.to_lowercase());
    folders
}

/// Keys a note write can make stale: its list, its document and every history page.
fn note_dependent(team: &Option<String>, note_id: Option<&str>) -> impl Fn(&Key) -> bool {
    let (team, note_id) = (team.clone(), note_id.map(str::to_owned));
    move |key| match key {
        Key::Notes(t) => *t == team,
        Key::History(_) => true,
        Key::Note(t, id) => *t == team && Some(id) == note_id.as_ref(),
        _ => false,
    }
}

/// What HackDesk shows for a new note when HackMD accepts it without sending it back.
fn placeholder_note(input: &CreateNote) -> Document {
    Document {
        note: Note {
            title: input
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or("Untitled")
                .to_owned(),
            description: input.description.clone().unwrap_or_default(),
            tags: input.tags.clone().unwrap_or_default(),
            updated_at_millis: Some(now_millis()),
            read_permission: input.read_permission.unwrap_or_default(),
            write_permission: input.write_permission.unwrap_or_default(),
            ..Note::default()
        },
        content: input.content.clone().unwrap_or_default(),
        etag: None,
    }
}

fn placeholder_folder(
    id: &str,
    name: Option<&str>,
    description: Option<String>,
    icon: Option<String>,
    color: Option<String>,
    parent_id: Option<String>,
) -> Folder {
    let now = now_millis();
    Folder {
        id: id.to_owned(),
        name: name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Folder").to_owned(),
        description,
        icon,
        color,
        parent_id,
        client_id: None,
        created_at_millis: Some(now),
        updated_at_millis: Some(now),
    }
}

/// `multipart/form-data` with one file field, as a browser would send it.
fn multipart(field: &str, file_name: &str, mime_type: &str, bytes: &[u8]) -> Body {
    let boundary = format!("hackdesk-{}", uuid::Uuid::new_v4().simple());
    let quoted = |text: &str| text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{}\"\r\nContent-Type: {mime_type}\r\n\r\n",
        quoted(file_name)
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Body::Multipart { boundary, bytes: body }
}

/// Drops cached values when a write ends, whether it finished or was cancelled.
struct InvalidateOnDrop<'a> {
    cache: &'a FallbackCache,
    matches: &'a dyn Fn(&Key) -> bool,
}

impl Drop for InvalidateOnDrop<'_> {
    fn drop(&mut self) {
        self.cache.invalidate(self.matches);
    }
}

/// One HackMD account's view of the API. Each account gets its own service, so cached data never
/// crosses accounts.
pub struct HackmdService {
    client: Client,
    cache: FallbackCache,
}

impl HackmdService {
    pub fn new(
        transport: Arc<dyn Transport>,
        token: impl Fn() -> Result<String, String> + Send + Sync + 'static,
        options: Options,
    ) -> Self {
        let token: TokenSource = Arc::new(token);
        Self { client: Client::new(transport, token, options), cache: FallbackCache::default() }
    }

    pub fn clear_cache(&self) {
        self.cache.clear();
    }

    /// Keeps fallback values on disk too; `None` keeps them in memory only.
    pub fn set_durable(&self, durable: Option<Arc<dyn Durable>>) {
        self.cache.set_durable(durable);
    }

    /// Runs a write, dropping the keys it can make stale before it starts and when it ends. The
    /// second pass drops reads that started while the write was in flight and may predate it.
    async fn writing<T>(
        &self,
        matches: impl Fn(&Key) -> bool,
        write: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        self.cache.invalidate(&matches);
        let _after = InvalidateOnDrop { cache: &self.cache, matches: &matches };
        write.await
    }

    /// Keeps a note just written or read again, for reading offline.
    fn remember(&self, team: &Option<String>, document: &Document) {
        if !document.note.id.is_empty() {
            let team = team.clone().or_else(|| document.note.team_path.clone());
            self.cache.remember(Key::Note(team, document.note.id.clone()), document);
        }
    }

    async fn get_list<T>(&self, path: String, map: impl Fn(&Value) -> T) -> Result<Vec<T>> {
        Ok(map::list(self.client.data(Call::get(path)).await?.as_ref(), map))
    }

    async fn read_document(&self, path: String) -> Result<Document> {
        self.client.send(Call::get(path)).await?.document()
    }

    /// Checks a token someone pasted, without the stored one.
    pub async fn validate_token(&self, token: &str) -> Result<User> {
        let token = token.trim();
        if token.is_empty() {
            return Err(Error::other("Enter a HackMD API token before testing it."));
        }
        let data = self.client.data(Call::get("/me").token(token)).await?;
        Ok(map::user(&data.unwrap_or_default()))
    }

    pub async fn current_user(&self) -> Fetched<User> {
        let read = async { Ok(map::user(&self.client.data(Call::get("/me")).await?.unwrap_or_default())) };
        self.cache.load(Key::CurrentUser, read).await
    }

    pub async fn teams(&self) -> Fetched<Vec<Team>> {
        self.cache.load(Key::Teams, self.get_list("/teams".into(), map::team)).await
    }

    pub async fn notes(&self, team: Option<&str>) -> Fetched<Vec<Note>> {
        let team = team_of(team);
        let read =
            async { Ok(sort_notes(self.get_list(format!("{}/notes", prefix(&team)), map::note).await?)) };
        self.cache.load(Key::Notes(team.clone()), read).await
    }

    /// The notes most recently opened, newest first.
    pub async fn history(&self, limit: u32) -> Fetched<Vec<Note>> {
        let path = format!("/history?{}", query(&[("limit", limit.to_string())]));
        let read = async { Ok(sort_notes(self.get_list(path, map::note).await?)) };
        self.cache.load(Key::History(limit), read).await
    }

    pub async fn folders(&self, team: Option<&str>) -> Fetched<Vec<Folder>> {
        let team = team_of(team);
        let read = async {
            Ok(sort_folders(self.get_list(format!("{}/folders", prefix(&team)), map::folder).await?))
        };
        self.cache.load(Key::Folders(team.clone()), read).await
    }

    pub async fn folder(&self, team: Option<&str>, folder_id: &str) -> Fetched<Folder> {
        let (team, folder_id) = (team_of(team), folder_id.trim().to_owned());
        let read = async {
            let data = self.client.data(Call::get(folder_path(&team, &folder_id))).await?;
            Ok(map::folder(&map::unwrap_response(data.unwrap_or_default())))
        };
        self.cache.load(Key::Folder(team.clone(), folder_id.clone()), read).await
    }

    pub async fn folder_order(&self, team: Option<&str>) -> Fetched<FolderOrder> {
        let team = team_of(team);
        let read = async {
            let data = self.client.data(Call::get(format!("{}/folders/folder-order", prefix(&team)))).await?;
            Ok(map::folder_order(data.as_ref()))
        };
        self.cache.load(Key::FolderOrder(team.clone()), read).await
    }

    /// A note with its content. When HackMD says the note is gone (404), the error says so, and
    /// the last copy still comes back so it can be recovered.
    pub async fn note(&self, team: Option<&str>, note_id: &str) -> Fetched<Document> {
        let team = team_of(team);
        let read = async {
            self.read_document(note_path(&team, note_id)).await.map_err(|e| e.explain(&[404], NOTE_NOT_FOUND))
        };
        self.cache.load(Key::Note(team.clone(), note_id.to_owned()), read).await
    }

    /// Finds the note a link names. HackMD accepts a note id, a short id, `@owner/permalink` or a
    /// full note URL. Costs one request, so call it only when a link is opened.
    pub async fn resolve_note(&self, reference: &str) -> Result<ResolvedNote> {
        let data = self.client.data(Call::get(format!("/notes/{}", encode_segment(reference)))).await?;
        let note = map::note(&data.unwrap_or_default());
        Ok(ResolvedNote {
            note_id: note.id,
            team_path: note.team_path,
            title: note.title,
            short_id: note.short_id,
        })
    }

    /// Reads the note only if it changed since `etag`; `None` when HackMD answers 304.
    pub async fn note_if_changed(
        &self,
        team: Option<&str>,
        note_id: &str,
        etag: &str,
    ) -> Result<Option<Document>> {
        let team = team_of(team);
        let call = Call::get(note_path(&team, note_id)).header("If-None-Match", etag);
        let answer = self.client.send(call).await.map_err(|e| e.explain(&[404], NOTE_NOT_FOUND))?;
        if answer.status == 304 {
            return Ok(None);
        }
        let document = answer.document()?;
        self.remember(&team, &document);
        Ok(Some(document))
    }

    pub async fn create_note(&self, team: Option<&str>, input: &CreateNote) -> Result<Document> {
        let team = team_of(team);
        let document = self
            .writing(note_dependent(&team, None), async {
                let call = Call::new(Method::Post, format!("{}/notes", prefix(&team))).json(input);
                Ok(match self.client.data(call).await? {
                    Some(data) => map::document(&map::unwrap_response(data), None),
                    None => placeholder_note(input),
                })
            })
            .await?;
        self.remember(&team, &document);
        Ok(document)
    }

    /// Saves changes to a note. When HackMD accepts them without sending the note back (202), the
    /// note is read again.
    pub async fn update_note(
        &self,
        team: Option<&str>,
        note_id: &str,
        input: &UpdateNote,
    ) -> Result<Document> {
        let team = team_of(team);
        let path = note_path(&team, note_id);
        let document = self
            .writing(note_dependent(&team, Some(note_id)), async {
                match self.client.data(Call::new(Method::Patch, path.clone()).json(input)).await? {
                    Some(data) => Ok(map::document(&map::unwrap_response(data), None)),
                    None => self.read_document(path.clone()).await,
                }
            })
            .await?;
        self.remember(&team, &document);
        Ok(document)
    }

    /// Moves a note to the trash.
    pub async fn delete_note(&self, team: Option<&str>, note_id: &str) -> Result<()> {
        let team = team_of(team);
        let call = Call::new(Method::Delete, note_path(&team, note_id));
        self.writing(note_dependent(&team, Some(note_id)), async { self.client.send(call).await.map(drop) })
            .await
    }

    /// Restores a personal note from the trash.
    pub async fn restore_note(&self, note_id: &str) -> Result<()> {
        let call = Call::new(Method::Put, format!("/trash/{}/restore", encode_segment(note_id)));
        self.writing(note_dependent(&None, Some(note_id)), async { self.client.send(call).await.map(drop) })
            .await
    }

    /// Restores personal notes in one request. HackMD answers 207 when only some succeed.
    pub async fn restore_notes(&self, note_ids: &[String]) -> Result<BTreeMap<String, Restored>> {
        let personal = note_dependent(&None, None);
        let matches =
            |key: &Key| personal(key) || matches!(key, Key::Note(None, id) if note_ids.contains(id));
        let call = Call::new(Method::Put, "/trash/batch-restore").json(&json!({ "noteIds": note_ids }));
        self.writing(matches, async {
            Ok(map::restore_result(note_ids, self.client.data(call).await?.as_ref()))
        })
        .await
    }

    /// Lists the trash, newest first. Not cached: the trash only makes sense online.
    pub async fn trash(&self, team: Option<&str>) -> Result<Vec<TrashedNote>> {
        let team = team_of(team);
        let mut notes = self
            .get_list(format!("{}/trash", prefix(&team)), map::trashed_note)
            .await
            .map_err(|e| if team.is_some() { e.explain(&[403], TEAM_TRASH_FORBIDDEN) } else { e })?;
        notes.sort_by_key(|note| std::cmp::Reverse(note.deleted_at_millis.unwrap_or(0)));
        Ok(notes)
    }

    async fn write_folder(&self, call: Call, placeholder: impl FnOnce() -> Folder) -> Result<Folder> {
        Ok(match self.client.data(call).await? {
            Some(data) => map::folder(&map::unwrap_response(data)),
            None => placeholder(),
        })
    }

    pub async fn create_folder(&self, team: Option<&str>, input: &CreateFolder) -> Result<Folder> {
        let team = team_of(team);
        let call = Call::new(Method::Post, format!("{}/folders", prefix(&team))).json(input);
        let placeholder = || {
            let (description, icon, color) =
                (input.description.clone(), input.icon.clone(), input.color.clone());
            placeholder_folder(
                "",
                Some(&input.name),
                description,
                icon,
                color,
                input.parent_folder_id.clone(),
            )
        };
        self.writing(|key| *key == Key::Folders(team.clone()), self.write_folder(call, placeholder)).await
    }

    pub async fn update_folder(
        &self,
        team: Option<&str>,
        folder_id: &str,
        input: &UpdateFolder,
    ) -> Result<Folder> {
        let team = team_of(team);
        let call = Call::new(Method::Patch, folder_path(&team, folder_id)).json(input);
        let placeholder = || {
            let field = |value: &Option<Option<String>>| value.clone().flatten();
            let (description, icon, color) =
                (field(&input.description), field(&input.icon), field(&input.color));
            placeholder_folder(
                folder_id,
                input.name.as_deref(),
                description,
                icon,
                color,
                field(&input.parent_folder_id),
            )
        };
        let matches = |key: &Key| {
            *key == Key::Folders(team.clone()) || *key == Key::Folder(team.clone(), folder_id.to_owned())
        };
        self.writing(matches, self.write_folder(call, placeholder)).await
    }

    /// Deletes a folder; its notes move, so the note list is dropped too.
    pub async fn delete_folder(&self, team: Option<&str>, folder_id: &str) -> Result<()> {
        let team = team_of(team);
        let call = Call::new(Method::Delete, folder_path(&team, folder_id));
        let matches = |key: &Key| match key {
            Key::Folders(t) | Key::Notes(t) => *t == team,
            Key::Folder(t, id) => *t == team && id == folder_id,
            _ => false,
        };
        self.writing(matches, async { self.client.send(call).await.map(drop) }).await
    }

    pub async fn update_folder_order(&self, team: Option<&str>, order: &FolderOrder) -> Result<()> {
        let team = team_of(team);
        let call = Call::new(Method::Put, format!("{}/folders/folder-order", prefix(&team)))
            .json(&json!({ "order": order }));
        let matches =
            |key: &Key| *key == Key::FolderOrder(team.clone()) || *key == Key::Folders(team.clone());
        self.writing(matches, async { self.client.send(call).await.map(drop) }).await
    }

    /// Names the note's current content, or an auto-saved version, as a version.
    pub async fn create_note_version(&self, note_id: &str, input: &CreateVersion) -> Result<CreatedVersion> {
        let mut body = json!({
            "base": input.base.as_ref().unwrap_or(&VersionRef::NoteContent).to_string(),
            "name": input.name,
        });
        if let Some(description) = input.description.as_deref().filter(|d| !d.is_empty()) {
            body["description"] = json!(description);
        }
        let call =
            Call::new(Method::Post, format!("/notes/{}/versions", encode_segment(note_id))).json(&body);
        match self.client.data(call).await {
            Ok(data) => Ok(CreatedVersion::Created(map::note_version(&data.unwrap_or_default()))),
            Err(error) => {
                let conflict = error.body().filter(|_| error.status() == Some(409));
                let field = |key: &str| conflict.and_then(|b| b.get(key)).and_then(Value::as_str);
                let id = |key: &str| field(key).filter(|s| !s.trim().is_empty()).map(str::to_owned);
                match field("error_code") {
                    Some("no_content_change") => {
                        Ok(CreatedVersion::NoContentChange { latest_version_id: id("latest_version_id") })
                    }
                    Some("version_already_named") => {
                        Ok(CreatedVersion::VersionAlreadyNamed { latest_version_id: id("version_id") })
                    }
                    _ => Err(error.explain(&[403, 404], VERSIONS_UNAVAILABLE)),
                }
            }
        }
    }

    /// Renames or describes a named version again.
    pub async fn update_note_version(
        &self,
        note_id: &str,
        version_id: &str,
        input: &UpdateVersion,
    ) -> Result<NoteVersion> {
        let body = json!({ "base": format!("version:{version_id}"), "name": input.name, "description": input.description });
        let call =
            Call::new(Method::Patch, format!("/notes/{}/versions", encode_segment(note_id))).json(&body);
        let data = self.client.data(call).await.map_err(|error| {
            if error.status() == Some(422) {
                error.with_message(VERSION_NOT_NAMED)
            } else {
                error.explain(&[403, 404], VERSIONS_UNAVAILABLE)
            }
        })?;
        let version = map::note_version(&data.unwrap_or_default());
        // Without an id the answer cannot describe the version, so read it back.
        if version.id.is_empty() {
            return Ok(self.note_version(note_id, version_id).await?.version);
        }
        Ok(version)
    }

    pub async fn note_versions(&self, note_id: &str, query_: &VersionsQuery) -> Result<NoteVersionPage> {
        let mut pairs = Vec::new();
        if query_.named_only {
            pairs.push(("named_only", "true".to_owned()));
        }
        if let Some(page) = query_.page.filter(|p| *p > 0) {
            pairs.push(("page", page.to_string()));
        }
        if let Some(limit) = query_.limit.filter(|l| *l > 0) {
            pairs.push(("limit", limit.to_string()));
        }
        let search = if pairs.is_empty() { String::new() } else { format!("?{}", query(&pairs)) };
        let call = Call::get(format!("/notes/{}/versions{search}", encode_segment(note_id)));
        let data = self.client.data(call).await.map_err(|e| e.explain(&[403, 404], VERSIONS_UNAVAILABLE))?;
        Ok(map::version_page(data.as_ref(), query_.page.filter(|p| *p > 0).unwrap_or(1)))
    }

    /// A version, with its content only when HackMD still has it.
    pub async fn note_version(&self, note_id: &str, version_id: &str) -> Result<NoteVersionDetail> {
        let call =
            Call::get(format!("/notes/{}/versions/{}", encode_segment(note_id), encode_segment(version_id)));
        let data = self.client.data(call).await.map_err(|e| e.explain(&[403, 404], VERSIONS_UNAVAILABLE))?;
        let data = data.unwrap_or_default();
        let version = map::note_version(&data);
        let content = data
            .get("content")
            .and_then(Value::as_str)
            .filter(|_| version.content_available)
            .map(str::to_owned);
        Ok(NoteVersionDetail { version, content })
    }

    /// A unified diff between two versions, or a version and the live note.
    pub async fn compare_note_versions(
        &self,
        note_id: &str,
        base: &VersionRef,
        target: &VersionRef,
    ) -> Result<String> {
        let search = query(&[("base", base.to_string()), ("target", target.to_string())]);
        let call = Call::get(format!("/notes/{}/versions/compare?{search}", encode_segment(note_id)));
        let data = self.client.data(call).await.map_err(|e| e.explain(&[403, 404], VERSIONS_UNAVAILABLE))?;
        Ok(data
            .as_ref()
            .and_then(|d| d.get("unified_diff"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned())
    }

    /// Comments and replies, oldest first. Not cached: comments are only useful online.
    pub async fn note_comments(&self, note_id: &str, page: Option<u64>) -> Result<CommentPage> {
        let page = page.unwrap_or(1);
        let search = query(&[
            ("page", page.to_string()),
            ("limit", COMMENT_PAGE_SIZE.to_string()),
            ("sort", "asc".into()),
        ]);
        let call = Call::get(format!("/notes/{}/comments?{search}", encode_segment(note_id)));
        let data = self.client.data(call).await.map_err(|e| e.explain(&[403, 404], COMMENTS_UNAVAILABLE))?;
        Ok(map::comment_page(data.as_ref(), page))
    }

    /// Resolves or reopens a comment thread.
    pub async fn set_comment_resolved(
        &self,
        note_id: &str,
        comment_id: &str,
        resolved: bool,
    ) -> Result<Resolution> {
        let path =
            format!("/notes/{}/comments/{}/resolution", encode_segment(note_id), encode_segment(comment_id));
        let method = if resolved { Method::Put } else { Method::Delete };
        match self.client.send(Call::new(method, path)).await {
            Ok(_) => Ok(Resolution::Updated),
            Err(error) if error.status() == Some(409) => Ok(Resolution::Conflict),
            Err(error) => Err(error.explain(&[403], "You can't resolve comments on this note.")),
        }
    }

    /// Uploads an image for a note and returns its link. An upload may take longer than other
    /// requests. A timed-out upload is not sent again: it may have reached HackMD.
    pub async fn upload_note_image(&self, note_id: &str, image: &ImageUpload) -> Result<String> {
        let file_name = if image.file_name.is_empty() { "image" } else { &image.file_name };
        let mime_type =
            if image.mime_type.is_empty() { "application/octet-stream" } else { &image.mime_type };
        let call = Call::new(Method::Post, format!("/notes/{}/images", encode_segment(note_id)))
            .body(multipart("image", file_name, mime_type, &image.bytes))
            .timeout(self.client.options.upload_timeout);
        let data = self.client.data(call).await.map_err(|error| {
            if error.is_timeout() {
                error.with_message(
                    "Image upload timed out. It may have reached HackMD. Check the note before trying again.",
                )
            } else {
                error
            }
        })?;
        data.as_ref()
            .and_then(|d| d.get("data"))
            .and_then(|d| d.get("link"))
            .and_then(Value::as_str)
            .filter(|link| !link.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| Error::other("HackMD did not return an uploaded image link."))
    }
}

#[cfg(test)]
mod tests;
