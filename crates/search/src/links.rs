//! Links between notes: HackMD note URLs, `{%hackmd %}` embeds, and relative links inside a Local
//! Vault. The index stores each link as a key, such as `hackmd:short:abc` or `local:notes/a.md`, so
//! backlinks are one lookup.
//!
//! Ported from HackDesk's `src/lib/note-links.ts`. Parsing follows how hackmd.io reads note URLs.

use regex::Regex;
use std::sync::LazyLock;
use url::Url;

/// How a link names a HackMD note: by short id (or note id), or by `@owner/permalink`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HackmdNoteRef {
    Short { id: String },
    Named { owner: String, slug: String },
}

/// A whole line that embeds a HackMD note or previews a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmbedLine {
    /// `{%hackmd ref %}`. `raw` is the tidied reference; `note` is `None` when it names no note
    /// HackDesk can match.
    Embed { note: Option<HackmdNoteRef>, raw: String },
    /// `{%preview url %}`.
    Preview { url: String },
}

/// The ids and paths that name one HackMD note.
#[derive(Clone, Copy, Debug)]
pub struct HackmdNoteNames<'a> {
    pub id: &'a str,
    pub short_id: &'a str,
    pub permalink: Option<&'a str>,
    pub user_path: Option<&'a str>,
    pub team_path: Option<&'a str>,
}

impl HackmdNoteNames<'_> {
    /// The team or user the note belongs to. An empty path counts as none.
    fn owner(&self) -> Option<&str> {
        self.team_path.filter(|p| !p.is_empty()).or(self.user_path.filter(|p| !p.is_empty()))
    }
}

const HACKMD_HOSTS: [&str; 2] = ["hackmd.io", "www.hackmd.io"];
/// First path segments that are HackMD pages, not notes.
const RESERVED_PATHS: [&str; 23] = [
    "about",
    "api",
    "blog",
    "dashboard",
    "explore",
    "features",
    "join",
    "legal",
    "login",
    "logout",
    "me",
    "new",
    "pricing",
    "privacy",
    "profile",
    "recent",
    "search",
    "settings",
    "signup",
    "tags",
    "team",
    "teams",
    "terms",
];
/// Short-link prefixes, as in `hackmd.io/s/<id>`.
const SHORT_LINK_PREFIXES: [&str; 3] = ["s", "c", "p"];

pub(crate) fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// Decodes `%XX` escapes as UTF-8, like `decodeURIComponent`. A bad escape leaves the text as is.
fn decode(segment: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        (byte as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            match (bytes.get(i + 1).and_then(|b| hex(*b)), bytes.get(i + 2).and_then(|b| hex(*b))) {
                (Some(high), Some(low)) => out.push(high << 4 | low),
                _ => return segment.to_owned(),
            }
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| segment.to_owned())
}

/// Drops a trailing `.md`, in any case.
fn without_md(value: &str) -> String {
    match value.len().checked_sub(3) {
        Some(at) if value.is_char_boundary(at) && value[at..].eq_ignore_ascii_case(".md") => {
            value[..at].to_owned()
        }
        _ => value.to_owned(),
    }
}

/// Reads a note from a hackmd.io path: `/@owner/permalink`, `/s/<id>`, or `/<id>` with an
/// optional action such as `/edit`.
pub fn parse_hackmd_note_path(pathname: &str) -> Option<HackmdNoteRef> {
    let mut segments = pathname.split('/').filter(|s| !s.is_empty()).map(decode);
    let first = segments.next()?;
    let second = segments.next();
    if let Some(owner) = first.strip_prefix('@') {
        return match second {
            Some(second) if !owner.is_empty() && !second.is_empty() => {
                Some(HackmdNoteRef::Named { owner: owner.to_owned(), slug: without_md(&second) })
            }
            _ => None,
        };
    }
    if let Some(second) = second.filter(|s| !s.is_empty() && SHORT_LINK_PREFIXES.contains(&first.as_str())) {
        return Some(HackmdNoteRef::Short { id: without_md(&second) });
    }
    if RESERVED_PATHS.contains(&first.to_lowercase().as_str()) {
        return None;
    }
    Some(HackmdNoteRef::Short { id: without_md(&first) })
}

/// The note a hackmd.io URL points to.
pub fn parse_hackmd_url(value: &str) -> Option<HackmdNoteRef> {
    let url = Url::parse(value.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_lowercase();
    if !HACKMD_HOSTS.contains(&host.as_str()) {
        return None;
    }
    parse_hackmd_note_path(url.path())
}

/// Tidies what a `{%hackmd … %}` line names into `@owner/permalink` or a short id. People paste
/// paths and URLs here too, so the query, hash and leading `./`, `../` or `https://` are dropped.
fn clean_embed_ref(value: &str) -> String {
    static SCHEME: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^[a-z][a-z0-9+.-]*:/*"));
    static DOTS: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:\.{0,2}/)+"));
    let path = value.split(['?', '#']).next().unwrap_or_default();
    let path = SCHEME.replace(path, "");
    match path.find('@') {
        Some(at) => path[at..].to_owned(),
        None => DOTS.replace(&path, "").into_owned(),
    }
}

/// The note a `{%hackmd … %}` reference names; `None` for a path HackDesk cannot match to a note.
pub fn parse_embed_ref(reference: &str) -> Option<HackmdNoteRef> {
    let cleaned = clean_embed_ref(reference.trim());
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.starts_with('@') {
        return parse_hackmd_note_path(&format!("/{cleaned}"));
    }
    if cleaned.contains('/') {
        return None;
    }
    Some(HackmdNoteRef::Short { id: without_md(&decode(&cleaned)) })
}

/// A whole line that is a HackMD note embed, `{%hackmd ref %}`, or a link preview,
/// `{%preview url %}`.
pub fn parse_embed_line(line: &str) -> Option<EmbedLine> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"^\{%(hackmd|preview)\s+(\S+)\s*%\}$"));
    static WEB: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^https?://"));
    let tag = TAG.captures(line.trim())?;
    let value = &tag[2];
    if &tag[1] == "hackmd" {
        return Some(EmbedLine::Embed { note: parse_embed_ref(value), raw: clean_embed_ref(value) });
    }
    // A preview needs a full web address.
    WEB.is_match(value).then(|| EmbedLine::Preview { url: value.to_owned() })
}

/// The index key of a link to a HackMD note. Owners compare without case.
pub fn hackmd_ref_key(note: &HackmdNoteRef) -> String {
    match note {
        HackmdNoteRef::Short { id } => format!("hackmd:short:{id}"),
        HackmdNoteRef::Named { owner, slug } => format!("hackmd:named:{}/{slug}", owner.to_lowercase()),
    }
}

/// Every key a link to this HackMD note could use.
pub fn hackmd_note_keys(note: HackmdNoteNames<'_>) -> Vec<String> {
    let short = |id: &str| hackmd_ref_key(&HackmdNoteRef::Short { id: id.to_owned() });
    let named = |owner: &str, slug: &str| {
        hackmd_ref_key(&HackmdNoteRef::Named { owner: owner.to_owned(), slug: slug.to_owned() })
    };
    let mut keys = vec![short(note.short_id), short(note.id)];
    if let Some(owner) = note.owner() {
        let slug = note.permalink.filter(|p| !p.is_empty()).unwrap_or(note.short_id);
        keys.push(named(owner, slug));
        keys.push(named(owner, note.short_id));
    }
    unique(keys)
}

/// Removes repeats, keeping the first of each.
fn unique(items: Vec<String>) -> Vec<String> {
    let mut kept = Vec::with_capacity(items.len());
    for item in items {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    kept
}

/// The vault path a relative link from `from_path` points to, or `None` when it is not a
/// Markdown file inside the vault (a web address, an anchor, or a path climbing above the root).
pub fn resolve_local_link(from_path: &str, target: &str) -> Option<String> {
    static SCHEME: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)^[a-z][a-z0-9+.-]*:"));
    static MARKDOWN: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\.(?:md|markdown)$"));
    let value = target.trim();
    if value.is_empty() || value.starts_with('#') || SCHEME.is_match(value) {
        return None;
    }
    let path = decode(value.split(['?', '#']).next().unwrap_or_default());
    if !MARKDOWN.is_match(&path) {
        return None;
    }
    // A leading slash means the vault root; otherwise the path is relative to the note's folder.
    let mut segments: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        let folder: Vec<&str> = from_path.split('/').collect();
        segments.extend(&folder[..folder.len() - 1]);
    }
    segments.extend(path.split('/'));
    normalize_vault_path(&segments).filter(|p| !p.is_empty())
}

/// The index key of a link to a vault note.
pub fn local_link_key(path: &str) -> String {
    format!("local:{path}")
}

/// Joins vault path segments; `None` when the path climbs above the vault root.
fn normalize_vault_path(segments: &[&str]) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for segment in segments {
        match *segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            segment => parts.push(segment),
        }
    }
    Some(parts.join("/"))
}

/// Removes code, which can show link syntax without linking anything: fenced blocks become empty
/// lines, and inline code is dropped.
fn strip_code(markdown: &str) -> String {
    static INLINE: LazyLock<Regex> = LazyLock::new(|| regex(r"`[^`\n]*`"));
    let mut lines: Vec<&str> = markdown.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        if let Some(end) = fence_end(&lines, i) {
            lines[i..=end].fill("");
            i = end + 1;
        } else {
            i += 1;
        }
    }
    INLINE.replace_all(&lines.join("\n"), "").into_owned()
}

/// When line `start` opens a code fence (three or more backticks or tildes), the line that closes
/// it: the first later line that starts with the same indent and fence. A shorter closing fence of
/// at least three counts when no full-length one follows.
fn fence_end(lines: &[&str], start: usize) -> Option<usize> {
    let line = lines[start];
    let rest = line.trim_start();
    let indent = &line[..line.len() - rest.len()];
    let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = rest.chars().take_while(|c| *c == mark).count();
    if length < 3 {
        return None;
    }
    (3..=length).rev().find_map(|n| {
        let close = format!("{indent}{}", mark.to_string().repeat(n));
        (start + 1..lines.len()).find(|&i| lines[i].starts_with(&close))
    })
}

/// The notes a Markdown text links to, as index keys: HackMD links, embeds and previews, plus
/// relative vault links when `from_path` (the note's own vault path) is known. Images and code
/// are left out.
pub fn extract_note_links(markdown: &str, from_path: Option<&str>) -> Vec<String> {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+["'(][^)]*)?\)"#));
    static ANGLE: LazyLock<Regex> = LazyLock::new(|| regex(r"<(https?://[^>\s]+)>"));
    static BARE: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"(?i)https?://(?:www\.)?hackmd\.io/[^\s)<>\]"'`]+"#));

    let text = strip_code(markdown);
    let mut keys = Vec::new();
    let key_of = |target: &str| {
        if let Some(note) = parse_hackmd_url(target) {
            return Some(hackmd_ref_key(&note));
        }
        let path = resolve_local_link(from_path?, target)?;
        Some(local_link_key(&path))
    };

    // `[text](target)`, but not `![image](target)`. A skipped image restarts the search inside
    // its brackets, where a link may still start.
    let mut at = 0;
    while let Some(found) = LINK.captures_at(&text, at) {
        let whole = found.get(0).expect("the whole match");
        if text[..whole.start()].ends_with('!') {
            at = whole.start() + 1;
            continue;
        }
        keys.extend(key_of(&found[1]));
        at = whole.end();
    }
    keys.extend(ANGLE.captures_iter(&text).filter_map(|found| key_of(&found[1])));
    keys.extend(BARE.find_iter(&text).filter_map(|found| key_of(found.as_str())));
    for line in text.split('\n') {
        match parse_embed_line(line) {
            Some(EmbedLine::Embed { note: Some(note), .. }) => keys.push(hackmd_ref_key(&note)),
            Some(EmbedLine::Preview { url }) => keys.extend(key_of(&url)),
            _ => {}
        }
    }
    unique(keys)
}

/// Encodes a path segment like `encodeURIComponent`.
fn encode_component(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A Markdown link target from one vault note to another, with each path segment URL-encoded.
pub fn relative_vault_link(from_path: &str, to_path: &str) -> String {
    let from: Vec<&str> = from_path.split('/').collect();
    let from = &from[..from.len() - 1];
    let to: Vec<&str> = to_path.split('/').collect();
    let mut shared = 0;
    while shared < from.len() && shared < to.len() - 1 && from[shared] == to[shared] {
        shared += 1;
    }
    let up = from.len() - shared;
    let mut segments = vec!["..".to_owned(); up];
    segments.extend(to[shared..].iter().map(|s| encode_component(s)));
    let path = segments.join("/");
    if up > 0 { path } else { format!("./{path}") }
}

/// How `{%hackmd %}` names a note: `@owner/permalink` when it has one, otherwise its short id.
pub fn hackmd_embed_ref(note: HackmdNoteNames<'_>) -> String {
    match (note.owner(), note.permalink.filter(|p| !p.is_empty())) {
        (Some(owner), Some(permalink)) => format!("@{owner}/{permalink}"),
        _ => note.short_id.to_owned(),
    }
}

#[cfg(test)]
mod tests;
