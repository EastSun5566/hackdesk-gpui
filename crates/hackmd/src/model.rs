//! What HackDesk reads from and sends to HackMD.
//!
//! Read types serialize in camelCase with the same field names HackDesk uses, so cached values
//! stay readable by both apps.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderPath {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub parent_id: Option<String>,
    pub client_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub parent_id: Option<String>,
    pub client_id: Option<String>,
    pub created_at_millis: Option<i64>,
    pub updated_at_millis: Option<i64>,
}

/// Folder ids in display order, per parent folder id (`root` for top-level folders).
pub type FolderOrder = BTreeMap<String, Vec<String>>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfile {
    pub name: String,
    pub username: String,
    pub photo: Option<String>,
    pub biography: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    #[default]
    Private,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    pub id: String,
    pub owner_id: Option<String>,
    pub name: String,
    pub logo: Option<String>,
    pub path: String,
    pub description: Option<String>,
    pub visibility: Visibility,
    pub created_at_millis: Option<i64>,
    pub upgraded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub email: Option<String>,
    pub name: String,
    pub username: String,
    pub photo: Option<String>,
    pub upgraded: bool,
    pub teams: Vec<Team>,
}

/// Who may read or write a note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    #[default]
    Owner,
    SignedIn,
    Guest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PublishType {
    #[default]
    Edit,
    View,
    Slide,
    Book,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentPermission {
    Disabled,
    Forbidden,
    Owners,
    SignedInUsers,
    Everyone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestEditPermission {
    Disabled,
    Forbidden,
    Owners,
    SignedInUsers,
}

/// A note as lists show it. `content` is only there when HackMD sent it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub updated_at_millis: Option<i64>,
    pub created_at_millis: Option<i64>,
    pub published_at_millis: Option<i64>,
    pub tags_updated_at_millis: Option<i64>,
    pub title_updated_at_millis: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub publish_link: String,
    pub short_id: String,
    pub permalink: Option<String>,
    pub team_path: Option<String>,
    pub user_path: Option<String>,
    pub publish_type: PublishType,
    pub read_permission: Permission,
    pub write_permission: Permission,
    pub last_change_user: Option<UserProfile>,
    pub folder_paths: Vec<FolderPath>,
}

/// A note with its content, and the ETag of that content for conditional reads.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    #[serde(flatten)]
    pub note: Note,
    pub content: String,
    pub etag: Option<String>,
}

/// Where a link to a note leads.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedNote {
    pub note_id: String,
    pub team_path: Option<String>,
    pub title: String,
    pub short_id: String,
}

/// `User` versions were named by someone; `System` ones were saved automatically.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NameSource {
    User,
    #[default]
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionAuthor {
    pub user_id: String,
    pub display_name: String,
    pub photo: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteVersion {
    pub id: String,
    pub name: String,
    pub name_source: NameSource,
    pub description: Option<String>,
    pub created_at_millis: Option<i64>,
    pub created_by: Option<VersionAuthor>,
    pub content_available: bool,
}

/// A version and its content, when HackMD still has it.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteVersionDetail {
    pub version: NoteVersion,
    pub content: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NoteVersionPage {
    pub versions: Vec<NoteVersion>,
    pub page: u64,
    pub total_pages: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VersionsQuery {
    pub named_only: bool,
    pub page: Option<u64>,
    pub limit: Option<u64>,
}

/// The live note, or a saved version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionRef {
    NoteContent,
    Version(String),
}

impl std::fmt::Display for VersionRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VersionRef::NoteContent => f.write_str("note_content"),
            VersionRef::Version(id) => write!(f, "version:{id}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CreateVersion {
    pub name: String,
    pub description: Option<String>,
    /// What to name: the live note (`None`) or an auto-saved version.
    pub base: Option<VersionRef>,
}

/// New details for a named version. An empty description removes it.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateVersion {
    pub name: String,
    pub description: String,
}

/// HackMD answers 409 when there is nothing new to name; those come back as results, not errors.
#[derive(Clone, Debug, PartialEq)]
pub enum CreatedVersion {
    Created(NoteVersion),
    NoContentChange { latest_version_id: Option<String> },
    VersionAlreadyNamed { latest_version_id: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    User,
    Guest,
    Team,
    DeletedUser,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommentActor {
    pub kind: ActorKind,
    pub display_name: Option<String>,
}

/// A span of the note's saved content, counted in characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentStatus {
    Open,
    Hidden,
}

/// A comment or reply. Comments are plain text.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub id: String,
    pub thread_id: String,
    pub actor: CommentActor,
    pub body: String,
    /// `Hidden` with a reason such as `spam`, or `resolved` for a resolved thread.
    pub status: CommentStatus,
    pub status_reason: Option<String>,
    pub is_thread_head: bool,
    /// The whole thread's state. Only thread heads carry it.
    pub thread_status: Option<CommentStatus>,
    pub thread_status_reason: Option<String>,
    pub anchor: Option<Anchor>,
    pub current_anchor: Option<Anchor>,
    pub excerpt: Option<String>,
    pub created_at_millis: Option<i64>,
    pub updated_at_millis: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommentPage {
    pub comments: Vec<Comment>,
    pub page: u64,
    pub has_next: bool,
}

/// HackMD answers 409 when the thread already has the requested state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Updated,
    Conflict,
}

/// A note in the trash. HackMD does not return its content.
#[derive(Clone, Debug, PartialEq)]
pub struct TrashedNote {
    pub id: String,
    pub title: String,
    pub tags: Vec<String>,
    pub deleted_at_millis: Option<i64>,
    /// When HackMD will delete the note for good, if it has scheduled that.
    pub permanent_delete_at_millis: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreFailure {
    NotFound,
    PermissionDenied,
    InternalError,
    Unknown,
}

/// The outcome for one note of a batch restore; a batch can partly succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restored {
    Success,
    Failure(RestoreFailure),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateNote {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_permission: Option<Permission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_permission: Option<Permission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_permission: Option<CommentPermission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggest_edit_permission: Option<SuggestEditPermission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_features: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permalink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_folder_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// Only the fields that are set are sent. `parent_folder_id: Some(None)` moves the note to the
/// top level.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNote {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_permission: Option<Permission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_permission: Option<Permission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permalink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_folder_id: Option<Option<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFolder {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_folder_id: Option<String>,
}

/// Only the fields that are set are sent; `Some(None)` clears a field.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFolder {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_folder_id: Option<Option<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImageUpload {
    pub file_name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}
