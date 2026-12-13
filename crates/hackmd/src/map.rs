//! Reads HackMD's JSON leniently: a missing or odd field gets a default instead of failing the
//! whole response, as HackDesk does.

use crate::model::*;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|v| !v.is_null())
}

/// A string that is not blank, else `fallback`.
fn text(value: Option<&Value>, fallback: &str) -> String {
    nullable(value).unwrap_or_else(|| fallback.to_owned())
}

/// A string that is not blank, else `None`.
fn nullable(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_owned)
}

fn flag(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool).unwrap_or(false)
}

fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

fn strings(value: Option<&Value>) -> Vec<String> {
    array(value).iter().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// JavaScript's `Math.round`, which rounds halves up.
fn round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

/// Reads epoch seconds or milliseconds, as a number or a numeric string. Values below 10^10 are
/// seconds.
pub fn to_millis(value: &Value) -> Option<i64> {
    let number = match value {
        Value::Number(n) => n.as_f64()?,
        // Like JavaScript's `Number()`, a blank string reads as 0.
        Value::String(s) if s.trim().is_empty() => 0.0,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if !number.is_finite() {
        return None;
    }
    Some(if number < 10_000_000_000.0 { round(number * 1000.0) } else { round(number) })
}

fn millis(value: Option<&Value>) -> Option<i64> {
    value.and_then(to_millis)
}

/// Like [`to_millis`], but also reads ISO 8601 times such as `2026-10-14T10:30:00.000Z`.
pub fn parse_timestamp(value: &Value) -> Option<i64> {
    to_millis(value).or_else(|| value.as_str().and_then(parse_iso))
}

fn timestamp(value: Option<&Value>) -> Option<i64> {
    value.and_then(parse_timestamp)
}

/// Days from 1970-01-01 to a date in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Reads `YYYY-MM-DD`, optionally followed by `THH:MM`, `:SS`, `.fraction` and `Z` or `±HH:MM`.
/// A time without a zone counts as UTC; JavaScript would use local time.
fn parse_iso(input: &str) -> Option<i64> {
    fn number(text: &str, digits: usize) -> Option<i64> {
        (text.len() == digits && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
    }
    let date = input.get(..10)?;
    let (year, month, day) = (number(&date[..4], 4)?, number(&date[5..7], 2)?, number(&date[8..], 2)?);
    if &date[4..5] != "-" || &date[7..8] != "-" || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut millis = days_from_civil(year, month, day) * 86_400_000;
    let rest = &input[10..];
    if rest.is_empty() {
        return Some(millis);
    }
    let rest = rest.strip_prefix('T')?;
    let zone_at = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (time, zone) = rest.split_at(zone_at);
    let (clock, fraction) = time.split_once('.').map_or((time, None), |(c, f)| (c, Some(f)));
    let parts: Vec<&str> = clock.split(':').collect();
    let (hour, minute) = (number(parts.first()?, 2)?, number(parts.get(1)?, 2)?);
    let second = parts.get(2).map_or(Some(0), |s| number(s, 2))?;
    if parts.len() > 3 || hour > 24 || minute > 59 || second > 59 {
        return None;
    }
    millis += ((hour * 60 + minute) * 60 + second) * 1000;
    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let first_three = format!("{:0<3}", &fraction[..fraction.len().min(3)]);
        millis += first_three.parse::<i64>().ok()?;
    }
    match zone {
        "" | "Z" => {}
        _ => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let (h, m) = zone[1..].split_once(':')?;
            millis -= sign * (number(h, 2)? * 60 + number(m, 2)?) * 60_000;
        }
    }
    Some(millis)
}

fn permission(value: Option<&Value>) -> Permission {
    match value.and_then(Value::as_str) {
        Some("signed_in") => Permission::SignedIn,
        Some("guest") => Permission::Guest,
        _ => Permission::Owner,
    }
}

fn publish_type(value: Option<&Value>) -> PublishType {
    match value.and_then(Value::as_str) {
        Some("view") => PublishType::View,
        Some("slide") => PublishType::Slide,
        Some("book") => PublishType::Book,
        _ => PublishType::Edit,
    }
}

/// HackMD sometimes wraps a note or folder: `{ "note": {...} }`.
pub fn unwrap_response(value: Value) -> Value {
    match value {
        Value::Object(mut object) if object.contains_key("note") => object.remove("note").unwrap_or_default(),
        Value::Object(mut object) if object.contains_key("folder") => {
            object.remove("folder").unwrap_or_default()
        }
        other => other,
    }
}

pub fn folder_path(dto: &Value) -> FolderPath {
    FolderPath {
        id: text(get(dto, "id"), ""),
        name: text(get(dto, "name"), "Folder"),
        icon: nullable(get(dto, "icon")),
        color: nullable(get(dto, "color")),
        parent_id: nullable(get(dto, "parentId")),
        client_id: nullable(get(dto, "clientId")),
    }
}

pub fn folder(dto: &Value) -> Folder {
    Folder {
        id: text(get(dto, "id"), ""),
        name: text(get(dto, "name"), "Folder"),
        description: nullable(get(dto, "description")),
        icon: nullable(get(dto, "icon")),
        color: nullable(get(dto, "color")),
        parent_id: nullable(get(dto, "parentFolderId").or_else(|| get(dto, "parentId"))),
        client_id: nullable(get(dto, "clientId")),
        created_at_millis: millis(get(dto, "createdAt")),
        updated_at_millis: millis(get(dto, "updatedAt")),
    }
}

pub fn team(dto: &Value) -> Team {
    let id = text(get(dto, "id"), &text(get(dto, "path"), ""));
    let path = text(get(dto, "path"), &id);
    Team {
        name: text(get(dto, "name"), if path.is_empty() { "Team" } else { &path }),
        owner_id: nullable(get(dto, "ownerId")),
        logo: nullable(get(dto, "logo")),
        description: nullable(get(dto, "description")),
        visibility: match get(dto, "visibility").and_then(Value::as_str) {
            Some("public") => Visibility::Public,
            _ => Visibility::Private,
        },
        created_at_millis: millis(get(dto, "createdAt")),
        upgraded: flag(get(dto, "upgraded")),
        id,
        path,
    }
}

pub fn user(dto: &Value) -> User {
    let id = text(get(dto, "id"), "");
    let username = text(get(dto, "userPath"), &id);
    User {
        email: nullable(get(dto, "email")),
        name: text(get(dto, "name"), if username.is_empty() { "Unknown User" } else { &username }),
        photo: nullable(get(dto, "photo")),
        upgraded: flag(get(dto, "upgraded")),
        teams: array(get(dto, "teams")).iter().map(team).collect(),
        id,
        username,
    }
}

pub fn user_profile(dto: &Value) -> UserProfile {
    let username = text(get(dto, "userPath"), "");
    UserProfile {
        name: text(get(dto, "name"), if username.is_empty() { "Unknown User" } else { &username }),
        photo: nullable(get(dto, "photo")),
        biography: nullable(get(dto, "biography")),
        username,
    }
}

pub fn note(dto: &Value) -> Note {
    let id = text(get(dto, "id"), "");
    Note {
        short_id: text(get(dto, "shortId"), &id),
        title: text(get(dto, "title"), "Untitled"),
        description: text(get(dto, "description"), ""),
        tags: strings(get(dto, "tags")),
        updated_at_millis: millis(get(dto, "lastChangedAt").or_else(|| get(dto, "updatedAt"))),
        created_at_millis: millis(get(dto, "createdAt")),
        published_at_millis: millis(get(dto, "publishedAt")),
        tags_updated_at_millis: millis(get(dto, "tagsUpdatedAt")),
        title_updated_at_millis: millis(get(dto, "titleUpdatedAt")),
        content: get(dto, "content").and_then(Value::as_str).map(str::to_owned),
        publish_link: text(get(dto, "publishLink"), ""),
        permalink: nullable(get(dto, "permalink")),
        team_path: nullable(get(dto, "teamPath")),
        user_path: nullable(get(dto, "userPath")),
        publish_type: publish_type(get(dto, "publishType")),
        read_permission: permission(get(dto, "readPermission")),
        write_permission: permission(get(dto, "writePermission")),
        last_change_user: get(dto, "lastChangeUser").filter(|v| v.is_object()).map(user_profile),
        folder_paths: array(get(dto, "folderPaths")).iter().map(folder_path).collect(),
        id,
    }
}

pub fn document(dto: &Value, etag: Option<String>) -> Document {
    let mut note = note(dto);
    let content = note.content.take().unwrap_or_default();
    Document { note, content, etag }
}

pub fn note_version(dto: &Value) -> NoteVersion {
    NoteVersion {
        id: text(get(dto, "id"), ""),
        name: text(get(dto, "name"), ""),
        name_source: if get(dto, "name_source").and_then(Value::as_str) == Some("user") {
            NameSource::User
        } else {
            NameSource::System
        },
        description: nullable(get(dto, "description")),
        created_at_millis: timestamp(get(dto, "created_at")),
        created_by: get(dto, "created_by").filter(|v| v.is_object()).map(|author| VersionAuthor {
            user_id: text(get(author, "user_id"), ""),
            display_name: text(get(author, "display_name"), "Unknown User"),
            photo: nullable(get(author, "photo")),
        }),
        content_available: flag(get(dto, "content_available")),
    }
}

fn comment_status(value: Option<&Value>) -> Option<CommentStatus> {
    match value.and_then(Value::as_str) {
        Some("open") => Some(CommentStatus::Open),
        Some("hidden") => Some(CommentStatus::Hidden),
        _ => None,
    }
}

fn whole_number(value: Option<&Value>) -> Option<u64> {
    let number = value?.as_f64()?;
    (number >= 0.0 && number.fract() == 0.0).then_some(number as u64)
}

fn anchor(value: Option<&Value>) -> Option<Anchor> {
    let value = value?;
    Some(Anchor { offset: whole_number(get(value, "offset"))?, length: whole_number(get(value, "length"))? })
}

pub fn comment(dto: &Value) -> Comment {
    let actor = get(dto, "actor");
    let kind = match actor.and_then(|a| get(a, "kind")).and_then(Value::as_str) {
        Some("guest") => ActorKind::Guest,
        Some("team") => ActorKind::Team,
        Some("deleted_user") => ActorKind::DeletedUser,
        _ => ActorKind::User,
    };
    let state = get(dto, "commentState");
    let thread = get(dto, "threadState");
    Comment {
        id: text(get(dto, "id"), ""),
        thread_id: text(get(dto, "threadId"), ""),
        actor: CommentActor { kind, display_name: nullable(actor.and_then(|a| get(a, "displayName"))) },
        body: get(dto, "body").and_then(Value::as_str).unwrap_or_default().to_owned(),
        status: comment_status(state.and_then(|s| get(s, "status"))).unwrap_or(CommentStatus::Open),
        status_reason: nullable(state.and_then(|s| get(s, "reason"))),
        is_thread_head: flag(get(dto, "isThreadHead")),
        thread_status: comment_status(thread.and_then(|s| get(s, "status"))),
        thread_status_reason: nullable(thread.and_then(|s| get(s, "reason"))),
        anchor: anchor(get(dto, "anchor")),
        current_anchor: anchor(get(dto, "currentAnchor")),
        excerpt: get(dto, "excerpt").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
        created_at_millis: timestamp(get(dto, "createdAt")),
        updated_at_millis: timestamp(get(dto, "updatedAt")),
    }
}

pub fn trashed_note(dto: &Value) -> TrashedNote {
    TrashedNote {
        id: text(get(dto, "id"), ""),
        title: text(get(dto, "title"), ""),
        tags: strings(get(dto, "tags")),
        deleted_at_millis: timestamp(get(dto, "deletedAt")),
        permanent_delete_at_millis: timestamp(get(dto, "permanentDeletedAt")),
    }
}

/// One outcome per requested id. An id HackMD leaves out counts as a failure.
pub fn restore_result(note_ids: &[String], body: Option<&Value>) -> BTreeMap<String, Restored> {
    let empty = Map::new();
    let outcomes = body.and_then(Value::as_object).unwrap_or(&empty);
    note_ids
        .iter()
        .map(|id| {
            let outcome = outcomes.get(id);
            let field = |key| outcome.and_then(|o| get(o, key)).and_then(Value::as_str);
            let restored = match (field("status"), field("reason")) {
                (Some("success"), _) => Restored::Success,
                (_, Some("NOT_FOUND")) => Restored::Failure(RestoreFailure::NotFound),
                (_, Some("PERMISSION_DENIED")) => Restored::Failure(RestoreFailure::PermissionDenied),
                (_, Some("INTERNAL_ERROR")) => Restored::Failure(RestoreFailure::InternalError),
                _ => Restored::Failure(RestoreFailure::Unknown),
            };
            (id.clone(), restored)
        })
        .collect()
}

pub fn folder_order(value: Option<&Value>) -> FolderOrder {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(parent, ids)| (parent.clone(), strings(Some(ids))))
        .collect()
}

pub fn positive(value: Option<&Value>, fallback: u64) -> u64 {
    value.and_then(Value::as_u64).filter(|n| *n > 0).unwrap_or(fallback)
}

pub fn version_page(body: Option<&Value>, requested_page: u64) -> NoteVersionPage {
    let meta = body.and_then(|b| get(b, "meta"));
    let page = positive(meta.and_then(|m| get(m, "page")), requested_page);
    NoteVersionPage {
        versions: array(body.and_then(|b| get(b, "data"))).iter().map(note_version).collect(),
        page,
        total_pages: positive(meta.and_then(|m| get(m, "total_pages")), page),
        total: meta.and_then(|m| get(m, "total")).and_then(Value::as_f64).map_or(0, |n| n as u64),
    }
}

pub fn comment_page(body: Option<&Value>, requested_page: u64) -> CommentPage {
    let pagination = body.and_then(|b| get(b, "pagination"));
    CommentPage {
        comments: array(body.and_then(|b| get(b, "comments"))).iter().map(comment).collect(),
        page: positive(pagination.and_then(|p| get(p, "page")), requested_page),
        has_next: flag(pagination.and_then(|p| get(p, "hasNext"))),
    }
}

pub fn list<T>(body: Option<&Value>, map: impl Fn(&Value) -> T) -> Vec<T> {
    array(body).iter().map(map).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times_with_zones_and_fractions_are_read() {
        let base = days_from_civil(2026, 10, 14) * 86_400_000;
        assert_eq!(parse_iso("2026-10-14"), Some(base));
        assert_eq!(parse_iso("2026-10-14T10:30:00.5Z"), Some(base + 37_800_500));
        assert_eq!(parse_iso("2026-10-14T12:30+02:00"), Some(base + 37_800_000));
        assert_eq!(parse_iso("2026-13-14"), None);
        assert_eq!(parse_iso("2026-10-14 10:30"), None);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }
}
