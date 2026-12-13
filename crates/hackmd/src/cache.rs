//! The last value read from HackMD for each list and note, shown when HackMD cannot be reached.
//!
//! Every invalidation starts a new generation, and a response is kept only if no invalidation
//! happened while it was in flight, so a late response cannot bring stale data back. An optional
//! [`Durable`] store keeps the values across restarts.

use crate::error::Error;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

/// What a cached value is. Its text form is the key a [`Durable`] store sees.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    CurrentUser,
    Teams,
    History(u32),
    /// A list of notes; `None` is the personal workspace, `Some` a team path.
    Notes(Option<String>),
    Folders(Option<String>),
    FolderOrder(Option<String>),
    Folder(Option<String>, String),
    Note(Option<String>, String),
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let team = |f: &mut fmt::Formatter<'_>, team: &Option<String>, rest: &str| match team {
            Some(team) => write!(f, "team:{team}:{rest}"),
            None => f.write_str(rest),
        };
        match self {
            Key::CurrentUser => f.write_str("currentUser"),
            Key::Teams => f.write_str("teams"),
            Key::History(limit) => write!(f, "history:{limit}"),
            Key::Notes(t) => team(f, t, "notes"),
            Key::Folders(t) => team(f, t, "folders"),
            Key::FolderOrder(t) => team(f, t, "folderOrder"),
            Key::Folder(t, id) => team(f, t, &format!("folder:{id}")),
            Key::Note(t, id) => team(f, t, &format!("note:{id}")),
        }
    }
}

impl Key {
    /// Reads a key back from its text form.
    pub fn parse(text: &str) -> Option<Key> {
        let (team, rest) = match text.strip_prefix("team:") {
            Some(rest) => {
                let at = rest.rfind(":note:").or_else(|| rest.rfind(":folder:")).or_else(|| {
                    ["notes", "folders", "folderOrder"]
                        .iter()
                        .find_map(|suffix| rest.strip_suffix(suffix)?.strip_suffix(':'))
                        .map(str::len)
                })?;
                (Some(rest[..at].to_owned()), &rest[at + 1..])
            }
            None => (None, text),
        };
        Some(match rest {
            "currentUser" if team.is_none() => Key::CurrentUser,
            "teams" if team.is_none() => Key::Teams,
            "notes" => Key::Notes(team),
            "folders" => Key::Folders(team),
            "folderOrder" => Key::FolderOrder(team),
            _ => {
                if let Some(limit) = rest.strip_prefix("history:").filter(|_| team.is_none()) {
                    Key::History(limit.parse().ok()?)
                } else if let Some(id) = rest.strip_prefix("folder:") {
                    Key::Folder(team, id.to_owned())
                } else {
                    Key::Note(team, rest.strip_prefix("note:")?.to_owned())
                }
            }
        })
    }
}

/// Keeps cached values on disk. Writes should be cheap; a store may batch them.
pub trait Durable: Send + Sync {
    fn read(&self, key: &str) -> Option<Value>;
    fn write(&self, key: &str, value: &Value);
    fn invalidate(&self, matches: &dyn Fn(&str) -> bool);
    fn clear(&self);
}

/// The result of a read that can fall back to the last value seen.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetched<T> {
    Remote(T),
    Failed { error: Error, cached: Option<T> },
}

impl<T> Fetched<T> {
    /// The fresh value, or else the cached one.
    pub fn data(&self) -> Option<&T> {
        match self {
            Fetched::Remote(data) => Some(data),
            Fetched::Failed { cached, .. } => cached.as_ref(),
        }
    }

    pub fn into_data(self) -> Option<T> {
        match self {
            Fetched::Remote(data) => Some(data),
            Fetched::Failed { cached, .. } => cached,
        }
    }

    pub fn error(&self) -> Option<&Error> {
        match self {
            Fetched::Remote(_) => None,
            Fetched::Failed { error, .. } => Some(error),
        }
    }
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Key, Value>,
    generation: u64,
    /// The newest version seen of each note, by `updatedAtMillis`. It outlives invalidation, so a
    /// slower overlapping write cannot replace a newer copy with an older one.
    newest: HashMap<Key, (i64, Value)>,
    durable: Option<Arc<dyn Durable>>,
}

impl Inner {
    fn keep_newest(&mut self, key: Key, value: Value) {
        let at = value.get("updatedAtMillis").and_then(Value::as_i64);
        let kept = match (at, self.newest.get(&key)) {
            (Some(at), Some((known_at, known))) if at < *known_at => known.clone(),
            (Some(at), _) => {
                self.newest.insert(key.clone(), (at, value.clone()));
                value
            }
            (None, _) => value,
        };
        if let Some(durable) = &self.durable {
            durable.write(&key.to_string(), &kept);
        }
        self.entries.insert(key, kept);
    }
}

#[derive(Default)]
pub(crate) struct FallbackCache {
    inner: Mutex<Inner>,
}

impl FallbackCache {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_durable(&self, durable: Option<Arc<dyn Durable>>) {
        self.lock().durable = durable;
    }

    /// Runs `read`. Keeps its value if nothing was invalidated meanwhile; on failure, returns the
    /// last value kept, from memory or else the durable store.
    pub async fn load<T, F>(&self, key: Key, read: F) -> Fetched<T>
    where
        T: Serialize + DeserializeOwned,
        F: Future<Output = Result<T, Error>>,
    {
        let started = self.lock().generation;
        match read.await {
            Ok(data) => {
                let mut inner = self.lock();
                if inner.generation == started
                    && let Ok(value) = serde_json::to_value(&data)
                {
                    inner.keep_newest(key, value);
                }
                Fetched::Remote(data)
            }
            Err(error) => {
                let inner = self.lock();
                let cached = inner
                    .entries
                    .get(&key)
                    .cloned()
                    .or_else(|| inner.durable.as_ref().and_then(|d| d.read(&key.to_string())))
                    .and_then(|value| serde_json::from_value(value).ok());
                Fetched::Failed { error, cached }
            }
        }
    }

    /// Keeps a value read or written outside [`load`](Self::load), such as a saved note, unless a
    /// newer one was seen.
    pub fn remember(&self, key: Key, data: &impl Serialize) {
        if let Ok(value) = serde_json::to_value(data) {
            self.lock().keep_newest(key, value);
        }
    }

    pub fn invalidate(&self, matches: &dyn Fn(&Key) -> bool) {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.entries.retain(|key, _| !matches(key));
        if let Some(durable) = &inner.durable {
            durable.invalidate(&|text| Key::parse(text).is_some_and(|key| matches(&key)));
        }
    }

    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.entries.clear();
        inner.newest.clear();
        if let Some(durable) = &inner.durable {
            durable.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_back_from_their_text() {
        let team = || Some("design:ops".to_owned());
        for key in [
            Key::CurrentUser,
            Key::Teams,
            Key::History(20),
            Key::Notes(None),
            Key::Notes(team()),
            Key::Folders(team()),
            Key::FolderOrder(None),
            Key::FolderOrder(team()),
            Key::Folder(team(), "f1".into()),
            Key::Note(None, "n1".into()),
            Key::Note(team(), "n1".into()),
        ] {
            assert_eq!(Key::parse(&key.to_string()), Some(key.clone()), "{key}");
        }
        assert_eq!(Key::Note(Some("design".into()), "n1".into()).to_string(), "team:design:note:n1");
        assert_eq!(Key::parse("team:x:teams"), None);
    }

    // hackmd-service.test.ts: "returns cached data with an error source when refresh fails"
    #[test]
    fn a_failed_read_returns_the_last_value() {
        let cache = FallbackCache::default();
        let key = || Key::Note(None, "cached-test-note".into());
        futures::executor::block_on(async {
            cache.load(key(), async { Ok(serde_json::json!({ "id": "cached-test-note" })) }).await;
            let failed =
                cache.load::<Value, _>(key(), async { Err(Error::other("HackMD is offline.")) }).await;
            assert_eq!(
                failed,
                Fetched::Failed {
                    error: Error::other("HackMD is offline."),
                    cached: Some(serde_json::json!({ "id": "cached-test-note" })),
                }
            );
        });
    }
}
