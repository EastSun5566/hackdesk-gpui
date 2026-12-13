//! Ported from HackDesk's `electron/src/main/local-vault-service.test.ts`; each test names the
//! one it ports. The watcher's tests are in `watch.rs`.
//!
//! These are unit tests so they can use the file system [`Probe`](crate::fs::Probe): count
//! calls, refuse changes, or swap a folder for a link in the middle of a scan.

use super::*;
use crate::fs::Probe;
use std::fs;
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Condvar, Mutex};
use tempfile::TempDir;

type Folders = Box<dyn Fn() -> Result<Configured> + Send + Sync>;

struct Setup {
    home: TempDir,
    vault_dir: TempDir,
    config: Arc<Mutex<Configured>>,
    service: VaultService<Folders>,
}

fn setup() -> Setup {
    let home = tempfile::tempdir().unwrap();
    let vault_dir = tempfile::tempdir().unwrap();
    let config = Arc::new(Mutex::new(Configured {
        active: Some(vault_dir.path().to_path_buf()),
        all: vec![vault_dir.path().to_path_buf()],
    }));
    let shared = config.clone();
    let service = VaultService::new(Box::new(move || Ok(shared.lock().unwrap().clone())) as Folders);
    Setup { home, vault_dir, config, service }
}

impl Setup {
    fn vault(&self) -> PathBuf {
        fs::canonicalize(self.vault_dir.path()).unwrap()
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.vault().join(relative)
    }

    fn write(&self, relative: &str, content: impl AsRef<[u8]>) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }

    fn mkdir(&self, relative: &str) {
        fs::create_dir_all(self.path(relative)).unwrap();
    }

    fn rename(&self, from: &str, to: &str) {
        fs::rename(self.path(from), self.path(to)).unwrap();
    }

    fn entries(&self, relative: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path(relative))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn manifest(&self) -> String {
        self.read(".hackdesk/manifest.json")
    }

    fn probe(&self) -> &Probe {
        &self.service.fs.probe
    }

    fn scan(&self) -> Snapshot {
        self.service.scan(self.vault_dir.path()).unwrap()
    }

    fn note(&self, title: &str, content: &str) -> Document {
        self.note_in(None, title, content)
    }

    fn note_in(&self, parent: Option<&str>, title: &str, content: &str) -> Document {
        let input = NewNote { title: Some(title), parent_path: parent, content, vault_id: None };
        self.service.create_note(input).unwrap().value
    }

    /// Makes every directory creation and rename fail, and counts them.
    fn forbid_mutations(&self) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        *self.probe().before_mutation.lock().unwrap() = Some(Arc::new(move |()| {
            seen.fetch_add(1, SeqCst);
            Err(io::Error::other("Unexpected filesystem mutation"))
        }));
        count
    }
}

fn id_at(snapshot: &Snapshot, relative: &str) -> Option<String> {
    snapshot.notes.iter().find(|n| n.relative_path == relative).map(|n| n.id.clone())
}

fn message<T: std::fmt::Debug>(result: Result<T>) -> String {
    result.unwrap_err().to_string()
}

fn no_trash(_: &Path) -> io::Result<()> {
    panic!("trash must not be called")
}

// "scans markdown notes, ignores hidden metadata, and rebuilds a manifest"
#[test]
fn a_scan_lists_notes_skips_metadata_and_writes_the_manifest() {
    let s = setup();
    s.write("Projects/Plan.md", "# Plan");
    s.write(".hackdesk/Ignored.md", "internal");
    let snapshot = s.scan();
    assert_eq!(snapshot.notes.len(), 1);
    let note = &snapshot.notes[0];
    assert_eq!((note.title.as_str(), note.relative_path.as_str()), ("Plan", "Projects/Plan.md"));
    assert_eq!(note.parent_path.as_deref(), Some("Projects"));
    assert_eq!(snapshot.folders.iter().map(|f| f.relative_path.as_str()).collect::<Vec<_>>(), ["Projects"]);
    assert!(s.manifest().contains(&note.id));
}

// "scans with filesystem calls per folder and note, not per file or path segment"
#[test]
fn a_scan_makes_calls_per_folder_and_note_not_per_file_or_segment() {
    let s = setup();
    s.mkdir("Projects/Deep/Deeper");
    s.mkdir("icons");
    for name in ["One", "Two", "Three"] {
        s.write(&format!("Projects/Deep/Deeper/{name}.md"), format!("# {name}"));
    }
    s.write("Top.md", "# Top");
    for i in 0..20 {
        s.write(&format!("icons/icon-{i}.svg"), "<svg/>");
    }
    s.scan();
    let manifest = s.manifest();
    s.probe().calls.lock().unwrap().clear();

    let snapshot = s.scan();
    assert_eq!(snapshot.notes.len(), 4);
    let folders: Vec<&str> = snapshot.folders.iter().map(|f| f.relative_path.as_str()).collect();
    assert_eq!(folders, ["icons", "Projects", "Projects/Deep", "Projects/Deep/Deeper"]);
    // The manifest keeps its order, so an unchanged folder is not rewritten.
    assert_eq!(s.manifest(), manifest);
    let p = s.probe();
    let ends = |suffix: &'static str| move |path: &Path| path.to_string_lossy().ends_with(suffix);
    assert_eq!(p.count("lstat", ends(".svg")), 0);
    assert_eq!(p.count("readdir", |_| true), 5);
    // Before and after the read, and once more before the snapshot is published.
    assert_eq!(p.count("lstat", ends("Three.md")), 3);
    // Once by the walk, once by the check of the deepest folder; not once per note below it.
    let projects = s.path("Projects");
    assert_eq!(p.count("lstat", |path| path == projects), 2);
    assert_eq!(p.count("realpath", ends(".md")), 0);
    // Once by the folder check, then once per note to catch a folder swapped for a link.
    let deeper = s.path("Projects/Deep/Deeper");
    assert_eq!(p.count("realpath", |path| path == deeper), 4);
}

// "skips notes whose folder is swapped for a symlink after the folder was checked"
#[test]
fn notes_in_a_folder_swapped_for_a_link_mid_scan_are_not_read() {
    let s = setup();
    let outside = tempfile::tempdir().unwrap();
    for name in ["One.md", "Two.md", "Three.md"] {
        s.write(&format!("Notes/{name}"), "inside");
        fs::write(outside.path().join(name), "outside").unwrap();
    }
    let folder = s.path("Notes");
    let (moved, target) = (s.path("Moved"), outside.path().to_path_buf());
    let swapped = Arc::new(AtomicBool::new(false));
    let flag = swapped.clone();
    *s.probe().realpath.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        if flag.load(SeqCst) || path != folder {
            return None;
        }
        flag.store(true, SeqCst);
        fs::rename(&folder, &moved).unwrap();
        symlink(&target, &folder).unwrap();
        Some(folder.clone())
    }));

    let snapshot = s.scan();
    assert!(swapped.load(SeqCst));
    let mut paths: Vec<&str> = snapshot.notes.iter().map(|n| n.relative_path.as_str()).collect();
    paths.sort();
    assert_eq!(paths, ["Moved/One.md", "Moved/Three.md", "Moved/Two.md"]);
    assert!(snapshot.notes.iter().all(|n| n.revision.content_hash != hash("outside")));
}

// "creates notes with collision-safe names and preserves stable IDs after reads"
#[test]
fn new_notes_get_free_names_and_keep_their_ids() {
    let s = setup();
    let first = s.note("Untitled", "one");
    let second = s.note("Untitled", "two");
    let reread = s.service.read_note(&first.note.id).unwrap();
    assert_eq!(first.note.relative_path, "Untitled.md");
    assert_eq!(second.note.relative_path, "Untitled 2.md");
    assert_eq!(reread.note.id, first.note.id);
    assert_eq!(reread.content, "one");
}

// "loads note-relative images, URL-encoded filenames and parent folders without scanning notes"
#[test]
fn images_load_relative_to_the_note_without_reading_notes() {
    let s = setup();
    s.write("notes/Note.md", "![Image](images/圖%20%23%25.png)");
    let image = [137u8, 80, 78, 71];
    s.write("notes/images/圖 #%.png", image);
    s.write("shared.jpg", image);
    let snapshot = s.scan();
    let (vault, note) = (snapshot.vault_id.clone(), snapshot.notes[0].id.clone());
    let read = |src: &str| s.service.read_image(&vault, &note, "notes/Note.md", src);
    let reads = Arc::new(Mutex::new(Vec::new()));
    let log = reads.clone();
    *s.probe().after_read.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        log.lock().unwrap().push(path);
        Ok(())
    }));
    for src in ["images/圖%20%23%25.png", "./images/圖%20%23%25.png", "images/圖%20%23%25.png?size=1#preview"]
    {
        assert_eq!(read(src).unwrap(), Image { bytes: image.to_vec(), mime_type: "image/png" });
    }
    s.write("notes/my image.png", image);
    assert_eq!(read("my image.png").unwrap().bytes, image);
    assert_eq!(read("../shared.jpg").unwrap().mime_type, "image/jpeg");
    assert!(!reads.lock().unwrap().iter().any(|p| p.to_string_lossy().ends_with(".md")));
    for (ext, mime) in [("gif", "image/gif"), ("webp", "image/webp"), ("svg", "image/svg+xml")] {
        s.write(&format!("image.{ext}"), image);
        assert_eq!(read(&format!("../image.{ext}")).unwrap().mime_type, mime);
    }
}

// "rejects unsafe paths, missing or non-image files and oversized images"
#[test]
fn unsafe_missing_non_image_and_oversized_images_are_refused() {
    let s = setup();
    let changed = s.service.create_note(NewNote { title: Some("Note"), ..Default::default() }).unwrap();
    let (vault, note, path) =
        (changed.snapshot.vault_id, changed.value.note.id, changed.value.note.relative_path);
    s.write("large.png", "");
    fs::File::options().write(true).open(s.path("large.png")).unwrap().set_len(25 * 1024 * 1024 + 1).unwrap();
    s.mkdir("directory.png");
    for src in [
        "../outside.png",
        "%2e%2e/outside.png",
        "/tmp/image.png",
        "//server/image.png",
        "C:/image.png",
        "file:///image.png",
        "images\\image.png",
        "%00.png",
        "%ZZ.png",
        ".hackdesk/image.png",
        ".git/image.png",
        "Note.md",
        "missing.png",
        "directory.png",
        "large.png",
    ] {
        assert!(s.service.read_image(&vault, &note, &path, src).is_err(), "{src}");
    }
}

// "rejects symlink images and symlink directories"
#[test]
fn images_through_links_are_refused() {
    let s = setup();
    let changed = s.service.create_note(NewNote { title: Some("Note"), ..Default::default() }).unwrap();
    let (vault, note, path) =
        (changed.snapshot.vault_id, changed.value.note.id, changed.value.note.relative_path);
    fs::write(s.home.path().join("outside.png"), "outside").unwrap();
    symlink(s.home.path().join("outside.png"), s.path("alias.png")).unwrap();
    symlink(s.home.path(), s.path("alias")).unwrap();
    for src in ["alias.png", "alias/outside.png"] {
        assert!(message(s.service.read_image(&vault, &note, &path, src)).contains("symbolic links"), "{src}");
    }
}

// "rejects stale note paths and vault identities, including a vault forgotten during a read"
#[test]
fn stale_image_contexts_are_refused_even_mid_read() {
    let s = setup();
    let changed = s.service.create_note(NewNote { title: Some("Note"), ..Default::default() }).unwrap();
    let (vault, note, path) =
        (changed.snapshot.vault_id, changed.value.note.id, changed.value.note.relative_path);
    s.write("image.png", "image");
    for (v, n, p) in [
        ("old-vault", note.as_str(), path.as_str()),
        (&vault, "missing-note", &path),
        (&vault, &note, "Old.md"),
    ] {
        assert!(message(s.service.read_image(v, n, p, "image.png")).contains("context"));
    }
    let (config, home) = (s.config.clone(), s.home.path().to_path_buf());
    *s.probe().after_read.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        if path.ends_with("manifest.json") {
            *config.lock().unwrap() = Configured { active: Some(home.clone()), all: vec![home.clone()] };
        }
        Ok(())
    }));
    assert!(message(s.service.read_image(&vault, &note, &path, "image.png")).contains("context"));
}

fn two_folders(s: &Setup, other: &Path, active: &Path) {
    *s.config.lock().unwrap() = Configured {
        active: Some(active.to_path_buf()),
        all: vec![s.vault_dir.path().to_path_buf(), other.to_path_buf()],
    };
}

// "reads, saves and renames a note in a configured folder that is not active"
#[test]
fn notes_in_a_configured_folder_that_is_not_active_still_work() {
    let s = setup();
    let other = tempfile::tempdir().unwrap();
    two_folders(&s, other.path(), other.path());
    let created = s
        .service
        .create_note(NewNote { title: Some("In B"), content: "B body", ..Default::default() })
        .unwrap();
    let (document, vault_b) = (created.value, created.snapshot.vault_id);
    fs::write(other.path().join("image.png"), "image").unwrap();
    two_folders(&s, other.path(), s.vault_dir.path());

    let id = &document.note.id;
    assert_eq!(s.service.read_note(id).unwrap().content, "B body");
    let saved = s.service.write_note(id, "B edited", None, &document.note.revision).unwrap();
    assert_eq!(saved.snapshot.vault_id, vault_b);
    assert_eq!(fs::read_to_string(other.path().join("In B.md")).unwrap(), "B edited");
    let renamed = s.service.rename_note(id, "Renamed in B", None).unwrap();
    assert_eq!(renamed.value.note.relative_path, "Renamed in B.md");
    assert_eq!(
        s.service.read_image(&vault_b, id, "Renamed in B.md", "image.png").unwrap().mime_type,
        "image/png"
    );
    // A folder outside the configuration is never searched.
    assert!(s.service.read_note("missing-note").is_err());
}

// "creates notes and folders in the folder a call names, not the active one"
#[test]
fn calls_that_name_a_folder_use_it_not_the_active_one() {
    let s = setup();
    let other = tempfile::tempdir().unwrap();
    two_folders(&s, other.path(), s.vault_dir.path());
    let a = s.service.snapshot_for(None).unwrap().unwrap().vault_id;
    two_folders(&s, other.path(), other.path());

    let input = NewNote { title: Some("Written in A"), vault_id: Some(&a), ..Default::default() };
    assert_eq!(s.service.create_note(input).unwrap().snapshot.vault_id, a);
    assert_eq!(s.read("Written in A.md"), "");
    s.service.create_folder(Some(&a), None, "Folder in A").unwrap();
    let folders = s.service.snapshot_for(Some(&a)).unwrap().unwrap().folders;
    assert!(folders.iter().any(|f| f.relative_path == "Folder in A"));
    assert!(!other.path().join("Written in A.md").exists());
    // A folder that is no longer configured is never replaced by the active one.
    let lost = NewNote { title: Some("Lost"), vault_id: Some("gone"), ..Default::default() };
    assert!(message(s.service.create_note(lost)).contains("no longer available"));
}

// "measures what choosing a folder would scan, and stops at the limit"
#[test]
fn measuring_counts_what_a_scan_would_read_and_stops_at_the_limit() {
    let s = setup();
    s.write("a.md", "");
    s.write("notes/b.MD", "");
    s.write("notes/deep/c.md", "");
    s.write("notes/image.png", "");
    s.write("node_modules/pkg/readme.md", "");
    let measure = crate::picker::measure(&s.vault(), crate::picker::SIZE_LIMIT);
    assert_eq!(measure, crate::picker::Measure { notes: 3, entries: 6, exceeds_limit: false });
    let limited = crate::picker::measure(&s.vault(), 3);
    assert_eq!((limited.entries, limited.exceeds_limit), (3, true));
}

// "does not return an image that changes during its read"
#[test]
fn an_image_that_changes_while_read_is_refused() {
    let s = setup();
    let changed = s.service.create_note(NewNote { title: Some("Note"), ..Default::default() }).unwrap();
    let image = s.path("image.png");
    fs::write(&image, "original image").unwrap();
    let checks = Arc::new(AtomicUsize::new(0));
    let (seen, target) = (checks.clone(), image.clone());
    *s.probe().realpath.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        if path == target && seen.fetch_add(1, SeqCst) + 1 == 2 {
            fs::write(&target, "changed image bytes").unwrap();
        }
        None
    }));
    let result =
        s.service.read_image(&changed.snapshot.vault_id, &changed.value.note.id, "Note.md", "image.png");
    assert!(message(result).contains("Image changed"));
}

// "preserves IDs for external rename, move and folder rename across scans and reads"
#[test]
fn ids_survive_renames_and_moves_made_outside_hackdesk() {
    let s = setup();
    let id = s.note("Original", "Body").note.id;
    s.rename("Original.md", "Renamed.md");
    assert_eq!(id_at(&s.scan(), "Renamed.md"), Some(id.clone()));
    s.mkdir("Folder");
    s.rename("Renamed.md", "Folder/Renamed.md");
    assert_eq!(s.scan().notes[0].id, id);
    s.rename("Folder", "Moved");
    assert_eq!(id_at(&s.scan(), "Moved/Renamed.md"), Some(id.clone()));
    let read = s.service.read_note(&id).unwrap();
    assert_eq!((read.note.relative_path.as_str(), read.content.as_str()), ("Moved/Renamed.md", "Body"));
}

// "rescans stale manifest paths inside read and write operations before watcher delivery"
#[test]
fn reads_and_writes_rescan_a_stale_path() {
    let s = setup();
    let document = s.note("Original", "Body");
    s.rename("Original.md", "Renamed.md");
    assert_eq!(s.service.read_note(&document.note.id).unwrap().note.title, "Renamed");
    s.rename("Renamed.md", "Moved.md");
    let saved =
        s.service.write_note(&document.note.id, "Draft", None, &document.note.revision).unwrap().value;
    assert_eq!((saved.note.relative_path.as_str(), saved.content.as_str()), ("Moved.md", "Draft"));
}

// "keeps a moved note ID when its old path is recreated with %s"
#[test]
fn a_moved_note_keeps_its_id_when_its_old_path_is_reused() {
    for replacement in ["Body", "Replacement"] {
        let s = setup();
        let document = s.note("Original", "Body");
        s.rename("Original.md", "Renamed.md");
        s.write("Original.md", replacement);
        let snapshot = s.scan();
        assert_eq!(id_at(&snapshot, "Renamed.md"), Some(document.note.id.clone()));
        assert_ne!(id_at(&snapshot, "Original.md"), Some(document.note.id.clone()));
        s.service.write_note(&document.note.id, "Draft", None, &document.note.revision).unwrap();
        assert_eq!(s.read("Renamed.md"), "Draft");
        assert_eq!(s.read("Original.md"), replacement);
    }
}

// "does not confuse identical-content notes, copies, or delete-and-create operations"
#[test]
fn identical_content_copies_and_recreated_files_get_their_own_ids() {
    let s = setup();
    let a = s.note("A", "Same").note.id;
    let b = s.note("B", "Same").note.id;
    s.rename("A.md", "Renamed.md");
    s.write("Copy.md", "Same");
    let moved = s.scan();
    assert_eq!(id_at(&moved, "Renamed.md"), Some(a.clone()));
    assert_eq!(id_at(&moved, "B.md"), Some(b));
    assert_ne!(id_at(&moved, "Copy.md"), Some(a.clone()));
    fs::remove_file(s.path("Renamed.md")).unwrap();
    s.write("Replacement.md", "Same");
    assert_ne!(id_at(&s.scan(), "Replacement.md"), Some(a));
}

// "never matches hard links or a rename with changed content"
#[test]
fn hard_links_and_edited_renames_never_match() {
    let s = setup();
    let id = s.note("Original", "Body").note.id;
    fs::hard_link(s.path("Original.md"), s.path("Link.md")).unwrap();
    s.scan();
    s.rename("Original.md", "Renamed.md");
    assert_ne!(id_at(&s.scan(), "Renamed.md"), Some(id));
    let edited = s.note("Edited", "Before").note.id;
    s.rename("Edited.md", "Changed.md");
    s.write("Changed.md", "After");
    assert_ne!(id_at(&s.scan(), "Changed.md"), Some(edited));
}

// "keeps same-path IDs through normal edits and atomic replacement, then uses the refreshed identity for moves"
#[test]
fn edits_and_atomic_replacement_keep_the_id_and_refresh_the_identity() {
    let s = setup();
    let id = s.note("Original", "Body").note.id;
    s.write("Original.md", "Edited");
    assert_eq!(s.scan().notes[0].id, id);
    s.write("replacement.tmp", "Atomic");
    s.rename("replacement.tmp", "Original.md");
    assert_eq!(s.scan().notes[0].id, id);
    s.rename("Original.md", "Moved.md");
    assert_eq!(s.scan().notes[0].id, id);
}

fn set_identity(s: &Setup, path: &str, identity: Option<serde_json::Value>) {
    let mut manifest: serde_json::Value = serde_json::from_str(&s.manifest()).unwrap();
    let note = manifest["notes"][path].as_object_mut().unwrap();
    match identity {
        Some(identity) => note.insert("fileIdentity".into(), identity),
        None => note.remove("fileIdentity"),
    };
    s.write(".hackdesk/manifest.json", manifest.to_string());
}

// "does not guess missing or invalid file identities, but fills them on a successful same-path scan: %j"
#[test]
fn missing_or_invalid_identities_are_never_guessed_but_get_filled() {
    for identity in [
        None,
        Some(serde_json::json!({ "dev": "0", "ino": "0", "birthtimeNs": "1" })),
        Some(serde_json::json!({ "dev": 1, "ino": "2", "birthtimeNs": "3" })),
    ] {
        let s = setup();
        let id = s.note("Original", "Body").note.id;
        set_identity(&s, "Original.md", identity);
        s.rename("Original.md", "Moved.md");
        let moved = s.scan().notes[0].id.clone();
        assert_ne!(moved, id);
        let manifest: serde_json::Value = serde_json::from_str(&s.manifest()).unwrap();
        assert!(manifest["notes"]["Moved.md"]["fileIdentity"]["ino"].is_string());
        s.rename("Moved.md", "Again.md");
        assert_eq!(s.scan().notes[0].id, moved);
    }
}

// "upgrades legacy manifest entries without changing IDs"
#[test]
fn legacy_manifest_entries_are_upgraded_and_keep_their_ids() {
    let s = setup();
    let id = s.note("Original", "Body").note.id;
    set_identity(&s, "Original.md", None);
    assert_eq!(s.scan().notes[0].id, id);
    s.rename("Original.md", "Moved.md");
    assert_eq!(s.scan().notes[0].id, id);
}

// "skips an oversized Markdown file without hiding the rest of the vault, and keeps its ID"
#[test]
fn an_oversized_note_is_skipped_alone_and_keeps_its_id() {
    let s = setup();
    let normal = s.note("Normal", "Body").note.id;
    let big = s.note("Big", "Small for now").note.id;
    s.write("Big.md", "x".repeat(10 * 1024 * 1024 + 1));
    let reads = Arc::new(Mutex::new(Vec::new()));
    let log = reads.clone();
    *s.probe().after_read.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        log.lock().unwrap().push(path);
        Ok(())
    }));

    let snapshot = s.scan();
    assert_eq!(snapshot.notes.iter().map(|n| &n.id).collect::<Vec<_>>(), [&normal]);
    let skipped = crate::SkippedFile { relative_path: "Big.md".into(), reason: "Larger than 10 MiB".into() };
    assert_eq!(snapshot.skipped_files, [skipped]);
    // The oversized file is never read.
    assert!(!reads.lock().unwrap().contains(&s.path("Big.md")));
    assert_eq!(message(s.service.read_note(&big)), "Markdown file exceeds 10 MiB: Big.md");

    s.write("Big.md", "Small again");
    let restored = s.scan();
    assert_eq!(id_at(&restored, "Big.md"), Some(big.clone()));
    assert!(restored.skipped_files.is_empty());
    assert_eq!(s.service.read_note(&big).unwrap().content, "Small again");
}

// "retries an unstable scan once and never writes a partial manifest"
#[test]
fn an_unstable_scan_retries_once_and_writes_no_manifest() {
    let s = setup();
    let id = s.note("Original", "Body").note.id;
    let before = s.manifest();
    let reads = Arc::new(AtomicUsize::new(0));
    let count = reads.clone();
    *s.probe().after_read.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        if path.ends_with("Original.md") {
            // A new size each time: a modification time can repeat within one clock tick.
            let n = count.fetch_add(1, SeqCst) + 1;
            fs::write(&path, format!("External {}", "x".repeat(n))).unwrap();
        }
        Ok(())
    }));
    assert!(message(s.service.scan(s.vault_dir.path())).contains("changed during scanning"));
    assert_eq!(reads.load(SeqCst), 2);
    assert_eq!(s.manifest(), before);
    *s.probe().after_read.lock().unwrap() = None;
    assert_eq!(s.scan().notes[0].id, id);
}

// "bounds overlapping file reads while still scanning every note"
#[test]
fn at_most_16_notes_are_read_at_once() {
    let s = setup();
    for i in 0..32 {
        s.write(&format!("Note-{i}.md"), format!("Body {i}"));
    }
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (a, p) = (active.clone(), peak.clone());
    *s.probe().after_read.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        if path.extension().is_some_and(|e| e == "md") {
            p.fetch_max(a.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(2));
            a.fetch_sub(1, SeqCst);
        }
        Ok(())
    }));
    assert_eq!(s.scan().notes.len(), 32);
    assert!(peak.load(SeqCst) <= SCAN_CONCURRENCY);
    assert!(peak.load(SeqCst) > 1, "reads overlap");
    assert_eq!(active.load(SeqCst), 0);
}

// "drains started reads before a failed scan releases the vault queue"
#[test]
fn a_failed_scan_waits_for_started_reads() {
    let s = setup();
    for i in 0..8 {
        s.write(&format!("Note-{i}.md"), format!("Body {i}"));
    }
    s.scan();
    let manifest = s.manifest();
    // (reads in progress, reads started, released)
    let state = Arc::new((Mutex::new((0usize, 0usize, false)), Condvar::new()));
    let hook_state = state.clone();
    *s.probe().after_read.lock().unwrap() = Some(Arc::new(move |path: PathBuf| {
        if !path.extension().is_some_and(|e| e == "md") {
            return Ok(());
        }
        let (lock, changed) = &*hook_state;
        let mut guard = lock.lock().unwrap();
        guard.0 += 1;
        guard.1 += 1;
        changed.notify_all();
        let result = if path.ends_with("Note-0.md") {
            guard = changed.wait_while(guard, |(_, started, _)| *started < 8).unwrap();
            Err(io::Error::other("fixture read failure"))
        } else {
            guard = changed.wait_while(guard, |(_, _, released)| !*released).unwrap();
            Ok(())
        };
        guard.0 -= 1;
        changed.notify_all();
        result
    }));
    std::thread::scope(|scope| {
        let failed = scope.spawn(|| {
            let result = s.service.scan(s.vault_dir.path());
            (result, state.0.lock().unwrap().0)
        });
        let (lock, changed) = &*state;
        drop(changed.wait_while(lock.lock().unwrap(), |(_, started, _)| *started < 8).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(20));
        lock.lock().unwrap().2 = true;
        changed.notify_all();
        let (result, active_at_failure) = failed.join().unwrap();
        assert_eq!(message(result), "fixture read failure");
        assert_eq!(active_at_failure, 0);
    });
    assert_eq!(s.manifest(), manifest);
    *s.probe().after_read.lock().unwrap() = None;
    assert_eq!(s.scan().notes.len(), 8);
}

// "rejects stale writes when the file changed on disk"
#[test]
fn a_save_is_refused_when_the_file_changed_on_disk() {
    let s = setup();
    let note = s.note("Draft", "base").note;
    s.write(&note.relative_path, "external");
    assert!(
        message(s.service.write_note(&note.id, "mine", None, &note.revision))
            .contains("File changed on disk")
    );
}

// "writes atomically when the expected revision matches"
#[test]
fn a_save_writes_when_the_revision_matches() {
    let s = setup();
    let note = s.note("Draft", "base").note;
    let updated = s.service.write_note(&note.id, "next", None, &note.revision).unwrap().value;
    assert_eq!(updated.content, "next");
    assert_eq!(s.read(&note.relative_path), "next");
    assert_eq!(s.entries(""), [".hackdesk", "Draft.md"], "no temporary file is left");
}

// "saves a changed title and content in one operation"
#[test]
fn a_save_can_rename_too() {
    let s = setup();
    let note = s.note("Draft", "base").note;
    let updated = s.service.write_note(&note.id, "next", Some("Renamed"), &note.revision).unwrap().value;
    assert_eq!(updated.note.id, note.id);
    assert_eq!((updated.note.title.as_str(), updated.note.relative_path.as_str()), ("Renamed", "Renamed.md"));
    assert_eq!(updated.content, "next");
    assert!(!s.path("Draft.md").exists());
    assert_eq!(s.read("Renamed.md"), "next");
}

// "does not rename a note when its content cannot be written"
#[test]
fn a_failed_save_does_not_rename() {
    let s = setup();
    let note = s.note("Draft", "base").note;
    let big = "x".repeat(10 * 1024 * 1024 + 1);
    assert!(
        message(s.service.write_note(&note.id, &big, Some("Renamed"), &note.revision))
            .contains("cannot exceed 10 MiB")
    );
    assert_eq!(s.read("Draft.md"), "base");
    assert!(!s.path("Renamed.md").exists());
}

// "moves deleted notes to the provided trash implementation"
#[test]
fn deleted_notes_go_to_the_trash_given() {
    let s = setup();
    let note = s.note("Delete me", "bye").note;
    let trashed = Mutex::new(None);
    let snapshot = s
        .service
        .trash_note(&note.id, |path| {
            *trashed.lock().unwrap() = Some(path.to_path_buf());
            fs::remove_file(path)
        })
        .unwrap();
    assert_eq!(trashed.into_inner().unwrap(), Some(s.path(&note.relative_path)));
    assert!(snapshot.notes.is_empty());
}

// "reveals only paths inside the active local vault"
#[test]
fn only_paths_inside_the_folder_are_revealed() {
    let s = setup();
    let note = s.note_in(Some("Projects"), "Reveal me", "hello").note;
    let opened = Mutex::new(Vec::new());
    let shown = Mutex::new(Vec::new());
    s.service
        .reveal_root(None, |p| {
            opened.lock().unwrap().push(p.to_path_buf());
            Ok(())
        })
        .unwrap();
    s.service.reveal_note(&note.id, |p| shown.lock().unwrap().push(p.to_path_buf())).unwrap();
    s.service.reveal_folder(None, "Projects", |p| shown.lock().unwrap().push(p.to_path_buf())).unwrap();
    assert_eq!(opened.into_inner().unwrap(), [s.vault()]);
    assert_eq!(shown.into_inner().unwrap(), [s.path(&note.relative_path), s.path("Projects")]);
    assert!(message(s.service.reveal_folder(None, "../outside", |_| {})).contains("outside the local vault"));
}

// "imports attachments beside the note and returns an encoded relative link"
#[test]
fn attachments_go_beside_the_note_with_an_encoded_link() {
    let s = setup();
    let note = s.note_in(Some("Projects"), "With image", "hello").note;
    let first = s.service.import_attachment(&note.id, "My Diagram.png", b"image-one").unwrap().value;
    let second = s.service.import_attachment(&note.id, "My Diagram.png", b"image-two").unwrap().value;
    let expected = |link: &str, path: &str| Attachment { link: link.into(), relative_path: path.into() };
    assert_eq!(first, expected("attachments/My%20Diagram.png", "Projects/attachments/My Diagram.png"));
    assert_eq!(second, expected("attachments/My%20Diagram%202.png", "Projects/attachments/My Diagram 2.png"));
    assert_eq!(s.read(&first.relative_path), "image-one");
    assert_eq!(s.read(&second.relative_path), "image-two");
}

// "fails explicitly when the manifest is corrupt"
#[test]
fn a_corrupt_manifest_is_an_error() {
    let s = setup();
    s.write(".hackdesk/manifest.json", "{broken");
    assert!(s.service.scan(s.vault_dir.path()).is_err());
    assert_eq!(s.manifest(), "{broken");
}

// "returns the created folder identity when another parent has the same folder name"
#[test]
fn a_created_folder_is_found_by_its_full_path() {
    let s = setup();
    s.mkdir("Archive/Design-Specs");
    s.mkdir("Projects");
    let changed = s.service.create_folder(None, Some("Projects"), "Design/Specs").unwrap();
    let folder = &changed.value;
    assert_eq!(folder.id, "local-folder:Projects/Design-Specs");
    assert_eq!(
        (folder.name.as_str(), folder.relative_path.as_str()),
        ("Design-Specs", "Projects/Design-Specs")
    );
    assert_eq!(folder.parent_path.as_deref(), Some("Projects"));
    assert_eq!(changed.snapshot.folders.iter().filter(|f| f.name == "Design-Specs").count(), 2);
}

// "rejects ignored folder names before changing the filesystem"
#[test]
fn skipped_folder_names_are_refused_before_any_change() {
    let s = setup();
    assert!(
        message(s.service.create_folder(None, None, " node_modules "))
            .contains("reserved by the local vault")
    );
    assert!(!s.path("node_modules").exists());
    s.mkdir("Projects");
    assert!(
        message(s.service.rename_folder(None, "Projects", ".git")).contains("reserved by the local vault")
    );
    assert!(s.path("Projects").exists());
    assert!(!s.path(".git").exists());
}

// "rejects root folder mutations for %j before changing files"
#[test]
fn the_root_itself_cannot_be_renamed_moved_or_deleted() {
    for relative in ["", "/", ".", "Projects/..", "Projects\\.."] {
        let s = setup();
        let document = s.note("Stable", "Body");
        let (manifest, entries) = (s.manifest(), s.entries(""));
        let mutations = s.forbid_mutations();
        assert!(s.service.rename_folder(None, relative, "Renamed").is_err());
        assert!(s.service.move_folder(None, relative, Some("New/Target")).is_err());
        assert!(s.service.trash_folder(None, relative, no_trash).is_err());
        assert_eq!(mutations.load(SeqCst), 0, "{relative:?}");
        assert_eq!(s.entries(""), entries);
        assert_eq!(s.read(&document.note.relative_path), "Body");
        assert_eq!(s.manifest(), manifest);
    }
}

// "rejects reserved folder name %j before creating or renaming"
#[test]
fn dot_names_are_refused_before_creating_or_renaming() {
    for name in [".", "..", " . ", " .. "] {
        let s = setup();
        s.mkdir("Projects");
        let mutations = s.forbid_mutations();
        assert!(message(s.service.create_folder(None, None, name)).contains("reserved by the local vault"));
        assert!(
            message(s.service.create_folder(None, Some("Projects"), name))
                .contains("reserved by the local vault")
        );
        assert!(
            message(s.service.rename_folder(None, "Projects", name)).contains("reserved by the local vault")
        );
        assert_eq!(mutations.load(SeqCst), 0);
        assert_eq!(s.entries(""), ["Projects"]);
    }
}

// "rejects a child path that resolves to the canonical vault root"
#[test]
fn a_child_that_resolves_to_the_root_is_refused() {
    let s = setup();
    s.mkdir("Alias");
    s.mkdir("Other");
    let (alias, root) = (s.path("Alias"), s.vault());
    *s.probe().realpath.lock().unwrap() =
        Some(Arc::new(move |path: PathBuf| (path == alias).then(|| root.clone())));
    let mutations = s.forbid_mutations();
    let fixed = "root cannot be modified";
    assert!(message(s.service.create_folder(None, None, "Alias")).contains(fixed));
    assert!(message(s.service.rename_folder(None, "Alias", "Renamed")).contains(fixed));
    assert!(message(s.service.rename_folder(None, "Other", "Alias")).contains(fixed));
    assert!(message(s.service.move_folder(None, "Alias", Some("New"))).contains(fixed));
    assert!(message(s.service.trash_folder(None, "Alias", no_trash)).contains(fixed));
    assert_eq!(mutations.load(SeqCst), 0);
    assert_eq!(s.entries(""), ["Alias", "Other"]);
}

// "rejects dot segments in mutation parent paths before changing files"
#[test]
fn dot_segments_in_parent_paths_are_refused_before_any_change() {
    let s = setup();
    let document = s.note_in(Some("Projects"), "Stable", "Body");
    let mutations = s.forbid_mutations();
    for parent in [".", "Projects/..", "Projects\\.."] {
        let input = NewNote { title: Some("New"), parent_path: Some(parent), ..Default::default() };
        assert!(s.service.create_note(input).is_err());
        assert!(s.service.create_folder(None, Some(parent), "New").is_err());
        assert!(s.service.move_note(&document.note.id, Some(parent), None).is_err());
        assert!(s.service.move_folder(None, "Projects", Some(parent)).is_err());
    }
    assert_eq!(mutations.load(SeqCst), 0);
    assert_eq!(s.read(&document.note.relative_path), "Body");
}

// "allows creating at the root and moving children into it"
#[test]
fn folders_and_notes_can_be_created_at_and_moved_to_the_root() {
    let s = setup();
    let projects = s.service.create_folder(None, None, "Projects").unwrap().value;
    s.service.create_folder(None, Some(&projects.relative_path), "Nested").unwrap();
    let id = s.note_in(Some("Projects/Nested"), "Stable", "Body").note.id;

    let snapshot = s.service.move_folder(None, "Projects/Nested", None).unwrap();
    assert_eq!(id_at(&snapshot, "Nested/Stable.md"), Some(id.clone()));
    let moved = s.service.move_note(&id, None, None).unwrap().value;
    assert_eq!(moved.note.id, id);
    assert_eq!((moved.note.relative_path.as_str(), moved.content.as_str()), ("Stable.md", "Body"));

    let trashed = Mutex::new(None);
    s.service
        .trash_folder(None, "Nested", |path| {
            *trashed.lock().unwrap() = Some(path.to_path_buf());
            fs::remove_dir_all(path)
        })
        .unwrap();
    assert_eq!(trashed.into_inner().unwrap(), Some(s.path("Nested")));
    let read = s.service.read_note(&id).unwrap();
    assert_eq!((read.note.relative_path.as_str(), read.content.as_str()), ("Stable.md", "Body"));
}

// "preserves descendant note ids when a folder is renamed"
#[test]
fn renaming_a_folder_keeps_the_ids_inside() {
    let s = setup();
    s.mkdir("Projects/Nested");
    s.mkdir("Archive/Renamed");
    let id = s.note_in(Some("Projects/Nested"), "Stable", "Body").note.id;
    let changed = s.service.rename_folder(None, "Projects", "Renamed").unwrap();
    assert_eq!(
        (changed.value.id.as_str(), changed.value.relative_path.as_str()),
        ("local-folder:Renamed", "Renamed")
    );
    assert_eq!(id_at(&changed.snapshot, "Renamed/Nested/Stable.md"), Some(id));
}

// "serializes scans and manifest mutations for the same vault"
#[test]
fn scans_and_changes_to_one_folder_run_one_at_a_time() {
    let s = setup();
    let original = s.note("Original", "Body").note;
    let (renamed, created) = std::thread::scope(|scope| {
        scope.spawn(|| s.scan());
        let renamed =
            scope.spawn(|| s.service.rename_note(&original.id, "Renamed", Some(&original.revision)).unwrap());
        let created = scope.spawn(|| s.note("Second", "Other"));
        (renamed.join().unwrap(), created.join().unwrap())
    });
    let last = s.scan();
    assert_eq!(renamed.value.note.id, original.id);
    assert_eq!(id_at(&last, "Renamed.md"), Some(original.id));
    assert_eq!(id_at(&last, "Second.md"), Some(created.note.id));
}

// "continues queued vault operations after an earlier operation fails"
#[test]
fn a_failed_operation_does_not_block_the_next() {
    let s = setup();
    let note = s.note("Draft", "base").note;
    s.write(&note.relative_path, "external");
    let (failed, created) = std::thread::scope(|scope| {
        let failed = scope.spawn(|| s.service.write_note(&note.id, "mine", None, &note.revision).is_err());
        let created = scope.spawn(|| s.note("After failure", "saved"));
        (failed.join().unwrap(), created.join().unwrap())
    });
    assert!(failed);
    assert!(s.scan().notes.iter().any(|n| n.title == created.note.title));
}

// "rejects mutations through a symlink inside the vault"
#[test]
fn changes_through_a_link_in_the_folder_are_refused() {
    let s = setup();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), s.path("escape")).unwrap();
    let input =
        NewNote { title: Some("Escape"), parent_path: Some("escape"), content: "Body", vault_id: None };
    assert!(message(s.service.create_note(input)).contains("symbolic links"));
}

// "rejects linked destinations before creating directories or moving notes"
#[test]
fn linked_destinations_are_refused_before_creating_or_moving() {
    let s = setup();
    let outside = tempfile::tempdir().unwrap();
    let document = s.note("Original", "Body");
    let manifest = s.manifest();
    symlink(outside.path(), s.path("escape")).unwrap();
    let input =
        NewNote { title: Some("Escape"), parent_path: Some("escape/new"), content: "Body", vault_id: None };
    assert!(s.service.create_note(input).is_err());
    assert!(s.service.move_note(&document.note.id, Some("escape/new"), None).is_err());
    assert!(s.service.create_folder(None, Some("escape"), "New").is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    assert_eq!(s.read("Original.md"), "Body");
    assert_eq!(s.manifest(), manifest);
}

// "rejects a linked attachment directory without writing outside the vault"
#[test]
fn a_linked_attachments_folder_is_refused() {
    let s = setup();
    let outside = tempfile::tempdir().unwrap();
    let document = s.note("Original", "Body");
    symlink(outside.path(), s.path("attachments")).unwrap();
    let result = s.service.import_attachment(&document.note.id, "image.png", &[1, 2, 3]);
    assert_eq!(message(result), "Local vault paths cannot traverse symbolic links.");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

// "rejects linked manifest storage without changing external metadata"
#[test]
fn a_linked_manifest_folder_is_refused() {
    let s = setup();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), s.path(".hackdesk")).unwrap();
    s.write("Original.md", "Body");
    assert!(s.service.scan(s.vault_dir.path()).is_err());
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

// "rejects symlink aliases inside the vault and linked folder deletion"
#[test]
fn links_to_folders_inside_the_vault_are_refused_too() {
    let s = setup();
    s.write("Real/Original.md", "Body");
    symlink(s.path("Real"), s.path("Alias")).unwrap();
    assert!(message(s.service.create_folder(None, Some("Alias"), "New")).contains("symbolic links"));
    assert!(message(s.service.trash_folder(None, "Alias", no_trash)).contains("symbolic links"));
    assert!(message(s.service.move_folder(None, "Real", Some("Alias/nested"))).contains("symbolic links"));
    assert_eq!(s.entries("Real"), ["Original.md"]);
}

// "does not recreate a missing configured vault path"
#[test]
fn a_missing_folder_is_not_recreated() {
    let s = setup();
    let path = s.vault_dir.path().to_path_buf();
    fs::remove_dir_all(&path).unwrap();
    assert!(s.service.scan(&path).is_err());
    assert!(s.service.create_note(NewNote { title: Some("Nope"), ..Default::default() }).is_err());
    assert!(!path.exists());
}

// "browses folders for the in-app picker, resolving links and sorting dotfiles last"
#[test]
fn the_picker_lists_folders_follows_links_and_puts_dot_folders_last() {
    use crate::picker::{Listing, browse};
    let s = setup();
    s.mkdir("Projects");
    s.mkdir(".hidden");
    s.write("note.md", "# Note");
    symlink(s.path("Projects"), s.path("Alias")).unwrap();
    let vault = s.vault();
    let vault_str = vault.to_str().unwrap();
    let home = s.home.path();
    let has_subdirectories = |listing: &Listing, name: &str| {
        listing.entries.iter().find(|e| e.name == name).unwrap().has_subdirectories
    };

    let listing = browse(Some(vault_str), home).unwrap();
    assert_eq!(listing.path, vault);
    assert_eq!(listing.parent, vault.parent().map(Path::to_path_buf));
    assert_eq!(
        listing.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["Alias", "Projects", ".hidden"]
    );
    assert!(!has_subdirectories(&listing, "Projects"));
    assert!(!has_subdirectories(&listing, "Alias"));

    s.write("Projects/Plan.md", "# Plan");
    assert!(browse(Some(s.path("Projects").to_str().unwrap()), home).unwrap().entries.is_empty());
    let nested = browse(Some(&format!("{vault_str}/Projects/../Projects")), home).unwrap();
    assert_eq!(nested.path, s.path("Projects"));
    assert!(nested.entries.is_empty());
    assert!(!has_subdirectories(&browse(Some(vault_str), home).unwrap(), "Projects"));
    s.mkdir("Projects/Deep");
    assert!(has_subdirectories(&browse(Some(vault_str), home).unwrap(), "Projects"));
}

// "rejects picker paths that are not openable folders"
#[test]
fn the_picker_refuses_paths_that_are_not_folders() {
    use crate::picker::{browse, resolve_directory};
    let s = setup();
    assert!(message(resolve_directory("relative/path")).contains("absolute"));
    assert!(message(resolve_directory(s.path("missing").to_str().unwrap())).contains("no longer exists"));
    s.write("note.md", "# Note");
    let file = s.path("note.md");
    assert!(message(resolve_directory(file.to_str().unwrap())).contains("not a folder"));
    assert!(message(browse(Some(file.to_str().unwrap()), s.home.path())).contains("not a folder"));
}

// "creates one folder for the in-app picker and rejects the rest"
#[test]
fn the_picker_creates_one_folder_and_refuses_bad_names() {
    use crate::picker::{browse, create_directory};
    let s = setup();
    let vault = s.vault();
    let vault_str = vault.to_str().unwrap();
    assert_eq!(create_directory(vault_str, "New Vault").unwrap(), vault.join("New Vault"));
    assert!(browse(Some(vault_str), s.home.path()).unwrap().entries.iter().any(|e| e.name == "New Vault"));
    assert!(message(create_directory(vault_str, "New Vault")).contains("already exists"));
    assert!(message(create_directory(vault_str, "")).contains("cannot be used"));
    assert!(message(create_directory(vault_str, "../escape")).contains("cannot be used"));
    assert!(
        message(create_directory(s.path("missing").to_str().unwrap(), "New")).contains("no longer exists")
    );
}
