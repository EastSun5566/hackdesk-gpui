//! Rescanning a folder when its files change.
//!
//! [`Debounce`] decides when: 150 ms after the last change, so a burst of events (a `git
//! checkout`, say) costs one scan. Changes inside `.git`, `node_modules` and `.hackdesk` are
//! ignored; a scan never looks there. While paused (during HackDesk's own writes), changes only
//! mark the folder dirty, and resuming scans once.
//!
//! [`Watcher`] runs a [`Debounce`] on a thread, fed by the system's file events.

use crate::paths::is_ignored;
use crate::{Result, Snapshot};
use notify::Watcher as _;
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const DELAY: Duration = Duration::from_millis(150);

/// When to scan. Time is passed in, so tests need no clock.
#[derive(Debug, Default)]
pub struct Debounce {
    deadline: Option<Instant>,
    pause_depth: usize,
    dirty_while_paused: bool,
}

/// Whether a changed path (relative to the folder) is inside a folder a scan skips.
fn is_ignored_path(path: &str) -> bool {
    path.split(['/', '\\']).any(is_ignored)
}

impl Debounce {
    /// A file changed. `path` is relative to the folder; `None` when the system did not say.
    pub fn changed(&mut self, path: Option<&str>, now: Instant) {
        if path.is_some_and(is_ignored_path) {
            return;
        }
        if self.pause_depth > 0 {
            self.dirty_while_paused = true;
            return;
        }
        self.deadline = Some(now + DELAY);
    }

    /// Pauses can nest; a pending scan waits for the last resume.
    pub fn pause(&mut self) {
        self.pause_depth += 1;
        if self.deadline.take().is_some() {
            self.dirty_while_paused = true;
        }
    }

    /// Returns true when a scan should run now: after the last resume, if anything changed while
    /// paused or `refresh` asks for one.
    pub fn resume(&mut self, refresh: bool) -> bool {
        self.pause_depth = self.pause_depth.saturating_sub(1);
        if self.pause_depth == 0 && (refresh || self.dirty_while_paused) {
            self.dirty_while_paused = false;
            return true;
        }
        false
    }

    /// When the pending scan is due.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Returns true, once, when the pending scan is due at `now`.
    pub fn take_due(&mut self, now: Instant) -> bool {
        if self.deadline.is_some_and(|d| d <= now) {
            self.deadline = None;
            return true;
        }
        false
    }
}

enum Message {
    Changed(Option<String>),
    Pause,
    Resume(bool),
}

/// Rescans a folder on its own thread when told it changed. Dropping it stops it.
pub struct Watcher {
    sender: Option<Sender<Message>>,
    thread: Option<JoinHandle<()>>,
    _events: Option<notify::RecommendedWatcher>,
}

impl Watcher {
    /// Watches `root` for file changes. If the system cannot watch it, the watcher still works
    /// through [`Watcher::changed`] and [`Watcher::resume`].
    pub fn watch(
        root: &Path,
        scan: impl FnMut() -> Result<Snapshot> + Send + 'static,
        on_scan: impl FnMut(Result<Snapshot>) + Send + 'static,
    ) -> Self {
        let mut watcher = Self::new(scan, on_scan);
        let sender = watcher.sender.clone().expect("open");
        let base = root.to_path_buf();
        let events = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if event.paths.is_empty() {
                let _ = sender.send(Message::Changed(None));
            }
            for path in event.paths {
                let relative = path.strip_prefix(&base).unwrap_or(&path).to_string_lossy().into_owned();
                let _ = sender.send(Message::Changed(Some(relative)));
            }
        });
        if let Ok(mut events) = events
            && events.watch(root, notify::RecursiveMode::Recursive).is_ok()
        {
            watcher._events = Some(events);
        }
        watcher
    }

    /// A watcher without system events; tell it about changes with [`Watcher::changed`].
    pub fn new(
        mut scan: impl FnMut() -> Result<Snapshot> + Send + 'static,
        mut on_scan: impl FnMut(Result<Snapshot>) + Send + 'static,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut debounce = Debounce::default();
            loop {
                let message = match debounce.deadline() {
                    Some(deadline) => {
                        receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    }
                    None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                let scan_now = match message {
                    Ok(Message::Changed(path)) => {
                        debounce.changed(path.as_deref(), Instant::now());
                        false
                    }
                    Ok(Message::Pause) => {
                        debounce.pause();
                        false
                    }
                    Ok(Message::Resume(refresh)) => debounce.resume(refresh),
                    Err(RecvTimeoutError::Timeout) => debounce.take_due(Instant::now()),
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if scan_now {
                    on_scan(scan());
                }
            }
        });
        Self { sender: Some(sender), thread: Some(thread), _events: None }
    }

    /// A file changed; `path` is relative to the folder.
    pub fn changed(&self, path: Option<&str>) {
        self.send(Message::Changed(path.map(str::to_string)));
    }

    /// Holds scans back, during HackDesk's own changes.
    pub fn pause(&self) {
        self.send(Message::Pause);
    }

    /// Ends a pause; with `refresh`, scans even if nothing changed meanwhile.
    pub fn resume(&self, refresh: bool) {
        self.send(Message::Resume(refresh));
    }

    fn send(&self, message: Message) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(message);
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self._events = None;
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // local-vault-service.test.ts: "ignores scanner-excluded directories without scheduling a scan"
    #[test]
    fn changes_in_skipped_folders_schedule_nothing() {
        let now = Instant::now();
        let mut debounce = Debounce::default();
        for path in [
            ".git/index",
            "Projects/.git/HEAD",
            "Projects\\.git\\HEAD",
            "node_modules/package/index.js",
            "Projects\\node_modules\\package\\index.js",
            ".hackdesk/manifest.json",
        ] {
            debounce.changed(Some(path), now);
            assert_eq!(debounce.deadline(), None, "{path}");
        }
        debounce.pause();
        debounce.changed(Some(".git/index"), now);
        assert!(!debounce.resume(false));
    }

    // local-vault-service.test.ts: "keeps conservative debounced scans for event filename %s"
    #[test]
    fn other_changes_scan_150_ms_after_the_last_one() {
        for path in [
            Some("External.md"),
            Some("Projects\\External.md"),
            Some(".github/Notes.md"),
            Some("node_modules.md"),
            Some("Projects/my-node_modules/Notes.md"),
            None,
            Some(""),
        ] {
            let start = Instant::now();
            let ms = |n| start + Duration::from_millis(n);
            let mut debounce = Debounce::default();
            debounce.changed(path, start);
            assert!(!debounce.take_due(ms(149)));
            debounce.changed(path, ms(149));
            assert!(!debounce.take_due(ms(298)), "{path:?}");
            assert!(debounce.take_due(ms(299)));
            assert!(!debounce.take_due(ms(400)));
        }
    }

    // local-vault-service.test.ts: "refreshes once after filesystem events arrive while the watcher is paused"
    #[test]
    fn changes_while_paused_scan_once_on_resume() {
        let now = Instant::now();
        let mut debounce = Debounce::default();
        debounce.pause();
        debounce.pause();
        debounce.changed(Some("External.md"), now);
        assert_eq!(debounce.deadline(), None);
        assert!(!debounce.resume(false), "still paused once");
        assert!(debounce.resume(false));
        assert!(!debounce.resume(false));
        assert!(debounce.resume(true), "refresh scans even without changes");
    }

    #[test]
    fn the_watcher_thread_scans_after_a_change() {
        let (sender, receiver) = mpsc::channel();
        let watcher = Watcher::new(
            || {
                Ok(Snapshot {
                    vault_id: "v".into(),
                    root_path: "/".into(),
                    scanned_at_millis: 0,
                    notes: vec![],
                    folders: vec![],
                    skipped_files: vec![],
                })
            },
            move |snapshot| sender.send(snapshot.unwrap().vault_id).unwrap(),
        );
        watcher.changed(Some(".git/index"));
        watcher.changed(Some("Note.md"));
        assert_eq!(receiver.recv_timeout(Duration::from_secs(5)).unwrap(), "v");
        assert!(receiver.recv_timeout(DELAY * 3).is_err(), "one scan for one burst");
        drop(watcher);
    }
}
