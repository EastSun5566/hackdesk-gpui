//! Text search over one workspace's notes.
//!
//! Ported from HackDesk's `electron/src/main/note-index/note-search.ts`. Queries of three or more
//! characters per word use the trigram index; shorter words scan the notes instead.

use crate::model::{MATCH_END, MATCH_START, NoteSource, SearchMatch, SearchResult};
use crate::store::{Result, count};
use rusqlite::{Connection, ToSql, params, params_from_iter};

/// The trigram index needs three characters; shorter words scan instead.
const MIN_INDEXED_LENGTH: usize = 3;
/// Characters shown on each side of a match.
const SNIPPET_RADIUS: usize = 40;

/// Each word becomes a quoted phrase, so punctuation and operators in the query match literally.
pub(crate) fn fts_phrases(words: &[&str], join: &str) -> String {
    words.iter().map(|w| format!("\"{}\"", w.replace('"', "\"\""))).collect::<Vec<_>>().join(join)
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Joins runs of whitespace into single spaces and trims the ends.
fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lowercases one character to one character, so positions stay the same.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// A window of `text` around the first occurrence of `needle`, ignoring case, with the match
/// marked. Without a match, the start of the text.
pub fn make_snippet(text: &str, needle: &str) -> String {
    let flat: Vec<char> = flatten(text).chars().collect();
    let lowered: Vec<char> = flat.iter().copied().map(lower).collect();
    let needle: Vec<char> = needle.chars().map(lower).collect();
    let Some(at) = crate::highlight::find(&lowered, &needle, 0) else {
        return flat.iter().take(SNIPPET_RADIUS * 2).collect();
    };
    let start = at.saturating_sub(SNIPPET_RADIUS);
    let end = (at + needle.len() + SNIPPET_RADIUS).min(flat.len());
    let piece = |range: std::ops::Range<usize>| flat[range].iter().collect::<String>();
    format!(
        "{}{}{MATCH_START}{}{MATCH_END}{}{}",
        if start > 0 { "…" } else { "" },
        piece(start..at),
        piece(at..at + needle.len()),
        piece(at + needle.len()..end),
        if end < flat.len() { "…" } else { "" },
    )
}

/// Notes of one workspace that contain every word of `query`, best first.
pub(crate) fn search_note_index(
    db: &Connection,
    query: &str,
    source: NoteSource,
    workspace: &str,
    limit: usize,
) -> Result<SearchResult> {
    let indexed_count = count(db, source, workspace)?;
    let words: Vec<&str> = query.split_whitespace().collect();
    let Some(first) = words.first().copied() else {
        return Ok(SearchResult { matches: Vec::new(), indexed_count });
    };

    let matches = if words.iter().all(|w| w.chars().count() >= MIN_INDEXED_LENGTH) {
        let mut statement = db.prepare_cached(
            "select notes.note_id, notes.title, notes.content, snippet(notes_fts, 1, ?, ?, '…', 12)
             from notes_fts join notes on notes.rowid = notes_fts.rowid
             where notes_fts match ? and notes.source = ? and notes.workspace = ?
             order by rank limit ?",
        )?;
        let rows = statement.query_map(
            params![
                MATCH_START.to_string(),
                MATCH_END.to_string(),
                fts_phrases(&words, " AND "),
                source.as_str(),
                workspace,
                limit as i64
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )?;
        let mut matches = Vec::new();
        for row in rows {
            let (note_id, title, content, snippet) = row?;
            // A match only in the title leaves the content snippet unmarked; show the text around
            // the first word instead.
            let snippet =
                if snippet.contains(MATCH_START) { flatten(&snippet) } else { make_snippet(&content, first) };
            matches.push(SearchMatch { note_id, title, snippet });
        }
        matches
    } else {
        // Short words cannot use the trigram index; a plain scan is fine at note-collection sizes.
        let conditions =
            vec!["(title like ? escape '\\' or content like ? escape '\\')"; words.len()].join(" and ");
        let mut statement = db.prepare(&format!(
            "select note_id, title, content from notes
             where source = ? and workspace = ? and {conditions}
             order by cached_at desc limit ?"
        ))?;
        let mut values: Vec<Box<dyn ToSql>> = vec![Box::new(source.as_str()), Box::new(workspace.to_owned())];
        for word in &words {
            let pattern = format!("%{}%", escape_like(word));
            values.push(Box::new(pattern.clone()));
            values.push(Box::new(pattern));
        }
        values.push(Box::new(limit as i64));
        let rows = statement.query_map(params_from_iter(values), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })?;
        let mut matches = Vec::new();
        for row in rows {
            let (note_id, title, content) = row?;
            matches.push(SearchMatch { note_id, title, snippet: make_snippet(&content, first) });
        }
        matches
    };
    Ok(SearchResult { matches, indexed_count })
}
