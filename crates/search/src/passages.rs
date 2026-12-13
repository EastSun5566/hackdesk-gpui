//! The notes that best answer a question, for Ask Your Notes: each with the paragraphs most
//! related to it, within a size budget.
//!
//! Ported from HackDesk's `electron/src/main/note-index/note-passages.ts`. Lengths count
//! characters.

use crate::front_matter::split_front_matter;
use crate::links::regex;
use crate::model::{NoteSource, StoredPassage, StoredPassages};
use crate::search::fts_phrases;
use crate::store::{Result, count};
use regex::Regex;
use rusqlite::{Connection, params};
use std::sync::LazyLock;

const MAX_TERMS: usize = 32;
const MAX_NOTES: usize = 8;
const CHUNK_LENGTH: usize = 800;
const PASSAGES_PER_NOTE: usize = 2;
const MAX_NOTE_TEXT: usize = 2_000;
const MAX_TOTAL_TEXT: usize = 16_000;
/// The trigram index matches text of three characters or more.
const MIN_TERM_LENGTH: usize = 3;

const STOP_WORDS: [&str; 38] = [
    "the", "and", "for", "are", "was", "were", "what", "when", "where", "which", "who", "why", "how", "did",
    "does", "that", "this", "with", "from", "about", "have", "has", "can", "could", "should", "would",
    "will", "there", "their", "they", "you", "your", "our", "any", "all", "into", "than", "then",
];

static CJK_RUN: LazyLock<Regex> =
    LazyLock::new(|| regex(r"[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]+"));

/// The words of a question worth searching for. Chinese and Japanese have no spaces, so their
/// text becomes overlapping three-character pieces, which is what the trigram index matches.
pub fn question_terms(question: &str) -> Vec<String> {
    static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"[^\p{L}\p{N}_]+"));
    let text = question.to_lowercase();
    let mut terms: Vec<String> = Vec::new();
    let mut add = |term: String| {
        if !terms.contains(&term) {
            terms.push(term);
        }
    };
    for run in CJK_RUN.find_iter(&text) {
        let characters: Vec<char> = run.as_str().chars().collect();
        for piece in characters.windows(MIN_TERM_LENGTH) {
            add(piece.iter().collect());
        }
    }
    let rest = CJK_RUN.replace_all(&text, " ");
    for word in NOT_WORD.split(&rest) {
        if word.chars().count() >= MIN_TERM_LENGTH && !STOP_WORDS.contains(&word) {
            add(word.to_owned());
        }
    }
    terms.truncate(MAX_TERMS);
    terms
}

/// The notes of a workspace that best answer a question, each with its most relevant passages.
/// Notes matching more, and rarer, words come first; a match in the title counts double.
pub(crate) fn find_passages(
    db: &Connection,
    question: &str,
    source: NoteSource,
    workspace: &str,
) -> Result<StoredPassages> {
    let indexed_count = count(db, source, workspace)?;
    let terms = question_terms(question);
    if terms.is_empty() {
        return Ok(StoredPassages { passages: Vec::new(), indexed_count });
    }
    let words: Vec<&str> = terms.iter().map(String::as_str).collect();
    let mut statement = db.prepare_cached(
        "select notes.note_id, notes.title, notes.meta, notes.content
         from notes_fts join notes on notes.rowid = notes_fts.rowid
         where notes_fts match ? and notes.source = ? and notes.workspace = ?
         order by bm25(notes_fts, 2.0, 1.0) limit ?",
    )?;
    let rows = statement.query_map(
        params![fts_phrases(&words, " OR "), source.as_str(), workspace, MAX_NOTES as i64],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )?;

    let mut passages = Vec::new();
    let mut total = 0;
    for row in rows {
        let (note_id, title, meta, content) = row?;
        let budget = MAX_NOTE_TEXT.min(MAX_TOTAL_TEXT - total);
        let text: String =
            best_passages(&split_front_matter(&content).body, &terms).chars().take(budget).collect();
        // An empty note adds nothing; once the budget is spent, every later note is empty too.
        if text.is_empty() {
            continue;
        }
        total += text.chars().count();
        let meta = meta.and_then(|m| serde_json::from_str(&m).ok());
        passages.push(StoredPassage { note_id, title, meta, text });
    }
    Ok(StoredPassages { passages, indexed_count })
}

/// The note's paragraphs that contain the most question words, in reading order. A note found
/// by its title alone is summed up by its opening.
fn best_passages(body: &str, terms: &[String]) -> String {
    static BLANK_LINE: LazyLock<Regex> = LazyLock::new(|| regex(r"\n[ \t]*\n"));
    let chunks: Vec<String> = BLANK_LINE
        .split(body)
        .map(str::trim)
        .filter(|block| !block.is_empty())
        .flat_map(|block| {
            let characters: Vec<char> = block.chars().collect();
            characters.chunks(CHUNK_LENGTH).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>()
        })
        .collect();
    let scores: Vec<usize> = chunks
        .iter()
        .map(|chunk| {
            let lower = chunk.to_lowercase();
            terms.iter().filter(|term| lower.contains(term.as_str())).count()
        })
        .collect();
    let mut best: Vec<usize> = (0..chunks.len()).filter(|&i| scores[i] > 0).collect();
    best.sort_by(|&a, &b| scores[b].cmp(&scores[a]).then(a.cmp(&b)));
    best.truncate(PASSAGES_PER_NOTE);
    best.sort_unstable();
    if best.is_empty() && !chunks.is_empty() {
        best.push(0);
    }
    best.iter().map(|&i| chunks[i].as_str()).collect::<Vec<_>>().join("\n\n…\n\n")
}
