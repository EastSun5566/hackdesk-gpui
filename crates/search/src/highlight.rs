//! Which parts of a search result to highlight.
//!
//! Ported from HackDesk's `src/lib/match-highlight.ts`. Ranges are byte ranges of the text, so
//! `&text[range]` is the marked part.

use std::ops::Range;

/// Characters that end a word, so the next letter starts one.
const WORD_SEPARATORS: &str = "-_/\\.:,;()[]{}·|";

/// The parts of `text` that a search query matched, for highlighting a result. The whole query
/// wins, then each of its words; a single word may also match letters that start words or follow
/// one another, as "nn" does in New Note (`acronym`). Looser fuzzy matches are left unmarked
/// rather than scattered.
pub fn find_match_ranges(text: &str, query: &str, acronym: bool) -> Vec<Range<usize>> {
    let chars: Vec<char> = text.chars().collect();
    // Positions must stay the same after lowercasing, so each character must lowercase to one.
    let Some(lower) = chars.iter().map(|c| single_lowercase(*c)).collect::<Option<Vec<char>>>() else {
        return Vec::new();
    };
    let needle: Vec<char> = query.trim().to_lowercase().chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }

    let ranges = if let Some(at) = find(&lower, &needle, 0) {
        std::iter::once(at..at + needle.len()).collect()
    } else {
        let words: Vec<Vec<char>> =
            query.trim().to_lowercase().split_whitespace().map(|w| w.chars().collect()).collect();
        if words.len() > 1 {
            let ranges: Option<Vec<Range<usize>>> =
                words.iter().map(|word| find(&lower, word, 0).map(|at| at..at + word.len())).collect();
            ranges.map(merge).unwrap_or_default()
        } else if acronym {
            acronym_ranges(&chars, &lower, &needle)
        } else {
            Vec::new()
        }
    };
    to_bytes(text, ranges)
}

fn single_lowercase(c: char) -> Option<char> {
    let mut lower = c.to_lowercase();
    let first = lower.next()?;
    lower.next().is_none().then_some(first)
}

/// The first position at or after `from` where `needle` appears in `haystack`.
pub(crate) fn find(haystack: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(haystack.len()));
    }
    (from..=haystack.len().checked_sub(needle.len())?).find(|&i| haystack[i..i + needle.len()] == *needle)
}

/// Each letter of `needle` at the start of a word, or right after the letter before it.
fn acronym_ranges(text: &[char], lower: &[char], needle: &[char]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut position = 0;
    for &c in needle {
        match ranges.last_mut() {
            Some(last) if lower.get(last.end) == Some(&c) => last.end += 1,
            _ => {
                let Some(at) = (position..lower.len()).find(|&i| lower[i] == c && is_word_start(text, i))
                else {
                    return Vec::new();
                };
                ranges.push(at..at + 1);
            }
        }
        position = ranges.last().expect("a range was just added").end;
    }
    ranges
}

fn is_word_start(text: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let (previous, current) = (text[i - 1], text[i]);
    let is_upper = |c: char| c.to_lowercase().ne(std::iter::once(c));
    let is_lower = |c: char| c.to_uppercase().ne(std::iter::once(c));
    previous.is_whitespace()
        || WORD_SEPARATORS.contains(previous)
        // camelCase: an upper-case letter after a lower-case one.
        || (is_upper(current) && is_lower(previous))
}

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Turns character ranges into byte ranges of `text`.
fn to_bytes(text: &str, ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let offsets: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    ranges.into_iter().map(|r| offsets[r.start]..offsets[r.end]).collect()
}

#[cfg(test)]
// One range in a list is what these results are.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    //! Ported from HackDesk's `src/lib/match-highlight.test.ts`.

    use super::*;

    fn marked<'a>(text: &'a str, query: &str) -> Vec<&'a str> {
        find_match_ranges(text, query, true).into_iter().map(|r| &text[r]).collect()
    }

    // match-highlight.test.ts: "marks the whole query, ignoring case, including Chinese"
    #[test]
    fn the_whole_query_is_marked_in_any_case_and_in_chinese() {
        assert_eq!(find_match_ranges("Split Pane Right", "pane", true), [6..10]);
        assert_eq!(marked("產品週會紀錄", "週會"), ["週會"]);
        assert!(find_match_ranges("New Note", "  ", true).is_empty());
    }

    // match-highlight.test.ts: "marks every word of a query with spaces, or nothing when one is missing"
    #[test]
    fn every_word_is_marked_or_nothing() {
        assert_eq!(marked("Close Tabs to Right", "right close"), ["Close", "Right"]);
        assert_eq!(find_match_ranges("Close Tabs to Right", "tab tabs", true), [6..10]);
        assert!(find_match_ranges("Close Tabs to Right", "close left", true).is_empty());
    }

    // match-highlight.test.ts: "marks letters that start words or follow one another"
    #[test]
    fn letters_that_start_words_or_follow_one_another_are_marked() {
        assert_eq!(marked("New Note", "nn"), ["N", "N"]);
        assert_eq!(marked("Close Tabs to Right", "ctr"), ["C", "T", "R"]);
        assert_eq!(marked("New Note", "newno"), ["New", "No"]);
        assert_eq!(marked("openNoteWebEditor", "onw"), ["o", "N", "W"]);
        assert_eq!(marked("Use Theme: Solarized", "uts"), ["U", "T", "S"]);
    }

    // match-highlight.test.ts: "leaves looser matches unmarked"
    #[test]
    fn looser_matches_are_left_unmarked() {
        // Letters inside words, and typos, do not count.
        assert!(find_match_ranges("Toggle Theme", "ogt", true).is_empty());
        assert!(find_match_ranges("Settings", "setitngs", true).is_empty());
        assert!(find_match_ranges("New Note", "nn", false).is_empty());
    }
}
