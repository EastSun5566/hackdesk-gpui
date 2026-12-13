//! Paths inside a vault folder, and the names HackDesk gives files and folders.
//!
//! A relative path uses `/` between names (`Projects/Plan.md`) on every system. Two checks keep
//! every file operation inside the folder:
//!
//! - [`normalize_relative`] refuses `.` and `..` segments, so `Projects/../..` never resolves.
//! - [`assert_inside`] walks the real path and refuses any symbolic link on the way, so a link
//!   inside the folder cannot lead outside it.

use crate::fs::Fs;
use crate::{Result, VaultError};
use std::io;
use std::path::{Component, Path, PathBuf};

pub const MANIFEST_DIR: &str = ".hackdesk";
/// Folders a scan never enters, and that HackDesk never creates.
pub const IGNORED_DIRS: [&str; 3] = [MANIFEST_DIR, ".git", "node_modules"];
pub const MARKDOWN_EXTENSION: &str = ".md";

const OUTSIDE: &str = "Path is outside the local vault.";
const OUTSIDE_CANONICAL: &str = "Path is outside the canonical local vault.";
const SYMLINK: &str = "Local vault paths cannot traverse symbolic links.";

pub fn is_ignored(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

/// Cleans a relative path from the UI: `\` becomes `/`, and leading and trailing slashes go.
/// `None` or an empty path means the root. `.` or `..` segments are refused.
pub fn normalize_relative(input: Option<&str>) -> Result<Option<String>> {
    let Some(input) = input.filter(|s| !s.is_empty()) else { return Ok(None) };
    let normalized = input.replace('\\', "/");
    let normalized = normalized.trim_start_matches('/');
    if normalized.split('/').any(|s| s == "." || s == "..") || normalized.contains('\0') {
        return Err(VaultError::refused(OUTSIDE));
    }
    let normalized = normalized.trim_end_matches('/');
    Ok((!normalized.is_empty()).then(|| normalized.to_string()))
}

/// The absolute path of `relative` in `root`.
pub fn resolve_inside(root: &Path, relative: Option<&str>) -> Result<PathBuf> {
    let mut target = root.to_path_buf();
    for segment in normalize_relative(relative)?.iter().flat_map(|r| r.split('/')) {
        if !segment.is_empty() {
            target.push(segment);
        }
    }
    Ok(target)
}

/// `root/Projects/Plan.md` → `Projects/Plan.md`.
pub fn to_relative(root: &Path, absolute: &Path) -> String {
    let relative = absolute.strip_prefix(root).unwrap_or(absolute);
    let names: Vec<_> = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    names.join("/")
}

/// The folder a relative path is in, or `None` at the root.
pub fn parent_of(relative: &str) -> Option<String> {
    relative.rfind('/').map(|i| relative[..i].to_string())
}

/// The last name of a relative path.
pub fn base_name(relative: &str) -> &str {
    relative.rsplit('/').next().unwrap_or(relative)
}

/// A note's title: its file name without `.md`.
pub fn title_of(relative: &str) -> String {
    let name = base_name(relative);
    match name.strip_suffix(MARKDOWN_EXTENSION) {
        Some(stem) if !stem.is_empty() => stem.to_string(),
        _ => name.to_string(),
    }
}

/// The extension of a file name, with its dot, as Node's `extname` finds it: a leading dot (as
/// in `.hidden`) does not start an extension.
pub fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[i..],
        _ => "",
    }
}

pub fn is_markdown(name: &str) -> bool {
    extension(name).eq_ignore_ascii_case(MARKDOWN_EXTENSION)
}

/// A name every system accepts: characters Windows forbids become `-`, runs of spaces become one,
/// and an empty name becomes `Untitled`.
pub fn sanitize_file_name(input: &str) -> String {
    let trimmed = input.trim();
    let trimmed = if trimmed.is_empty() { "Untitled" } else { trimmed };
    let replaced: String =
        trimmed.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '-' } else { c }).collect();
    let cleaned = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() { "Untitled".into() } else { cleaned }
}

/// A folder name; `.`, `..` and the folders a scan skips are refused.
pub fn sanitize_folder_name(input: &str) -> Result<String> {
    let name = sanitize_file_name(input);
    if name == "." || name == ".." || is_ignored(&name) {
        return Err(VaultError::refused(format!("Folder name \"{name}\" is reserved by the local vault.")));
    }
    Ok(name)
}

/// Splits an attachment's file name into a clean stem and its extension.
pub fn split_file_name(file_name: &str) -> (String, String) {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let sanitized = sanitize_file_name(base);
    let extension = extension(&sanitized).to_string();
    let stem = &sanitized[..sanitized.len() - extension.len()];
    (if stem.is_empty() { "attachment".into() } else { stem.to_string() }, extension)
}

/// URL-encodes each name of a relative path, as `encodeURIComponent` does.
pub fn encode_link_path(relative: &str) -> String {
    let encode = |segment: &str| {
        let mut out = String::new();
        for byte in segment.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    };
    relative.split('/').map(encode).collect::<Vec<_>>().join("/")
}

/// Decodes `%XX` escapes, as `decodeURIComponent` does: a broken escape, or bytes that are not
/// UTF-8, are an error.
pub fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Joins `relative` to `base` and resolves `.` and `..` by name only, without the file system.
pub fn lexical_join(base: &Path, relative: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for component in base.join(relative).components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Fails unless `root` exists and is a real folder, not a symbolic link.
pub fn assert_root_exists(fs: &Fs, root: &Path) -> Result<()> {
    let meta = fs.lstat(root)?;
    if meta.file_type().is_symlink() {
        return Err(VaultError::refused("Local vault root cannot be a symbolic link."));
    }
    if !meta.is_dir() {
        return Err(VaultError::refused("Configured local vault is not a folder."));
    }
    Ok(())
}

/// Fails if `target` is outside `root`, or if any existing part of the way is a symbolic link.
/// The names are checked one by one before `realpath` runs, since `realpath` would hide a link.
pub fn assert_inside(fs: &Fs, root: &Path, target: &Path) -> Result<()> {
    let canonical_root = fs.realpath(root)?;
    let relative = target.strip_prefix(root).map_err(|_| VaultError::refused(OUTSIDE_CANONICAL))?;
    if relative.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(VaultError::refused(OUTSIDE_CANONICAL));
    }
    let mut cursor = root.to_path_buf();
    let mut existing = root.to_path_buf();
    for segment in relative.components() {
        cursor.push(segment);
        match fs.lstat(&cursor) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(VaultError::refused(SYMLINK)),
            Ok(_) => existing = cursor.clone(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    if !fs.realpath(&existing)?.starts_with(&canonical_root) {
        return Err(VaultError::refused(OUTSIDE_CANONICAL));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_are_cleaned_and_dot_segments_refused() {
        assert_eq!(normalize_relative(None).unwrap(), None);
        assert_eq!(normalize_relative(Some("/")).unwrap(), None);
        assert_eq!(normalize_relative(Some("\\Projects\\Deep\\")).unwrap().as_deref(), Some("Projects/Deep"));
        for bad in [".", "Projects/..", "Projects\\..", "a/./b", "a\0b"] {
            assert!(normalize_relative(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(sanitize_file_name("  a:b  /c  "), "a-b -c");
        assert_eq!(sanitize_file_name("   "), "Untitled");
        assert_eq!(split_file_name("dir/My Diagram.png"), ("My Diagram".into(), ".png".into()));
        assert_eq!(split_file_name(".png"), (".png".into(), "".into()));
        assert_eq!(title_of("Projects/Plan.md"), "Plan");
        assert_eq!(title_of("b.MD"), "b.MD");
        assert_eq!(encode_link_path("attachments/My Diagram 2.png"), "attachments/My%20Diagram%202.png");
        assert_eq!(percent_decode("圖%20%23%25.png").as_deref(), Some("圖 #%.png"));
        assert_eq!(percent_decode("%ZZ.png"), None);
        assert_eq!(percent_decode("%FF"), None);
    }
}
