//! Errors from HackMD, with messages written for the person using HackDesk.

use serde_json::Value;
use std::time::Duration;

pub const NOTE_NOT_FOUND: &str =
    "This HackMD note was not found. It may have been deleted, or you may no longer have access.";
pub const VERSIONS_UNAVAILABLE: &str = "Version history isn't available for this note.";
pub const VERSION_NOT_NAMED: &str = "This version has no name yet.";
pub const COMMENTS_UNAVAILABLE: &str = "Comments aren't available for this note.";
pub const TEAM_TRASH_FORBIDDEN: &str = "Only team admins can see this team's trash.";
pub(crate) const TOO_SLOW: &str = "HackMD took too long to respond. Please try again.";
pub(crate) const UNREACHABLE: &str = "Unable to reach HackMD. Check your connection and try again.";
pub(crate) const EMPTY_NOTE: &str = "HackMD returned an empty note.";

const MAX_DETAIL_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub enum ErrorKind {
    /// HackMD answered with an error status.
    Status {
        status: u16,
        /// The response body, when it was JSON.
        body: Option<Value>,
        retry_after: Option<Duration>,
    },
    /// HackMD did not answer in time.
    Timeout,
    /// HackMD could not be reached.
    Network,
    /// Anything else, such as a response HackDesk could not read.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    message: String,
    kind: ErrorKind,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { message: message.into(), kind }
    }

    pub(crate) fn other(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Other, message)
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn kind(&self) -> &ErrorKind {
        &self.kind
    }

    /// The HTTP status HackMD answered with, if it answered with an error.
    pub fn status(&self) -> Option<u16> {
        match self.kind {
            ErrorKind::Status { status, .. } => Some(status),
            _ => None,
        }
    }

    pub fn body(&self) -> Option<&Value> {
        match &self.kind {
            ErrorKind::Status { body, .. } => body.as_ref(),
            _ => None,
        }
    }

    pub fn is_timeout(&self) -> bool {
        self.kind == ErrorKind::Timeout
    }

    /// Whether the same read may succeed if sent again.
    pub(crate) fn is_retryable(&self) -> bool {
        match self.kind {
            ErrorKind::Status { status, .. } => matches!(status, 408 | 429 | 500 | 502 | 503 | 504),
            ErrorKind::Timeout | ErrorKind::Network => true,
            ErrorKind::Other => false,
        }
    }

    pub(crate) fn retry_after(&self) -> Option<Duration> {
        match self.kind {
            ErrorKind::Status { retry_after, .. } => retry_after,
            _ => None,
        }
    }

    /// Keeps what happened but explains it differently.
    pub(crate) fn with_message(self, message: impl Into<String>) -> Self {
        Self { message: message.into(), ..self }
    }

    /// Gives `message` when HackMD answered with one of `statuses`.
    pub(crate) fn explain(self, statuses: &[u16], message: &str) -> Self {
        match self.status() {
            Some(status) if statuses.contains(&status) => self.with_message(message),
            _ => self,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// The reason and code in a HackMD error body.
#[derive(Debug, Default, PartialEq)]
pub struct ErrorDetail {
    pub message: Option<String>,
    pub code: Option<String>,
}

fn non_blank(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|text| !text.trim().is_empty()).map(str::to_owned)
}

/// Reads the reason from an error body. HackMD answers with `{ error }`, `{ message }`,
/// `{ error_code, message }`, a quota error `{ error: { code, message } }`, or a validation
/// error with a `message` per field in `details`.
pub fn error_detail(body: &Value) -> ErrorDetail {
    let Some(body) = body.as_object() else {
        return ErrorDetail::default();
    };
    if let Some(quota) = body.get("error").filter(|e| e.is_object()) {
        return ErrorDetail { message: non_blank(quota.get("message")), code: non_blank(quota.get("code")) };
    }
    let fields: Vec<String> = body
        .get("details")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(field, detail)| non_blank(detail.get("message")).map(|m| format!("{field}: {m}")))
        .collect();
    let message = if fields.is_empty() {
        non_blank(body.get("error")).or_else(|| non_blank(body.get("message")))
    } else {
        Some(fields.join("; "))
    };
    ErrorDetail { message, code: non_blank(body.get("error_code")) }
}

/// The message for an error status. Sign-in and server failures never show HackMD's own text,
/// which can hold internal details.
pub fn error_message(status: u16, status_text: &str, body: Option<&Value>) -> String {
    match status {
        401 => return "Your HackMD API token is invalid or expired.".into(),
        403 => return "Your HackMD API token does not have permission for this action.".into(),
        500.. => return "HackMD is having trouble right now. Please try again in a moment.".into(),
        _ => {}
    }
    let detail = body.map(error_detail).unwrap_or_default();
    let reason = detail.message.map(|message| {
        if message.chars().count() > MAX_DETAIL_CHARS {
            format!("{}…", message.chars().take(MAX_DETAIL_CHARS).collect::<String>())
        } else {
            message
        }
    });
    if status == 429 {
        if detail.code.as_deref() == Some("quota_exceeded") {
            let reason = reason.map(|r| format!(" {r}")).unwrap_or_default();
            return format!("Your HackMD workspace has reached its quota.{reason}");
        }
        return "HackMD is rate limiting requests right now. Please try again in a moment.".into();
    }
    if let Some(reason) = reason {
        return format!("HackMD rejected the request: {reason}");
    }
    match status {
        413 => "The file is too large for HackMD.".into(),
        415 => "HackMD does not accept this file type.".into(),
        _ => format!("HackMD returned {status} {status_text}."),
    }
}
